# AOS P8 BPF 能力边界与配置决策记录 — 2026-12-17

## 0. 状态口径（先读这段）

| 项 | 状态 | 说明 |
|---|---|---|
| 内核侧 Kconfig 配方（`config.min` / `verify-config.sh`） | ✅ 已落地（源码层） | 叠加 `CONFIG_BPF_SYSCALL=y` + `CONFIG_CGROUP_BPF=y`，JIT 保持 off |
| 内核镜像（bzImage）/ bundle 产物 | ❌ DEFERRED / UNVERIFIED | **本机是 macOS，无内核源码树、无法跑 `olddefconfig`/重编**。冻结 bundle 未改一个字节 |
| systemd 用户态 bpf-framework（D1=B） | ❌ UNVERIFIED | 严格链无 clang/llvm/libbpf/bpftool；前置摸底见 `p8-d1-bootstrap-preflight-2026-12-17.md` |
| EDK2/OVMF 全链自举（D3=B）、systemd-boot（D2=A） | ❌ UNVERIFIED | 严格链无 EDK2/NASM/iasl；前置摸底见 `p8-d3-edk2-bootstrap-preflight-2026-12-17.md` |
| 真机 / UEFI 冷启 / A-B 回滚 | ❌ 未开始 | P8 后续门 |

**本文件记录的是配方意图，不是验收通过。** 任何下游不得据此宣称"AOS 已支持 BPF 沙箱"。

---

## 1. 决策背景

老道 2026-12-16 拍板 P8 D1 = **B（连 systemd bpf-framework 一起上）**，换来 `DeviceAllow` / `IPAddressDeny` / `SocketBindAllow|Deny` 单元级沙箱能力，代价是自建 libbpf≥1.0 + clang≥10 + bpftool + llvm-strip 整条新严格链分支（8–15 人天，架构师估）。

无论用户态链最终选 A 还是 B，**内核侧的 `BPF_SYSCALL` + `CGROUP_BPF` 都是共同前置**。因此先把这两项落在配方源头，不阻塞后续用户态决策。

---

## 2. 一手查证依据（Linux v6.18 官方 Kconfig，2026-12-17 核验）

来源：`https://raw.githubusercontent.com/torvalds/linux/v6.18/init/Kconfig` 与 `https://raw.githubusercontent.com/torvalds/linux/v6.18/kernel/bpf/Kconfig`

### 2.1 `CGROUP_BPF`（init/Kconfig，逐字）

```kconfig
config CGROUP_BPF
	bool "Support for eBPF programs attached to cgroups"
	depends on BPF_SYSCALL
	select SOCK_CGROUP_DATA
```

- 依赖 `BPF_SYSCALL`（本次一并开启）；`select SOCK_CGROUP_DATA` 已在基线为 `y`。
- 位于 `if CGROUPS ... endif` 内，基线 `CONFIG_CGROUPS=y` 已满足。

### 2.2 `BPF_SYSCALL`（kernel/bpf/Kconfig，逐字 select 链）

```kconfig
config BPF_SYSCALL
	bool "Enable bpf() system call"
	select BPF
	select IRQ_WORK
	select NEED_TASKS_RCU
	select TASKS_TRACE_RCU
	select BINARY_PRINTF
	select NET_SOCK_MSG if NET
	select NET_XGRESS if NET
	select PAGE_POOL if NET
	default n
```

- select 链全部在内核树内，无树外源码 → 不破坏"完整开源可控 + 自主编译"地基。
- 基线已满足：`IRQ_WORK=y`、`TASKS_RCU=y`、`NET_XGRESS=y`、`BINARY_PRINTF=y`；其余由 `olddefconfig` 自动求解。

### 2.3 `BPF_JIT` 保持 off 的依据（逐字）

```kconfig
config BPF_JIT_DEFAULT_ON
	def_bool ARCH_WANT_DEFAULT_BPF_JIT || BPF_JIT_ALWAYS_ON
	depends on HAVE_EBPF_JIT && BPF_JIT
```

- 尽管基线 `ARCH_WANT_DEFAULT_BPF_JIT=y`，但 `BPF_JIT_DEFAULT_ON` 还 `depends on BPF_JIT`；`BPF_JIT=n` 时该默认不生效。
- 保持 `BPF_JIT` off：避开架构相关 JIT 风险，解释器足以承载 cgroup BPF attach。

> 本次查证解除了规划报告 `p8-plan-2026-12-16.md` 第 9 节的两处【未证实】：v6.18 `CGROUP_BPF` stanza 原文、`BPF_SYSCALL` select 链原文，现已从官方一手确认。

---

## 3. 改动清单（仅配方源头，冻结产物零改动）

| 文件 | 改动 |
|---|---|
| `build/packages/linux/config.min` | 新增 BPF 段：`CONFIG_BPF_SYSCALL=y`、`CONFIG_CGROUP_BPF=y`、`# CONFIG_BPF_JIT is not set`、`CONFIG_BPF_UNPRIV_DEFAULT_OFF=y`，附一手 Kconfig 依据注释 |
| `build/packages/linux/verify-config.sh` | 新增 4 条断言：`BPF_SYSCALL=y`、`CGROUP_BPF=y`、`BPF_JIT` 未设、`BPF_UNPRIV_DEFAULT_OFF=y` |

**未改**：`build/packages/linux/aos-kernel-bundle-strict/` 下任何文件（含冻结的 `bzImage`、`config-6.18.67`、`SHA256SUMS`、bundle 内 `config.min`/`verify-config.sh` 副本）。理由：改产物而不重编内核镜像 = 制造"config 声称开 BPF、bzImage 实际没开"的假通过，违反本项目全程的诚实证据纪律。

---

## 4. 能力边界（必须否掉的错误口径）

| 错误口径 | 正解 |
|---|---|
| "`CONFIG_CGROUP_DEVICE=y` = 有设备沙箱" | cgroup v2 无 devices 控制器；`DeviceAllow=` 实际走 eBPF filtering，需 bpf-framework。开了 `CGROUP_DEVICE` 不等于设备沙箱（systemd.resource-control 文档一手） |
| "开了 `BPF_SYSCALL` = systemd 单元级沙箱可用" | 内核 syscall 只是前置；`IPAddressDeny`/`SocketBind*`/`DeviceAllow` 需 systemd 以 `-Dbpf-framework=enabled` 编译 + libbpf/clang/bpftool，当前严格链全无 |
| "改了 config.min = 内核已支持 BPF" | 配方 ≠ 产物。必须重编内核、更新 bundle、重跑 QEMU 验收门后才成立 |

---

## 5. 待构建机执行（本机 macOS 不可做，全部 DEFERRED）

1. 在 Linux 构建机用新 `config.min` 跑 `build-kernel.sh` 重编内核，`verify-config.sh` 断言 4 条 BPF 项全过。
2. 更新 `aos-kernel-bundle-strict/` bundle 与 `SHA256SUMS`（重编后 bzImage/System.map/vmlinux 哈希必变）。
3. QEMU 运行时门（非真机）：镜像内 `test -f /sys/kernel/btf/vmlinux`、`mount -t bpf bpf /sys/fs/bpf` 成功。
4. 回归：P5 已验收的 3/3 冷启若因 BPF 改动退化 → 回滚该 Kconfig，不硬推（规划报告全局否决条件）。
5. 用户态链（D1=B）在两条自举前置摸底报告结论出来、并由老道确认投入 8–15 人天后，再决定是否启用 systemd bpf-framework 与单元级沙箱。

---

## 6. 验收门（何时可把 BPF 写成 PASS）

- [ ] 静态：`grep -qx 'CONFIG_BPF_SYSCALL=y' <重编后 .config>` 且 `grep -qx 'CONFIG_CGROUP_BPF=y' <.config>` 且 `grep -qx '# CONFIG_BPF_JIT is not set' <.config>`
- [ ] `verify-config.sh <重编后 .config>` 输出"配置断言全部通过"
- [ ] bundle 更新后 `sha256sum -c SHA256SUMS` 全 OK
- [ ] QEMU：`/sys/kernel/btf/vmlinux` 存在、`mount -t bpf` 成功
- [ ] P5 冷启 3/3 无回归
- [ ] （仅当用户态链也上）systemd `bpf-framework=enabled` 且单元级沙箱能力实测

以上全勾之前，BPF 状态 = `内核侧配方已落地 / 产物与运行时 UNVERIFIED`。

---

## 7. 一手资料清单

- Linux v6.18 `init/Kconfig`（CGROUP_BPF）：https://raw.githubusercontent.com/torvalds/linux/v6.18/init/Kconfig
- Linux v6.18 `kernel/bpf/Kconfig`（BPF_SYSCALL/BPF_JIT）：https://raw.githubusercontent.com/torvalds/linux/v6.18/kernel/bpf/Kconfig
- systemd resource-control（BPF 能力警告，`DeviceAllow=` 走 eBPF）：https://www.freedesktop.org/software/systemd/man/latest/systemd.resource-control.html
- AOS P8 规划（决策背景）：`deliverables/research/p8-plan-2026-12-16.md`

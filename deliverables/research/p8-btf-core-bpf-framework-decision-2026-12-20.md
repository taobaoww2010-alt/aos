# P8 BTF/CO-RE 与 systemd bpf-framework 决策记录（2026-12-20）

## 结论

**默认决策 A = 本阶段不做。** 当前不把 BTF/CO-RE、systemd bpf-framework 记为 PASS，也不把它们伪装成“已验证”。证据口径为：

- BTF/CO-RE：`NOT_CONFIGURED / NOT_COVERED`
- systemd bpf-framework：`DISABLED / NOT_COVERED`

这不是“技术上不可能”，而是当前没有可验目标，且启动它需要改动已冻结的内核 bundle 与 systemd 构建口径，属于用户决策门（development-plan 中的 D1，systemd 用户态 bpf-framework 是否投入 8–15 人天），不在“虚拟机上能推进就推进”的当前路径内。

---

## 一手查证事实

原始输出：`build/p8-formal/evidence/2026-12-20/a6-btf-core-decision/PROVENANCE.txt`

### 1. 严格链内核 bundle 当前没有 BTF

构建机 `/home/ubuntu/aos-kernel-bundle-bpf/config-6.18.67` 实测：

```text
CONFIG_PAHOLE_VERSION=125
CONFIG_BPF_SYSCALL=y
CONFIG_CGROUP_BPF=y
```

`CONFIG_DEBUG_INFO_BTF` 行数为 0；`vmlinux.xz` 解压后无 `.BTF` section。

因此：

- 内核 syscall/cgroup BPF 能力在；
- 内核类型元数据（BTF）不在；
- CO-RE 重定位依赖的目标 BTF 不存在，不能宣称 CO-RE 可用。

### 2. 没有严格链 pahole

实测：

```text
host pahole version: v1.25
strict-chain prefix pahole count: 0
```

`CONFIG_PAHOLE_VERSION=125` 来自 Kconfig 对宿主 `/usr/bin/pahole` 的探测。内核树里的 `scripts/dummy-tools/pahole` 只是 Kconfig 探测期 dummy，不是可交付的 DWARF→BTF 转换器。

pinned Linux 6.18.67 官方 Kconfig 对 `DEBUG_INFO_BTF` 的约束（`/home/ubuntu/kernel-build/src/linux-6.18.67/lib/Kconfig.debug`）：

```text
depends on BPF_SYSCALL
depends on PAHOLE_VERSION >= 116
depends on DEBUG_INFO_DWARF4 || PAHOLE_VERSION >= 121
help
  Turning this on requires pahole v1.16 or later (v1.21 or later to
  support DWARF 5), which will convert DWARF type info into equivalent
  deduplicated BTF type info.
```

同一内核树的 `Documentation/bpf/btf.rst` 第 6 节：

```text
You need latest pahole ... or llvm (8.0 or later). The pahole acts as a dwarf2btf converter.
```

也就是说：严格链要做 BTF，必须先把 pahole（或等价的 BTF 生成器）纳入 cross2 + sysroot3 交付口径，不能借用宿主 pahole。

### 3. systemd 255.7 有 BPF 源，但当前构建关闭 framework

纠正旧记录：systemd 源码中确实有 BPF C 程序，路径是 `src/core/bpf/`，不是 `src/bpf/`。实测共 3 个：

```text
src/core/bpf/restrict_fs/restrict-fs.bpf.c
src/core/bpf/restrict_ifaces/restrict-ifaces.bpf.c
src/core/bpf/socket_bind/socket-bind.bpf.c
```

但 S5c 的 systemd-boot 构建目录 `/glibc-lab/work/p5-systemd-boot/build` 实测：

```text
bpf-compiler = clang
bpf-framework = disabled
```

`config.h`：

```text
#define BPF_FRAMEWORK 0
#define HAVE_BPF 0
#define HAVE_LIBBPF 0
```

所以当前没有 systemd BPF 程序产物、没有加载路径、没有可验对象。D1 链里已有严格链 `libelf` / `libbpf` 头文件，但 systemd 未启用 framework，不能据此宣称 systemd BPF PASS。

---

## 为什么默认不做

1. **没有可验目标**：systemd `bpf-framework=disabled`，没有生成/加载任何 `.bpf.o`；即便源码有 3 个 `.bpf.c`，也不等于构建产物。
2. **会动已冻结基线**：需要重新编译内核以打开 `CONFIG_DEBUG_INFO_BTF=y`，并重编 systemd 以启用 `-Dbpf-framework=enabled`，会改变当前已通过严格链/QEMU 门的 bundle 与 rootfs 口径。
3. **需要先补严格链 pahole**：宿主 pahole v1.25 不能作为严格链产物；纳入 pahole 需要源码 pin、cross2 GCC 15.2 编译、pass3 loader、`.comment` 纯度与依赖验证。
4. **投入超出当前阶段边界**：development-plan 对该项默认 A=不做，估算 8–15 人天；当前用户要求是“虚拟机上弄好再调试”，该项不属于可低成本闭环的 QEMU 门。

---

## 若用户拍板启动，执行顺序

1. **严格链 pahole / BTF 生成器**
   - 从官方源 pin pahole（dwarves）版本；
   - cross2 GCC 15.2 + sysroot3 编译，验证 PT_INTERP=pass3 loader、`.comment`=15.2.0、无宿主库；
   - 纳入 `/glibc-lab/p8-formal/prefix`，生成可复现证据。

2. **内核 BTF 重编**
   - 打开 `CONFIG_DEBUG_INFO_BTF=y`；
   - 按 pahole 版本选择 `DEBUG_INFO_DWARF4` 或满足 DWARF5 的 pahole v1.21+；
   - 重编内核 bundle，验证 `vmlinux` 有 `.BTF` section，QEMU guest 内 `/sys/kernel/btf/vmlinux` 可读；
   - 重跑依赖内核的所有已通过门（严格链冷启、S6、P6 Wi-Fi、L3 全链等），不能只跑新门。

3. **systemd bpf-framework 重编**
   - 同一 systemd 255.7 树新 build dir，显式 `-Dbpf-framework=enabled -Dbpf-compiler=clang`；
   - 严格链 clang + libbpf/libelf 闭环，禁止宿主头/库；
   - 实际编出 3 个 `.bpf.o` 或 framework 当前支持的对象，验证 `BPF_FRAMEWORK=1` / `HAVE_LIBBPF=1`；
   - 注入 P5 rootfs 副本，QEMU 内加载并验证对应 unit/限制生效。

4. **证据收口**
   - 新增独立门 marker（如 `A6_BTF_CORE_OK` / `A6_SYSTEMD_BPF_OK`）；
   - 记录边界：是否真机、是否 CO-RE 跨内核、是否只验证加载而非策略行为；
   - 更新 `HANDOFF.md` / `CHANGELOG.md`。

---

## 当前状态标记

| 项 | 状态 | 证据 |
|---|---|---|
| 内核 BPF syscall / cgroup2 | 已通过 | `build/minimal-vm/evidence/2026-12-17/RESULTS.md` |
| 内核 BTF / CO-RE | NOT_CONFIGURED / NOT_COVERED | 本记录 + `PROVENANCE.txt` |
| 严格链 pahole | 未纳入 | 本记录 + `PROVENANCE.txt` |
| systemd BPF C 源文件 | 3 个，未编译 | 本记录 + `PROVENANCE.txt` |
| systemd bpf-framework | disabled / NOT_COVERED | 本记录 + `PROVENANCE.txt` |
| 决策 | A=不做；需启动则走用户决策门 | 本记录 |

**纪律**：本文件是决策记录，不是 PASS 门。没有 `.BTF`、没有严格链 pahole、没有 systemd BPF 产物/加载证据，就不得写“BTF/CO-RE 已支持”或“systemd bpf-framework 已验证”。

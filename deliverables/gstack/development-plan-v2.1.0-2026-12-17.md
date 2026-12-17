# AOS 开发计划 v2.1.0（2026-12-17）

> 角色：软件工坊 · 调查员（gstack-investigator）
> 场景：为 v2.1.0 产品设计与开发计划汇编贡献**全新一套开发计划**，供 team-lead 汇编
> 工作区：`/Users/amyyu12/Documents/aos`，分支 `p8/strict-chain-bootstrap`，`VERSION=2.1.0`
> 写作纪律：**一手 / 推断 / 未证实**三级标注； recipe ≠ 产物 ≠ 运行时；本机 macOS 未实编任何新链，不写假 PASS
> 与产品设计方案的分工：本文只写「怎么建、按什么顺序、花多少人天、靠什么门验收」，不重写产品定位/三层目标/Omarchy 对齐/OS 即 Agent 的论述（那些由 gstack-product-reviewer 的产品设计方案承载）。本文的工程取舍严格服从产品方案的地基约束。

---

## 0. 一手事实独立核验（2026-12-17，本轮亲自联网复核）

按硬性要求，写计划前先对外一手资料复核 3 条关键外部事实（不靠仓库转述、不靠自己推理）：

| # | 待核事实 | 一手来源（访问日期均为 **2026-12-17**） | 核验结果 | 级别 |
|---|---|---|---|---|
| V1 | LLVM 23.1.8 的 CMake / C++ 门槛，以及 LLVM 24 起门槛变化 | `https://raw.githubusercontent.com/llvm/llvm-project/llvmorg-23.1.8/llvm/CMakeLists.txt` | 逐字：`cmake_minimum_required(VERSION 3.20.0)`、`set(LLVM_REQUIRED_CXX_STANDARD 17)`；并含 WARNING「Starting with LLVM 24, the minimum version of CMake ... will become 3.31.0」。**确认**：23.1.8 只需 CMake 3.20 + C++17；钉 CMake 3.31.12 是前瞻满足 LLVM 24，不是被 LLVM 23 强制 | 一手 |
| V2 | systemd-boot 的 `elf2efi.py` 是否硬依赖 pyelftools | `https://github.com/systemd/systemd/blob/v255.7/tools/elf2efi.py` | shebang `#!/usr/bin/env python3`；逐字 `from elftools.elf.constants import SH_FLAGS`、`from elftools.elf.elffile import ELFFile`、`from elftools.elf.enums import (...)`、`from elftools.elf.relocation import (...)`。**确认**：真实构建门是 Python + pyelftools，不是 gnu-efi | 一手 |
| V3 | ESP32 QEMU 支持矩阵（C3 / C6 / Wi-Fi / BT） | `https://raw.githubusercontent.com/espressif/esp-toolchain-docs/main/qemu/README.md` | 逐字：ESP32/ESP32-S3/ESP32-C3 三列；`Wi-Fi ❌（全系列）`、`Bluetooth ❌（全系列）`、`DirectBoot ✅（仅 C3）`；**无 ESP32-C6 列**。交叉印证 `esp32-strict-toolchain-feasibility-2026-12-16.md`：QEMU 不可验 Wi-Fi、C6 无 machine model | 一手 |

> 这三条把 D2/D3 的「Python 链是真前置」、D1 的「CMake 版本可降级」和 ESP32 落地路径从【仓库转述】升级为本轮【一手复核】。其余成本数字仍是【推断】，见 §5。

---

## 1. 现状基线表（P1–P8 三态，不写假 PASS）

状态口径：**已完成**＝有仓库内产物/证据且已验收；**进行中**＝代码/配方落地但产物或运行时未闭环；**待验证**＝仅设计/配方/外部一手可行性，无任何实编或实机证据。

| 阶段 | 主题 | 状态 | 已有证据（仓库内可核验） | 未闭环 / 明确边界 |
|---|---|---|---|---|
| P1 | 信任根：256B hex0 种子 → hex0→gcc 全链 | **已完成** | README.md：`gcc 15.2.0` 静态自举 **149 步 / 412 分钟** | 固件层闭源是硬件信任根，不在自举范围 |
| P2 | C 运行时：glibc pass1/pass2 严格路线 | **已完成** | README.md：`libc.so.6` + pass2 gcc/g++ 实链自建 glibc | 不走 musl 捷径；pass3 sysroot/cross2 只在构建机 |
| P3 | 系统服务：meson/ninja → systemd 255 | **已完成（有条件）** | README.md：systemd 255 已自编 | P5 严格链复核发现 `ENABLE_BOOTLOADER=false` / `efi=false`，**systemd-boot 未编入**（`build/strict-base/evidence/2026-12-15/artifacts/meson-setup.log`、`systemd-options.txt:116`）；networkd 需按本轮网络路线重开 |
| P4 | 安装器 / A-B 槽位 / generation 回滚 | **进行中** | README.md：槽位状态机与 headless 启动钩子已落地 | 旧 bootc 安装器仍是 legacy；A/B 回滚 3 次失败自动回落未实跑、无 evidence |
| P5 | 地基归一（参考身体） | **已完成** | `p8-plan-2026-12-16.md`：3/3 冷启已验收；冻结 bundle `build/packages/linux/aos-kernel-bundle-strict/` | 冻结 bundle 的 `config-6.18.67` 仍为 `# CONFIG_BPF_SYSCALL is not set`（本轮亲自 `grep` 复核）；`/glibc-lab` 绝对路径依赖需复核 |
| P6 | 严格链网络 | **进行中** | README.md：网络配置与构建入口已补；内核 bzImage（实测目录内 `bzImage` 13,349,888 B）+ 22 模块含 i915.ko | 真机联网未跑；wpa_supplicant/networkd 在 QEMU 3/3 无 evidence；AX211 blob 例外口径待拍板 |
| P7 | 可移植 Agent 核心（同一主体，不同身体） | **进行中（实现完成 / QA 收口）** | README：`aos-agentd` + 知识直达控制循环 + Will 账本；MEMORY.md：主体语言可移植 C 已拍板；`aos_port.h` ABI 1 冻结（team-lead 2026-12-16） | `build/agent-core/port_freertos.c` 仍 `UNVERIFIED`；`nm -u aos_core.o` 符号白名单门待接 CI；三端同一协议向量未跑 |
| P8 | 严格自举链开局 | **进行中** | 本轮亲自复核：`config.min:30-37` 已有 `BPF_SYSCALL=y` / `CGROUP_BPF=y` / `BPF_JIT` 未设 / `BPF_UNPRIV_DEFAULT_OFF=y`；`verify-config.sh:81-84` 有 4 条断言；`build/p8-spike/` 5 脚本 + `PINS-TO-APPLY.md` 就位；`git status` 干净 | **冻结 bundle 零改动、未重编内核**；`sources.lock` 新链 pin 数 = **0**（本轮亲自 `grep -c` 复核），落库留构建机；两个 spike 仅本机验证 fail-closed，**未实编**；D1/D3/D2/D4 均待 spike 与构建机校准 |

> 全局提醒：P8 的「BPF 配方已落地」只能表述为**源码层配方**。`p8-bpf-capability-decision.md` §0/§4 明确否掉「改 config.min = 内核已支持 BPF」「开 BPF_SYSCALL = 沙箱可用」「CGROUP_DEVICE=y = 设备沙箱」三种错误口径。

---

## 1.1 阶段代号消歧与范围冻结对齐（与产品设计方案）

> 已按 gstack-product-reviewer 的 **2026-12-17 修正版**对齐口径（其 S0 出口判据补入「D1/D3 两个 spike 完成 + 决策门已拍板」与「(QEMU 门)」限定；S3 删除原误放的 BPF/EDK2 spike；§8 新增「地基线不挂器官档」原则）。**代号冲突预警**：本文 §2 起的 `S0–S9` 是**工程工作包代号（engineering workstream）**，产品设计方案的 `S0–S4` 是**产品阶段代号（按版本节奏）**。两者同名不同义，team-lead 汇编时请勿合并或互指。本文保留工程代号是因为它与仓库内 `p8-s1-pin-*` / `S2_SPIKE_READY` 等既有术语同源；下表给出唯一对照。

| 产品阶段 / 节奏（产品设计方案修正版） | 对应本文工程工作包 | 本版（2.1.0）是否交付 |
|---|---|---|
| S0 地基收口（2.1.0） | S0 决策门 + S1 S1-pin 落库/摄入 + S2 两个 spike + S4 内核 BPF 配方→产物（仅内核侧）+ S7 网络四层文本门 + **S6 的 QEMU 门（A/B 3 次失败回落 + UEFI 冷启 3/3 + boot counting）** | **是**，以「证据 / 决策 / 配方→构建机产物 / QEMU 门」形态交付；实编需 REMOTE，未编即 DEFERRED |
| S1 神经优先（2.2） | S3 共享工具链层 | **否**，spike 通过后的条件性后续工作包 |
| S2 可塑最小闭环（2.3） | P7 收口 / 可塑层（产品方案定义，非本文工程范围） | 否 |
| S3 器官热插拔（2.4） | 本文无对应工程工作包（视窗 / 主题 / skills 等器官由产品方案定义，不在本版任务内） | 否 |
| S4 多终端 + 生态（3.0） | S9 / T-ESP（ESP32-C3）、T2 ARM64 | 否；真机烧录 / 写盘 / 授权另需窗口 |
| **地基线延展（不挂器官档、不绑具体版本号，由 D0/D1/D3 决策门控制）** | S5 EDK2 全链（spike 在 S0；全链待 D3 决策门）+ D1 用户态 BPF 全链（`-Dbpf-framework=enabled`，spike 在 S0；全链待 D1 决策门）+ S5c systemd-boot 重编 | **spike 在 2.1.0**；全链铺开待拍板，不绑版本号 |
| 公开发布门 | S8 真机准入（G1–G8 清单 + 4 项授权签批）+ **S6 真机部署（写盘 / 改启动顺序）** | 否，授权签批后才执行 |

**范围冻结声明（与产品设计方案修正版一致）**：v2.1.0 本版只做 ① 地基收口、② 网络四层打通（WPA `COMPLETED` + `networkctl` 地址 + headless Agent 文本回执，QEMU 3/3）、③ D1/D3 的**低成本 spike**，另含 ④ **S6 的 A/B QEMU 门（3 次失败回落 + UEFI 冷启 3/3 + boot counting），依产品方案 §4.1「发布可靠」属 A 档基础必有、归 S0/2.1.0**。明确**不在本版**：BPF 用户态全链、EDK2 全链铺开、真机写盘 / 授权、手机与 ESP32 真机烧录、任何 GUI 视觉回归。本文 S3/S5/S8/S9 为**条件性工程工作包**，写出是为了给出依赖顺序与出口判据；**S6 的 QEMU 验收在 2.1.0 内、仅真机部署在发布门**，不可整体标为「不构成 2.1.0 完成态」。地基线延展（EDK2 / BPF 全链）不挂器官档、不绑版本号，由决策门控制。

**三档功能矩阵对齐**：本计划覆盖 A 档「基础必有」（信任根 / 内核 / 网络栈 / systemd / agent 核心 / 可移植 ABI / 发布可靠即 A/B QEMU 门）与**地基线延展**（EDK2 / BPF 全链，spike 在 S0、全链待决策门，**非器官档**）；视窗合成器、主题、skills、固件 blob 均在 B/C 档，不在本版开发任务内。

**成本口径**：D1=B 12–25、D3=B 12–18 人天沿用 kickoff，均标【推断】且共享 Python/OpenSSL，先 spike 再全推，**不得写成已验证或本版已完成**。

---

## 2. 阶段分解（按依赖排序，含出口判据与所需环境）

环境代号：
- **L（本机 macOS）**：只读查证 + 脚本 fail-closed 验证；无 docker/nasm/QEMU/内核源码树/pass3 sysroot/cross2。
- **B（Linux 构建机）**：需 `REMOTE=user@host`，`./build/sync-to-builder.sh`；`/glibc-lab/sysroot3`、cross2、`sources.lock` distfiles；磁盘 ≥25 GiB 空闲（覆盖 LLVM Debug 15–20 GB）。
- **V（QEMU/VM）**：在 B 上跑 `build/minimal-vm/run-qemu.sh`，非真机。
- **H（真机窗口）**：华为 MateBook E 2023（DRR-WXX）+ AX211（PCI 8086:51F0）+ i915 DSI OLED；需 4 项用户授权，见 §7。

### S0 · 决策门 D0（0.5 人天，环境 L，优先级 P0，依赖：无）
- 动作：请 team-lead 向老道显式确认「接受 **CPython + CMake 两棵大树**进入严格链」这一硬约束例外；同时确认 D1=B / D3=B / D2=A / D4=A 四决策不变。
- 出口判据：决策记录文件存在且逐条签批；**若不接受新增源码树 → D1 回退 A**（仅内核 BPF 配置卫生），本文后续 S3/S4 的 D1 分支自动注销。
- 阻塞关系：这是 S3 全量投入前的硬门（kickoff 报告行动项 #1）。

### S1 · S1 pin 落库与摄入（1–2 人天，环境 B，优先级 P0，依赖：S0）
- 动作：按 `build/p8-spike/README.md` 顺序 —— `fetch-sources.sh` → `apply-pins.sh` → LLVM 验签 → `preflight.sh`。9 类 pin 单一真相源 = `PINS-TO-APPLY.md`（7 类见 `p8-s1-pin-sources-2026-12-17.md`，LLVM 23.1.8 / CMake 3.31.12 见补钉报告）。
- 出口判据：
  - `sha256sum -c` 全 OK；`sources.lock` 新链 pin 数从 0 增至 9 类且无浮动 HEAD；
  - LLVM 必须补 `gh attestation verify --repo llvm/llvm-project ... --bundle *.jsonl` **或** `gpg --verify .sig`（release keys: `https://releases.llvm.org/release-keys.asc`），再 `sha256sum -c`（pin `3c29e3e3…` 来自 attestation subject digest，置信度 A-，未验签不得进 distfiles）；
  - `preflight.sh` 输出 `S2_SPIKE_READY=YES`；任一不满足即非零退出，**不得强行开跑**。
- 环境说明：本机 macOS 已验证 4 条 fail-closed 行为（篡改件拒绝、哈希一致跳过、缺失退出1、pin 冲突不覆盖），但**下载与落库只能在 B**。

### S2 · 两个低成本 spike（≈2–4 人天 + 3 天时间盒，环境 B，优先级 P0，依赖：S1）
- **spike-A / `clang-poc.sh`（D1）**：严格链 GCC 15.2.0 + 宿主 libstdc++ 引导 CMake 3.31.12 → 仅 `-DLLVM_TARGETS_TO_BUILD=BPF` + Release 的 clang。出口：`clang -target bpf --print-supported-cpus` 成功 + 最小 BPF .o 编出；产物落 `$WORK`，**不进 sysroot3、不冒充严格链交付物**。过不了 → D1 止损回 A。
- **spike-B / `build-tools.sh`（D3）**：严格链自编 CPython **3.11.x**（configure.ac 硬门槛）+ NASM + iasl（parser 由在链 m4/bison/flex 生成）。出口：`python3 -V` / `nasm -v` / `iasl -v` 来自严格链构建目录，`readelf .comment` 验 GCC 15.2.0 证明非宿主件。3 天时间盒，过不了 → **如实上报成本上修，不默默退回 D3=A**。
- 全局否决：宿主 iasl/NASM/Python/pyelftools 混入 → 停；spike 失败却写「固件暂不算严格链产物」→ 停。

### S3 · 共享工具链层一次建（4–8 人天，环境 B，优先级 P1，依赖：S2 两 spike 通过）
> 这是 D1/D2/D3 三链交叉点，**只建一次、统一 pin**，禁止逐链各做（kickoff 发现 #2）。详见 §4。
- 顺序：zlib 1.4 → elfutils(libelf) 0.197 → OpenSSL（双角色）→ CPython 3.11.18 + PyYAML → CMake 3.31.12 → pyelftools 0.33。
- 出口判据：每个组件 `sha256sum -c` PASS + provenance 记录（来源 URL / commit / 构建命令）；`nm -u` 或 `readelf .comment` 证明非宿主件；SBOM 的 S 段逐项登记。
- 未证实门：CO-RE（pahole/dwarves + `CONFIG_DEBUG_INFO_BTF=y`）是否强制 —— S2 后补查 systemd v255 `src/bpf/`，不预建。

### S4 · 内核 BPF 重编 + bundle 固化（1–2 人天，环境 B，优先级 P1，依赖：S0；可与 S2/S3 并行）
- 动作：用新 `config.min` 在 B 跑 `build-kernel.sh` 重编 → `verify-config.sh` 4 条断言全过 → 更新 `aos-kernel-bundle-strict/` 的 `bzImage`/`System.map`/`vmlinux.xz`/`SHA256SUMS`。
- 出口判据（`p8-bpf-capability-decision.md` §6 全勾才写 PASS）：重编后 `.config` 含 `CONFIG_BPF_SYSCALL=y` + `CONFIG_CGROUP_BPF=y` + `# CONFIG_BPF_JIT is not set`；`sha256sum -c SHA256SUMS` 全 OK；QEMU 内 `test -f /sys/kernel/btf/vmlinux` 且 `mount -t bpf bpf /sys/fs/bpf` 成功；**P5 已验收 3/3 冷启无回归**（退化即回滚该 Kconfig，不硬推）。
- 用户态 D1=B 分支：仅当 S2 spike-A 过关且老道确认投入 8–15 人天后，才 `-Dbpf-framework=enabled -Dbpf-compiler=clang` 重编 systemd 并实测 `DeviceAllow` / `IPAddressDeny` / `SocketBind*`。此前一律写「单元级沙箱不可用」。

### S5 · D3 固件链 + D2 引导器（12–18 人天含首次调测，环境 B，优先级 P1，依赖：S2/S3）
按 `p8-d3-edk2-bootstrap-preflight` §6 S1–S8：
- S5.1 NASM（release tarball 绕开 perl/autoconf）、ACPICA/iasl（在链 bison/flex/m4）、CPython（复用 S3）。
- S5.2 EDK2 主树 + **14 submodule 逐 pin 固定 SHA256**（OpenSSL 锁 `8cf17aa…`=3.5.7，禁止 `--recursive` 浮动 HEAD），编 BaseTools；摄入时对每个 pin 跑 `find -type f -exec file` 扫 ELF/PE/Mach-O blob。
- S5.3 构建 OVMF X64：`OvmfPkg/build.sh -a X64`，**关闭** `E1000_ENABLE` / `NETWORK_HTTP_BOOT_ENABLE` / `SECURE_BOOT_ENABLE`，用树内 `VirtioNetDxe`；确认固件内无 E3522X2.EFI / iPXE 预编译驱动痕迹。
- S5.4 D2=A：同一份 systemd-255.7 树用新 build dir 重编 `-Dbootloader=true -Defi=true`（P5 现 `efi=false`），`elf2efi.py` 用严格链 pyelftools；**不引入 gnu-efi**（自带 `libefi_sources` + `-nostdlib -static-pie -Wl,--entry=efi_main`）。出口：meson 不再打印 `Skipping systemd-boot.7 ...`；产物 PE/COFF 头有效；`bootctl` 识别。
- 出口判据：S5.1–S5.4 产物全部来自严格链构建目录、无宿主件；H1–H5 逐条签账（见 §8）；LGPL-2.1 静态 EFI 重分发合规（H5）在发布前由法务确认。

### S6 · ESP 布局 + A/B 回滚（3–6 人天，环境 B+V，优先级 P1，依赖：S4、S5.4）
> 范围标签：**QEMU 验收属 S0 / 2.1.0**（A 档「发布可靠」基础必有）；**真机写盘 / 改启动顺序属公开发布门**（授权签批后，见 S8）。本节出口判据全是 QEMU 门，不含真机动作。
- 动作：GPT 3 分区（p1 ESP 64MiB / p2 slot A / p3 slot B）；ESP 从 `grubx64.efi` 换成 `systemd-bootx64.efi` + BLS `aos-a.conf` / `aos-b+3.conf`；kernel/initramfs 复制到 ESP 根；复用树内 `bless-boot.c` / `boot-check-no-failures.c`（不自写 unit）。
- 出口判据：`run-qemu.sh --mode uefi` 连续 3 次退出 0、串口含 `AOS_UEFI_PASS_THROUGH=yes`；`bootctl status` 含 `Boot Loader: systemd-boot` + `✓ Boot counting`；注入 3 次失败后第 4 次自动落槽 A；成功启动后 `+N` 后缀消失；写槽前后 active slot `sha256sum` 不变；`grep -R 'ostree\|bootc' build/minimal-vm/` 无命中。
- 全局否决：破坏 `run-qemu.sh` 现有 manifest/SHA256 校验链 → 停，先修校验。

### S7 · 网络优先 + 文本界面（P6 收口，环境 B+V，优先级 P0（产品优先级高于 S5/S6），依赖：S4 内核）
- 说明：**当前优先级 = 网络 > 文本界面 > 图形桌面**（MEMORY.md 2026-12-11）。S5/S6 是地基/引导工程，不与网络抢首轮验收资源；本阶段先用文本门，不做 Wayland 视觉回归。
- 动作：QEMU 3/3 验 `ip link` 见 wlan/virtio、`wpa_cli status` = `COMPLETED`、`networkctl` 拿到地址、headless Agent 经 Unix socket 文本回执（P7 契约）。
- 出口判据：上述四项全有 evidence 目录 + 3 份串口日志；固件走 `/lib/firmware` 热插拔、`CONFIG_EXTRA_FIRMWARE=""` 不变；AX211 blob（D4=A）若入镜像必须记 provenance 例外，不默认。

### S8 · 真机准入与证据固化（环境 H，优先级 P2，依赖：S6 + S7 + P7 QA）
- 动作：跑 G1–G8 静态门检查器 + 4 项用户授权逐项签批（改 GPT/EFI 分区、改启动顺序、Secure Boot 处置、AX211 blob）；MateBook E 无串口，需先在 QEMU 验证 earlyprintk / framebuffer dump / netconsole 诊断通道。
- 出口判据：G1–G8 全 PASS + 授权签批齐全才开真机窗口；kexec 重试保持死路；授权范围不明即停。
- 本阶段**不在本计划内执行**，只产出准入清单（与 p8-plan §5 一致）。

### S9 · 多终端扩展（T-ESP / ARM64，环境 B+V，优先级 P2，依赖：S7 + P7 ABI 冻结）
见 §6，作为 P8 之后的独立专项，不插队 P7。

### 依赖总览

```mermaid
graph LR
  S0[S0 D0决策门] --> S1[S1 pin落库/摄入]
  S1 --> S2[S2 两个spike]
  S2 --> S3[S3 共享工具链层]
  S0 --> S4[S4 内核BPF重编+bundle]
  S2 --> S5[S5 EDK2固件+systemd-boot]
  S3 --> S5
  S4 --> S6[S6 ESP布局+A/B回滚]
  S5 --> S6
  S4 --> S7[S7 网络+文本界面]
  S6 --> S8[S8 真机准入]
  S7 --> S8
  S7 --> S9[S9 多终端扩展]
```

关键路径：S0 → S1 → S2 → S3 → S5 → S6 → S8；S4 与 S5 并行、S7 是产品优先门（可先于 S6 完成）。

---

## 3. 任务表（可执行，带优先级与依赖）

| ID | 任务 | 环境 | 依赖 | 优先级 | 出口判据一句话 |
|---|---|---|---|---|---|
| P8-D0 | 老道确认接受 Python+CMake 两棵大树 / 四决策复核 | L | — | **P0** | 决策签批文件存在；不接受则 D1 回 A |
| P8-S1 | 9 类 pin 落库 + LLVM 验签 + preflight | B | D0 | **P0** | `S2_SPIKE_READY=YES`；`sources.lock` 新链 pin 从 0 起建 |
| P8-S2a | spike-A：GCC15.2→带 BPF 后端 clang | B | S1 | **P0** | `clang -target bpf` 成功；不过即止损回 D1=A |
| P8-S2b | spike-B：严格链自编 CPython/NASM/iasl | B | S1 | **P0** | 三工具 `-v`/`-V` 来自严格链目录；3 天盒，失败上报上修 |
| P8-S3 | 共享工具链层（Python/CMake/OpenSSL/zlib/elfutils/pyelftools） | B | S2a,S2b | P1 | 统一 pin + provenance；无逐链重复劳动 |
| P8-S4 | 内核 BPF 重编 + bundle/SHA256SUMS 更新 + QEMU 门 | B+V | D0 | P1 | 4 断言过 + 3/3 冷启无回归 + BTF/bpf 挂载 |
| P8-S5a | NASM/iasl/CPython 自编（与 S2b 合流，不重复计工） | B | S2b | P1 | 非宿主件证明 |
| P8-S5b | EDK2+14 submodule 逐 pin + 编 OVMF X64（关 E1000/PXE/SB） | B | S3 | P1 | 无 blob 痕迹；`git submodule status` 全匹配 pin |
| P8-S5c | 重编 systemd 打开 systemd-boot（`-Dbootloader=true -Defi=true`） | B | S3 | P1 | 不再 `Skipping systemd-boot.7`；PE/COFF 有效；无 gnu-efi |
| P8-S6 | ESP 改 systemd-boot + A/B boot counting 回滚 | B+V | S4,S5b,S5c | P1 | 3/3 冷启 + 3 次失败自动回落 + active hash 不变 |
| P8-S7 | 网络四层收口（内核→驱动→守护→wpa_cli 文本） | B+V | S4 | **P0** | wpa_cli `COMPLETED` + networkctl 地址 + headless 回执 3/3 |
| P8-S8 | 真机准入 G1–G8 检查器 + 4 授权清单 | L | S6,S7,P7 QA | P2 | 任一门未 PASS 即非零退出；只出清单不开窗口 |
| T-ESP | ESP32-C3 最小身体（riscv32 cross + picolibc + FreeRTOS + QEMU 向量） | B+V | S7,P7 ABI1 | P2 | 同一 aos_core.c 双 profile 跑同一 proto_v1.txt |
| P8-S5h | LGPL systemd-boot 静态 EFI 重分发合规（H5） | L | S5c | P2 | 法务书面确认自用/发布边界 |
| P8-S5pin | 14 submodule 逐 pin 的 blob `file` 扫描 | B | S5b | P1 | 每个 pin 无 ELF/PE/Mach-O 意外二进制 |

---

## 4. 共享工具链层（三链交叉，一次建）

> 来源：`p8-d3-edk2-bootstrap-preflight` §1「三链共享点」+ `p8-s1-pin-sources` §2 pin 表 + 本轮 V1/V2 一手核验。

| 组件 | 版本 / pin | 消费链 | 统一理由 | 级别 |
|---|---|---|---|---|
| **CPython** | 3.11.18 `9120e0a6…`（备选 3.11.1 distfiles `85879192…`） | D1(LLVM≥3.8) ∩ D2(elf2efi.py) ∩ D3(BaseTools≥3.7) | 三链下限被 pyelftools 0.33 / PyYAML 6.x 抬到 **≥3.10**；选 3.11 规避 3.12 移除 distutils（PEP 632）、安全支持到 2027-10（PEP 664）。cross build 必须 3.11.x（configure.ac 硬门槛） | pin=一手(A)；选型=推断 |
| **CMake** | 3.31.12 `5f3fd5a5…` | D1(LLVM 构建) 主用；D3 不直接用 | 本轮 V1 一手确认 LLVM 23 只需 3.20 + C++17，钉 3.31.12 前瞻满足 LLVM 24；只需 C+C++ 编译器 + make bootstrap，无自举悖论 | pin=一手(A)；门槛=一手(V1) |
| **OpenSSL** | **双角色并存**：3.5.7 `a8c0d28a…`（EDK2 submodule `8cf17aa…`）／3.5.10 `809c7302…`（bpftool 系统 libcrypto） | D1(bpftool `-lcrypto`) ∩ D3(OVMF X64 强制编入) | `OvmfTlsLibs.dsc.inc` 逐字显示即便关 TLS 仍映射 `OpensslLibCrypto.inf`；3.5.7 不可随便升（EDK2 patch 按版本），3.5.10 是当前 3.5 LTS（EOL 2030-04-08）；tarball/角色不同、并存不冲突 | 一手 |
| **zlib** | 1.4 `02dd1597…`（备选 1.3.1 distfiles） | D1(libbpf/bpftool `-lz` + LLVM≥1.2.3.4) ∩ D3(CPython 完整模块 `zlib`) | 必须在 S3 一次纳入，否则两线分叉 | 一手 |
| **elfutils/libelf** | 0.197 `1fdf525f…` | D1(libbpf 内部依赖) | 上游无 SHA256 清单，实算 + sourceware `sha512.sum` 交叉核对（置信度 B）；库 LGPLv3+，静态链接分发口径需记录 | 一手(B) |
| **pyelftools** | 0.33 `660d82dc…`（公共领域） | D2(elf2efi.py) 主用，D1/D3 共享 Python 解释器 | 本轮 V2 一手确认 `libffi` 不在 elf2efi.py 路径；公共领域但仍须作源码 pin（当前 `sources.lock` 无此项） | 一手(A)+V2 |
| **PyYAML** | 6.x（≥5.1 门槛） | D1(LLVM header generator) | 依赖 ≥3.10 Python，与 CPython 选型对齐 | 推断 |
| **libbpf / bpftool** | v1.8.0 / 内核树 `tools/bpf/` | D1 专属 | 复用同一内核树 `tools/lib/bpf`；bpftool 内建 libbpf，一份源码两用；`NO_PKG_CONFIG=1` 绕开 pkg-config 新树 | 一手 |
| **pahole / dwarves** | 条件项 | D1 专属（若 CO-RE 强制） | **未证实**：systemd v255 是否强制 CO-RE 未逐文件确认；S2 后补查，不预建 | 未证实 |

> 成本口径：D1 估 12–25、D3 估 12–18 人天**不能简单相加** —— 两链共享 Python / OpenSSL / zlib，合并后总成本低于两数之和（kickoff §待完善）。本文不给出相加的误导数字。

---

## 5. 成本估算（引用有据数据，标推断/未证实）

| 工作包 | 估算 | 依据 / 分级 | 校准动作 |
|---|---|---|---|
| D1=B 全链（clang/LLVM + libbpf + bpftool + CMake + Python） | **12–25 人天** | `p8-d1-bootstrap-preflight` §1/§4.2，专家基于一手依赖门的工程判断 → **【推断】，未经实编校准** | spike-A 先花 2–4 人天校准；过不了止损回 A（≈0.5 人天） |
| ├ zlib / elfutils / OpenSSL / libbpf / bpftool | 0.5 / 1–2 / 1–2 / 0.5 / 0.5 人天 | D1 报告 §4.2 分项 **【推断】** | 并入 S3 共享层，不逐链重算 |
| ├ Python 3.8+ / CMake≥3.31 | 2–4 / 2–4 人天 | D1 报告 §4.2 **【推断】**；V1 本轮确认 CMake 门槛可降 | 随 spike-A 校准 |
| └ LLVM/Clang Release 仅 clang | 4–8 人天 | D1 报告 §4.2 **【推断】**；Debug 15–20 GB、Release 显著小（LLVM 官方一手量级） | 走 Release + `LLVM_TARGETS_TO_BUILD=BPF` |
| D3=B 固件链（CPython/NASM/iasl + EDK2 + 14 sub） | **12–18 人天** | `p8-d3-edk2-bootstrap-preflight` §1/§3，**【推断】**；gcc/m4/bison/flex 已在链是利好 | spike-B 3 天盒校准；失败上报上修，不降级 |
| D2=A systemd-boot 重编 | 1–2 人天（含重编 + pyelftools pin） | kickoff：「重编 systemd 1 人天」+ 新增 Python 依赖 → **【推断】** | 非「零新增顺手就有」（P5 `efi=false` 实证） |
| 内核 BPF 重编 + bundle + QEMU | 1–2 人天 | `p8-bpf-capability-decision` §5 五步 → **【推断】**；纯 Kconfig 改动本身 0.5 人天（一手依赖门） | 构建机实编校准 |
| A/B 回滚 + ESP 改造 | 3–6 人天 | `p8-plan-2026-12-16.md` §1 → **【推断】** | 3 次失败注入实测 |
| 真机准入（只出清单） | 未计人天，需授权窗口 | p8-plan §5；**【未证实】** G6/G8 硬件项 | G1–G8 静态门先跑 |
| T-ESP（ESP32-C3 最小身体） | **5–9 人天**（A 2–4 / B 2–3 / C 1–2+授权） | `esp32-strict-toolchain-feasibility` §7.2 → **【推断】**，量级与 P5 相当、非月级 | 严格链 riscv32 cross 能否编出须实跑 |
| 合并总成本 | **不给单一数字** | 共享层摊薄；D1/D3 分开估是避免误导 | 各 spike 后重报 |

---

## 6. 多终端分阶段落地路径（同一主体，不同身体）

产品硬约束（用户 2026-12-14 拍板）：`任何终端都能安装，包括 esp32` = **同一身份 / 同一记忆账本 / 同一意志协议，不同能力身体**。核心用可移植 C + `aos_port` 薄层，**不写死 POSIX**；机器判据 `nm -u aos_core.o` 只允许 `memcpy/memmove/memset/memcmp/strlen/strcmp/strncmp/vsnprintf`，出现 `malloc/socket/open/fsync/time` 即 CI 失败（接 CI 是 P7/S9 的硬门）。

| 阶段 | 身体 | 范围 | 关键门 | 状态 |
|---|---|---|---|---|
| **T1 · x86-64 全量（参考身体，先行）** | x86-64 + UEFI | hex0→gcc 全链 + 内核 6.18.67 + glibc/systemd + 网络 + 文本界面 + systemd-boot/A-B + Agent 核心 | P5 3/3 冷启无回归；S7 网络四层证据；S6 A/B 门；G1–G8 + 授权 | **进行中**：地基已跑通，BPF/固件/网络收口中 |
| **T2 · ARM64 全量身体** | ARM64（UEFI） | 同一核心 + Linux 全量身体；cross2 链产出 aarch64 工具链；`stage0-posix` 支持 AArch64（一手：README） | 同一 `proto_v1.txt` 向量在 x86-64/ARM64 双 profile 通过；`nm -u` 白名单门；无 `/glibc-lab` 硬编码 | **待验证**：尚未立项，实验性身体；手机 bootloader 锁死/SoC 无主线驱动，只覆盖少数可解锁机型 |
| **T3 · ESP32-C3 最小身体** | ESP32-C3（RV32IMC）+ FreeRTOS/裸机 | 严格链自建 `riscv32-unknown-elf` + picolibc（meson≥0.61，P3 已有 1.3.2）+ 上游 FreeRTOS-Kernel（MIT）+ 自写 crt0/链接脚本/UART/Flash 环形账本 | 同一 `aos_core.c` 在 x86 与 RV32 跑同一 `proto_v1.txt`；账本断电 CRC 恢复；跨身体 export/import generation 连续；Espressif QEMU fork `-machine esp32c3` | **待验证**：T-ESP 专项，5–9 人天【推断】；本轮 V3 一手确认 QEMU 支持 C3/DirectBoot、**Wi-Fi/BT ❌、无 C6** |

**T3 明确否掉的口径（不可协商）**：
- 「ESP32 上跑 systemd / 刷同一镜像 / 任何设备装同一份二进制」→ 停。
- 「用现有 gcc 加 `--target=` 编 ESP32」→ 错（`--target` 是 configure 期属性）。
- 「ESP32-C6 用 QEMU 验证」→ 当前 fork 无 C6 machine model（V3 一手）。
- 「QEMU 验 Wi-Fi / `wpa_cli COMPLETED`」→ 不可行（V3 一手 Wi-Fi ❌；IDF Wi-Fi/BT 是预编译 `.a` "Object" form，非我们编译）。
- 「Xtensa（ESP32 原版/S3）严格链」→ 后端虽在 GCC 主线，但 core 配置依赖 Tensilica/Cadence overlay、许可证不透明，**不满足零不透明预编译** → 除非用户放宽地基边界，不做。
- 「IDF Wi-Fi/BT 全套驱动仍算全链自编译」→ 不成立。
- ABI：P7 `aos_port.h` **ABI 1 冻结**；A1(caps/body_name) / A2(mono_ms uint64) / A3(durability 出参) / A4(EOF 拆分) 四项演进全部转 T-ESP 输入，推荐拍板顺序 **A3（诚实回执，硬阻断）→ A1（若要机器判定则升硬阻断）→ A2 → A4**；统一在 ABI 2 一次切，禁止在 ABI 1 逐条打补丁导致三份 port 分叉。

---

## 7. 构建机与真机瓶颈

### 7.1 构建机（B）瓶颈 —— 当前**硬阻塞**
- 本机 macOS 无 pass3 sysroot（`/glibc-lab/sysroot3`）、无 cross2、无 docker、无 nasm、无 QEMU、无内核源码树；严格链纪律禁止用宿主 `/opt/homebrew` 的 gcc/iasl/python 冒充严格链产物。
- 所有 spike 和内核重编**必须**在 Linux 构建机执行：`REMOTE=user@host DEST=aos ./build/sync-to-builder.sh`。**当前 `REMOTE` 未提供 = 计划无法进入 S1 之后**。
- 磁盘：≥25 GiB 空闲（默认 `AOS_MIN_FREE_GIB=25`，覆盖 LLVM Debug 15–20 GB）；建议走 Release 降低占用。
- 构建机侧补做：LLVM attestation/GPG 验签（A- 值不可跳过）、`sha256sum -c` 复核、14 submodule blob `file` 扫描。

### 7.2 真机（H）瓶颈 —— 窗口未开，本计划只出准入清单
- **静态门 G1–G8**（p8-plan §5.1）：G1 `/glibc-lab` 路径依赖；G2 P6 QEMU 3/3；G3 P7 QA；G4 UEFI 冷启 3/3；G5 A/B 3 次失败回落；G6 i915 DSI + AX211 Kconfig（【未证实】需硬件 SID 反查）；G7 固件 blob 决策；G8 现场诊断通道（MateBook E 无串口，需 QEMU 先验证 framebuffer dump/netconsole）。
- **4 项用户授权**：① 仅写 AOS 槽位、不动现有系统分区 + 全盘镜像备份；② 改 UEFI 启动顺序 / 注册删除 EFI entry；③ Secure Boot 禁用或 enroll 自有密钥（二选一，都改固件状态）；④ AX211 iwlwifi blob 是否入镜像（D4=A 已允许，但仍须记 provenance 例外）。
- **否决**：任何 kexec 重试（历史已判死路）；无诊断通道开窗口；静态门未 PASS「先试试看」；授权范围不明。
- AX201/AX211 最小内核 5.2/5.14，6.18.67 满足（README 一手）；固件热插拔加载、不进内核镜像。

---

## 8. 验收口径（全局否决，fail-closed）

1. **配方 ≠ 产物 ≠ 运行时**：`config.min` 改了不算内核支持 BPF；必须重编 bzImage + 更新 bundle + QEMU 门（§S4）。冻结 bundle 的 `config-6.18.67` 本轮复核仍为 `# CONFIG_BPF_SYSCALL is not set`，改前不得宣称 PASS。
2. **哈希 pin 纪律**：SHA256 必须来自官方清单/attestation，不估算、不复制猜测；`PINS-TO-APPLY.md` 是单一真相源；缺精确 URL 即拒「同构猜测」；缺项写「待构建机获取」，不塞 lock 充数。
3. **fail-closed**：`preflight.sh` 报 `S2_SPIKE_READY=NO` 不得强跑；两个 spike 缺件即非零退出、不降级；本机已验证这些行为，但**验证的是脚本行为，不是编译成功**。
4. **不写假 PASS**：spike 失败 → 如实上报成本上修，**绝不默默退回 D3=A / D1=A**（这正是 D3=B 否决的口径欺骗）；未实测项标 `UNVERIFIED` / `DEFERRED`。
5. **宿主件零混入**：宿主 iasl/NASM/Python/pyelftools/iasl 混入固件或工具链 → 停（H4）；bison/flex/m4 用锁内源码，禁止 `/usr/bin` 版本。
6. **submodule 逐 pin**：14 个全部固定 SHA256，禁止浮动 HEAD；漏 pin OpenSSL → 停；摄入跑 blob `file` 扫描。
7. **A/B 校验链不可破**：`run-qemu.sh` manifest/SHA256 校验被 A/B 改造破坏 → 停，先修校验；`grep -R 'ostree\|bootc' build/minimal-vm/` 无命中。
8. **核心可移植性门**：`nm -u aos_core.o` 白名单 8 符号，出现 malloc/socket/open/fsync/time 即 CI 失败；P5 冻结项 `/var/lib/aos` root:root 0750、unit 只 `ExecStart=/usr/bin/aos-core`、禁止 agent 逻辑写进 shell。
9. **软降级的诚实标注**：OVMF 若走「外部固件 + provenance」过渡，必须显式写 `firmware=PROVIDED_UNVERIFIED_STRICT_CHAIN_EXTERNAL`；D3=B 下固件必须是严格链产物，不得两头占。
10. **许可边界**：H5（LGPL-2.1 systemd-boot 静态 EFI 重分发）发布前法务确认；elfutils LGPLv3+ 静态链接分发口径记录；可选 blob（E1000/iPXE/Secure Boot 默认密钥）全部关闭并 provenance 声明。

---

## 9. 风险登记（按严重度）

| # | 严重度 | 风险 | 触发条件 | 缓解 | 归属 |
|---|---|---|---|---|---|
| R1 | 🔴 阻塞 | 无 Linux 构建机（无 REMOTE） | 当前状态 | **请老道给 `REMOTE=user@host`**；在此之前 S1 之后全部 DEFERRED，不写假 PASS | team-lead / 老道 |
| R2 | 🟠 高 | D1=B 成本上修（8–9 树、12–25 人天） | spike-A 不过或构建时间/磁盘超预期 | 2–4 人天 PoC 先校准；不过止损回 D1=A；共享层摊薄 | 工程侧 |
| R3 | 🟠 高 | D3=B 成本上修（12–18 人天） | spike-B 3 天盒内产不出严格链 CPython/iasl | 如实上报，不默默降级 D3=A；EDK2 首次调测单列 | 工程侧 |
| R4 | 🟠 高 | 决策门未确认（Python+CMake 进链） | 老道未显式签批 | S0 阻塞门；不接受则 D1 回 A | 老道 |
| R5 | 🟠 高 | 三链前置分叉（Python/CMake/OpenSSL 各做各的） | 逐链独立采购 | S3 共享工具链层一次建、统一 pin | 工程侧 |
| R6 | 🟡 中 | 内核 BPF 改动致 P5 3/3 冷启回归 | 重编后回归 | 回滚该 Kconfig，不硬推（p8-plan 全局否决） | 工程侧 |
| R7 | 🟡 中 | LLVM pin 置信度 A-（官方无 SHA256 清单） | 未验签即摄入 | 构建机补 `gh attestation verify` / `gpg --verify` + `sha256sum -c` | 工程侧 |
| R8 | 🟡 中 | CO-RE 隐性前置（pahole + DEBUG_INFO_BTF） | systemd v255 强制 CO-RE | S2 后补查 `src/bpf/`；若需则 +1–2 人天并重开阶段 | 工程侧 |
| R9 | 🟡 中 | EDK2 可选 blob（iPXE/E1000）、LGPL 合规 | 开网络启动 / E1000 / 发布未确认 | 全关 + 树内 VirtioNetDxe；H5 法务确认 | 工程侧 + 法务 |
| R10 | 🟡 中 | 真机无诊断通道（G8 未证实） | 黑屏无信息 | QEMU 先验证 framebuffer dump/netconsole；无通道不开窗口 | 工程侧 |
| R11 | 🟡 中 | ESP32 Wi-Fi/BT 闭源 Object 库 + QEMU ❌ | 承诺 ESP32 联网 | 明确最小身体不含 Wi-Fi；V3 一手为据；X/C6 不做 | 产品 + 工程 |
| R12 | 🟢 低 | 14 submodule 隐含预编译件未穷尽 | 摄入时混入 blob | 逐 pin `file` 扫描（S5pin） | 工程侧 |

---

## 10. 未验项清单（不得写成 PASS）

| # | 未验项 | 当前级别 | 升级动作 |
|---|---|---|---|
| U1 | 两个 spike 的实际编译（D1 clang BPF / D3 CPython+NASM+iasl） | 本机仅 fail-closed 验证；实编 **DEFERRED** | 需 REMOTE → B 执行 |
| U2 | 内核 BPF 运行时（BTF / bpf 挂载）与 bundle 重编 | **UNVERIFIED**，冻结 bundle 未改 | S4 |
| U3 | systemd-boot 实际编出（P5 `efi=false` 未编入） | **UNVERIFIED** | S5c |
| U4 | EDK2 14 submodule 逐 pin blob 穷尽扫描 / BaseTools 仅 stdlib | **未证实** | S5pin / S5b 实测 |
| U5 | LGPL-2.1 systemd-boot 静态 EFI 重分发合规（H5） | **未证实** | 法务确认 |
| U6 | systemd BPF 骨架是否强制 CO-RE（pahole + DEBUG_INFO_BTF） | **未证实** | S2 后补查 `src/bpf/` |
| U7 | CPython 最小 stdlib 对 zlib 的隐性依赖（zipfile/gzip） | **未证实** | S3 实测，触及则补 H1 |
| U8 | P6 wpa_supplicant + networkd QEMU 3/3 | QA 中，无 evidence | S7 |
| U9 | A/B 3 次失败自动回落 + boot counting bless | **未做** | S6 |
| U10 | UEFI 冷启 3/3（含 systemd-boot + AOS_UEFI_PASS_THROUGH=yes） | **未做** | S6 |
| U11 | P7 QA 收口 + `nm -u aos_core.o` 白名单接 CI + FreeRTOS port | **进行中 / UNVERIFIED** | P7 收口 |
| U12 | 真机 G6（i915 DSI + AX211 Kconfig）、G8（无串口诊断通道） | **未证实** | 硬件 SID 反查 + QEMU 模拟 |
| U13 | riscv32 cross 严格链能否由 P1/P2 宿主工具链编出 | **未证实**（ESP32 专项） | T-ESP A 阶段实跑 |
| U14 | ARM64 全量身体落地 | **待验证**，未立项 | T2 专项 |

---

## 11. 明确的下一步（阻塞项优先）

1. **【最高优先 / 唯一硬阻塞】请 team-lead 向老道索取 `REMOTE=user@host`**（构建机）。没有它，S1 之后全部无法执行；本机 macOS 只能继续做只读查证与 fail-closed 脚本验证。**这是本计划能否启动的第一道门。**
2. **并行的零成本门**：S0 —— 请老道显式确认「接受 CPython + CMake 两棵大树进严格链」以及 D1=B / D3=B / D2=A / D4=A 四决策不变。不接受新增源码树则 D1 回退 A、S3/S4 的 D1 分支注销。
3. **拿到 REMOTE 后按固定顺序执行**（不可跳步）：
   `./build/sync-to-builder.sh` → `fetch-sources.sh`（10 个 tarball SHA256 逐字节校验）→ `apply-pins.sh` → **LLVM 验签**（attestation/GPG + `sha256sum -c`）→ `preflight.sh`（须 `S2_SPIKE_READY=YES`）→ `clang-poc.sh` / `build-tools.sh`。
4. **spike 结果分叉处理**：A 过 → D1 技术风险清零，进 S3；A 不过 → 止损回 D1=A 并重报成本。B 过 → 进 S5；B 3 天不过 → 如实上修成本，不默默降 D3=A。
5. **产品优先线并行**：S4 内核重编（BPF 配方 → 产物）与 S7 网络四层收口不被 S5/S6 阻塞；先交「Linux 文本终端 + wpa_cli + headless Agent 文本回执」的首轮验收，图形桌面不做前置。
6. **汇编提示给 team-lead**：本文与产品设计方案共用同一事实底座（README / CHANGELOG / P8 研究 / MEMORY.md），本文件不重写产品定位；两份文档合订时，产品方案给「为什么」，本计划给「怎么建、何时验、谁拍板」。

---

## 12. 一手资料与本轮核验索引

- 本轮联网复核（访问 2026-12-17）：LLVM `llvmorg-23.1.8/llvm/CMakeLists.txt`（V1）；systemd `v255.7/tools/elf2efi.py`（V2）；Espressif `esp-toolchain-docs/main/qemu/README.md`（V3）。
- 仓库内证据：`README.md`、`CHANGELOG.md`（v2.1.0）；`build/p8-spike/README.md`、`PINS-TO-APPLY.md`；`deliverables/research/p8-plan-2026-12-16.md`、`p8-bpf-capability-decision.md`、`p8-d1-bootstrap-preflight-2026-12-17.md`、`p8-d3-edk2-bootstrap-preflight-2026-12-17.md`、`p8-s1-pin-sources-2026-12-17.md`、`p8-s1-pin-llvm-cmake-2026-12-17.md`、`esp32-strict-toolchain-feasibility-2026-12-16.md`；`deliverables/gstack/feature-dev-p8-kickoff-2026-12-17.md`；`deliverables/software-company/aos-baseline-scope-2026-12-09.md`；`.workbuddy-ai/memory/MEMORY.md`。
- 本轮亲自复核的仓库状态：`git status` 干净；`build/packages/linux/config.min:30-37` 含 BPF 4 项；`verify-config.sh:81-84` 有 4 断言；`build/packages/linux/aos-kernel-bundle-strict/config-6.18.67:120` 仍 `# CONFIG_BPF_SYSCALL is not set`（冻结产物未改）；`build/strict-base/pins/sources.lock` 新链 pin 计数 = **0**（落库留构建机）。

> 本计划中所有【推断】成本数字均需 spike 校准；所有【未证实】项在升级为事实前不得进入对外 PASS 表述。关键决策请由老道/team-lead 复核。

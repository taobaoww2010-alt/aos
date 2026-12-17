# AOS 底座与基础范围：工程界定（代码级落点）

> 日期：2026-12-09　角色：软件架构师　工作区：`/Users/amyyu12/Documents/aos`
> 定位：回答「地基是什么、边界在哪、现有代码怎么处置」。**不是** PRD、里程碑、风险表或人日估算。
> 证据规则：一手 URL 标访问日期；代码结论标 `文件:行号`；查不到的一律写「未核实」。
> 上游输入：`aos-codebase-analysis-2026-12-09.md`（下称「梳理文档」）、`aos-malleable-layer-deep-dive-2026-12-09.md`（下称「可塑层文档」）——本文承接其 AgentSelf / WillState / WillMutation / will.jsonl / 四道防学错门设定，不重新发明。

---

## 0. 一句话地基与三个不可谈判的边界

用户原话（本轮拍板）：「aos 是在一套完全开源可控的 linux 代码上，我们进行的完整编译发布的」；「自己从 Linux 内核往上搭」；「我们只负责给出最基础的架子，其他的需要才是被热插拔装上的」。

据此，基础范围被三条边界锁死：

1. **本体边界**：整机运行代码（含编译器）由我们锁定的上游源码 + 一段 256B 可审计文本种子 + 我们仓库内的构建脚本逐阶段自举产出；**任何不透明预编译二进制**（宿主 gcc/rustc、发行镜像、koji RPM、npm tarball、CDN 工具、闭源 blob）不得进入默认底座。
2. **最小边界**：基础 = 最小可启动 + agent 骨架。视窗合成只是「界面接口」，不是 OS 本身；驱动 / 服务 / skills / 应用一律热插拔。
3. **身份边界**：OS 自身持有持续的 `AgentSelf`（`可塑层文档:274,446-448` 决策 A 方案 2）；LLM 只是可插拔的逻辑单元（CPU），知识属于 OS 且跨模型持久（`可塑层文档:1043-1091`）。

```mermaid
flowchart TB
    subgraph BODY["身体：源码自建内核 + 设备/网络/存储"]
        K["Linux 内核（上游 tarball 自编译）"] --> U["udev / 网络栈 / 文件系统"]
    end
    subgraph NERVE["神经：agent 骨架（进基础）"]
        IPC["aos-ipc：Unix socket NDJSON 契约"] --- ST["AosState + AgentSelf（记忆）"]
        ST --- GW["意志网关 Will* + 投影器"]
    end
    subgraph FACE["界面接口（非 OS 本体，最小骨架可 headless）"]
        UI["合成器显示路径 / shell 进程"]
    end
    subgraph OPTIONAL["热插拔器官（默认底座之外）"]
        OPT["HUD / 面板 / 语音 / 截屏 / 应用 / OpenCode / 闭源固件"]
    end
    BODY --> NERVE --> FACE
    OPT -.->|"按需挂载到 IPC 契约"| NERVE
```

---

## 1. 「完全开源可控」的可执行工程定义（问题 1）

用户拍板（2026-12-09）：地基必须是**零不透明预编译二进制**。唯一允许进入自举链起点的是一段**可逐字节审计的 256 字节文本种子（hex0 seed）**——它是「可打印文本 + 可人工核对」，不是不透明二进制。这与数学意义的「零种子」不同，必须诚实说明：它把信任面从「信任一个编译好的 gcc/rustc」缩小到「信任一段 256B 文本 + 一套可审计的自举脚本 + 逐阶段哈希一致」。

### 1.1 S/M/C 三级分类

| 级别 | 定义（可判定） | 典型对象 | 处置 |
|---|---|---|---|
| **S 源码自编译** | 源码 tarball/git tag 固定 + SHA256 + 构建脚本在我们仓库 + 产物可复现；编译器本身由 M 级自举产出 | 内核 6.18.67、glibc、init、引导器、`aos-ipc`、agent 骨架 | 默认底座全部，逐项列入 `SOURCES.lock` |
| **M 最小可审计种子** | 可逐字节审计的文本种子 + 纯源码自举程序；hex0 种子必须在 Phase 0 与编译产物哈希一致 | 256B hex0 文本种子、mescc-tools/M2-Planet 源码、mrustc 源码、GCC 源码 | 仅用于启动自举链；全程哈希校验，产物纳入 SBOM 的 `M` 段 |
| **C 禁止进底座** | 任何不透明预编译二进制 / 发行件 / 闭源 blob | 宿主预编译 gcc/rustc、Fedora bootc 镜像、koji RPM、npm tarball、CDN 工具、i915/wl.ko 闭源 blob | 正式链禁用；仅 dev 演示轨或可选层 |

判定口诀：**正式地基里只允许「源码 + 一段可打印的 256B 文本种子 + 由此产出的编译器」；任何拿来即用的预编译编译器/发行件都是 C 级，不得进底座。**

### 1.2 自举链：从 256B 文本种子到 GCC+Guile、再到 Rust

**总纲**：bootstrappable.org（https://bootstrappable.org/ ，访问 2026-12-09）原文：「opaque binaries are a threat to user security and user freedom since they are not auditable; our goal is to minimize the amount of bootstrap binaries」，并说明编译器自举的 chicken-and-egg 问题。这正是用户拍板的依据。

**stage0-posix / mescc-tools 路线**：https://github.com/oriansj/stage0-posix README（访问 2026-12-09）原文要点：从 `bootstrap-seeds` 中「a single 256 byte seed」出发；Phase 0 用编译出的 hex0 与种子对比「ensure the hex0 seed is untainted」；路径 hex0 → hex1 → hex2 → M0 → `cc_*` → M2-Planet（Phase 5）→ M2-Planet 自举（Phase 14）→ … → GCC+Guile；「The ultimate goal is for this to bootstrap all the way up to GCC」「Everything you need to go from Hex0 to GCC+Guile is just a kaem.run away」。支持 AMD64/x86/AArch64/RISC-V；推荐直接运行 `kaem-optional-seed` 而非依赖宿主 shell。关键限制原文：「There is only one 'missing' part that is not bootstrappable from the hex0 seed; a kernel」，README 称由 https://github.com/fosslinux/live-bootstrap 与 https://github.com/ironmeld/builder-hex0 解决到固件层——**我们尚未实跑，标「未核实」**。

**Rust 路线（绕开官方预编译 stage0）**：https://github.com/thepowersgang/mrustc README（访问 2026-12-09）原文：用 C++ 写的「simple」Rust 编译器，「able to bootstrap a 'recent' rustc」；「Builds working copies of rustc and cargo from a release source tarball」；「Currently tested to fully bootstrap (with a binary-equal 1.91.1) version 1.90.0」；代码生成输出高层 C 交外部 gcc（「getting an external tool (i.e. gcc) to do the heavy-lifting」）；需 C++14 编译器；x86-64 Linux GNU 是完整 bootstrap 测试过的目标。限制：不适合日常开发、错误信息差、未实现 MIR borrow checker、并行构建建议 `PARLEVEL=1`。这条路径替代官方 bootstrap 的「下载预编译 beta rustc 作为 stage 0」（官方 Inside Rust Blog https://blog.rust-lang.org/inside-rust/2025/05/29/redesigning-the-initial-bootstrap-sequence/ ，2025-05-29；rustc-dev-guide https://rustc-dev-guide.rust-lang.org/building/how-to-build-and-run.html ，访问 2026-12-09）——**用户拒绝后者，官方 stage0 不得进正式链**。

**gccrs 状态**：https://gcc.gnu.org/projects/rust/ 抓取返回 404（访问 2026-12-09），当前状态标「未核实」，不作为地基路径断言。

**为什么不再用 LFS 标准路线作地基**：LFS 12.4（https://www.linuxfromscratch.org/lfs/view/stable/ ，访问 2026-12-09）宿主要求页（https://www.linuxfromscratch.org/lfs/view/stable/chapter02/hostreqs.html ，访问 2026-12-09）要求宿主预装 GCC-5.4 / Binutils-2.13.1 等二进制工具链，起点是不透明预编译编译器，属 C 级——**不再作为正式地基**，只能留在 `build/dev/` 演示轨并标注「非地基」。（中文开发版目录 https://lfs.xry111.site/zh_CN/development/ ，访问 2026-12-09，仅作版本参考、待稳定版核对。）

### 1.3 自举链审计四要素（缺一不可）

1. **固定**：256B hex0 种子 + 所有源码版本 + URL + SHA256 写入 `build/bootstrap/SOURCES.lock`，改一行即触发全链重建。
2. **逐阶段哈希一致**：Phase 0 编译出的 hex0 必须与种子逐字节一致（stage0-posix README「ensure the hex0 seed is untainted」）；M2-Planet / mrustc / GCC 每一阶段产物哈希登记并复算。
3. **清单化**：SBOM 分 `M`（种子与自举源码版本）/ `S`（源码自编译产物）/ `C`（可选层，默认空）三段，发布产物附 SBOM 附件（`build/release.sh:41-44` 现只有 SHA256SUMS）。
4. **可复现**：同一 `SOURCES.lock` + git HEAD 两次构建产物哈希一致；`git rev-parse HEAD` 注入镜像标签与 `RELEASE.txt`（`可塑层文档:414` 已有雏形）。

### 1.4 现有 AOS 组件的 S/M/C 归类（把定义落到实物）

| 组件 | 现状证据 | 归类 | 目标态 |
|---|---|---|---|
| 宿主预编译 gcc / rustc | LFS hostreqs 官方页（见 1.2 的 URL） | **C** | 正式链禁用；仅 dev 演示轨 |
| Fedora 44 bootc 基础镜像 | `os/Containerfile:11-12` | **C** | 删除，换 `build/bootstrap` 自编译 base |
| 内核 7.2.15 RPM | `os/Containerfile:43-55` | **C** | 删除，kernel.org tarball 自编译 |
| mise | `os/Containerfile:102-111`（CDN tarball） | **C** | 默认删除，dev 轨保留 |
| OpenCode 引擎 | `build/fetch-opencode.sh:31-45`（npm tarball） | **C** | 降级可选层 |
| i915 DMC/GuC blob / `wl.ko` | `os/Containerfile:33-34,83-100`、`os/packages/base.list:68-69` | **C** | 默认底座移除，进 `firmware-optional/` |
| 256B hex0 文本种子 | stage0-posix README（`bootstrap-seeds`，见 1.2） | **M** | 唯一保留的可打印文本种子，Phase 0 哈希一致 |
| stage0-posix / M2-Planet / mescc-tools 源码 | https://github.com/oriansj/stage0-posix | **M** | 源码入树，自举产出 GCC+Guile |
| mrustc 源码 | https://github.com/thepowersgang/mrustc | **M** | 源码入树，自举产出 rustc/cargo |
| GCC 源码 | https://gcc.gnu.org/ | **M** | 由 M2-Planet 产出后再自举 |
| 自研 shell（28 crate） | `build/build-shell.sh:58,62-63` | **S** | 保留，按第 4 节收缩到基础/骨架 |
| skills / themes / `will.default.toml` | `os/Containerfile:124-126` | **S** | 保留，纳入源码树 hash 校验 |

这张表是「零不透明预编译二进制」能否验收的检查单：正式镜像里若出现任何 C 级项，或 M 段缺少 hex0 种子哈希一致证据，地基即未达成。

---

## 2. 最小可启动的精确组件清单（问题 2）

### 2.1 内核主线：已拍板 LTS 6.18.67（结合 i915 事故链）

一手事实：kernel.org（https://www.kernel.org/ ，访问 2026-12-09）Latest Release = stable 7.3.8（2026-12-06）；mainline 7.4-rc6（2026-12-06）；longterm **6.18.67 / 6.12.121 / 6.6.164 / 6.1.194**（均 2026-12-06）；5.15.227 与 5.10.276 已标 EOL。

AOS 事故链（`os/Containerfile:38-46`）：7.3.4/7.3.5 上，下游 i915 补丁只保证「继承固件态的首次 modeset」，而自研 `aos-comp`（Smithay）会做 full userspace modeset → 补丁强写固件时序（HTOTAL=2880/1280/1-stream）与 7.3 内核标准校验（4060/2560/2-stream）冲突 → `pipe state doesn't match!` 花屏；补丁作者仅在 v7.2 + KDE 验证过。于是降到 `KERNEL_PIN=kernel-7.2.15-200.fc44.x86_64`，从 koji 归档 RPM 本地安装（`Containerfile:43-52`）——**这正是「拼装别人二进制」的反模式，已排除**。

**已拍板：内核主线锁定 LTS 6.18.67，从 kernel.org tarball 自行编译，不再使用 koji RPM；不设 stable 备选（用户 2026-12-09 拍板）。** 依据：LTS 维护窗口长、源码树稳定，符合「长期可复现地完整编译发布」。代价（已在 §7 记录）：i915 DSI 补丁需在 6.18 上重新移植并做真机验证——**成败未核实**；花屏根因是我们自己的 Smithay modeset 时序问题，需同步修 `aos-comp` 的 modeset 路径。无论补丁结果如何，都不回退到别人构建的 RPM。

### 2.2 组件清单（基础 vs 热插拔）

下表中「基础」= 进最小可启动底座；「可选」= 热插拔层。版本策略统一为：**从官方 URL 取固定 tag/tarball + SHA256 入 `SOURCES.lock`；稳定版精确版本未核实者标注，不由开发版冒充。**

| 组件 | 上游项目 + 官方 URL | 版本固定策略 | 许可证（上游声明，需逐项复核） | 归属 |
|---|---|---|---|---|
| 内核 | Linux kernel.org，https://www.kernel.org/ | **已拍板 LTS 6.18.67**，tarball + `CONFIG` 入树 | GPL-2.0 | **基础** |
| 引导器 | systemd-boot（systemd，https://systemd.io/）；GRUB（https://www.gnu.org/software/grub/）备选 | 随 systemd 固定 tag | LGPL-2.1+ / GPL-3.0 | **基础**（现状已用 systemd-boot，`os/packages/base.list:41-42`） |
| libc | glibc（https://www.gnu.org/software/libc/）；musl（https://musl.libc.org/）评估中 | 固定 tag；稳定版 12.4 精确版本**未核实**（开发版目录显示 Glibc-2.43，待稳定版核对） | LGPL-2.1+ / MIT | **基础**（glibc，兼容现有 workspace crate） |
| 核心工具链 | binutils / gcc / make / coreutils / sed / gawk / grep / bash（GNU，https://www.gnu.org/） | 固定 tag；**gcc 由 M 级 stage0-posix→M2-Planet 自举产出**，非宿主预装（开发版目录显示 Binutils-2.45.1 / GCC-15.2.0，待稳定版核对） | GPL / LGPL | **基础**（构建期；由自举链产出） |
| init | systemd（https://systemd.io/） | 固定 tag，与内核 API 匹配 | LGPL-2.1+ | **基础**（现有 21 个 `aos-*.service` 与 `aos-shell.target:5-8` 依赖 systemd user 语义，不能裁掉） |
| 设备管理 | udev（随 systemd）+ devtmpfs（内核内建） | 随 systemd | LGPL-2.1+ / GPL-2.0 | **基础** |
| 网络栈 | 内核内建（NET/INET/UNIX）+ iproute2（https://wiki.linuxfoundation.org/networking/iproute2） | 内核内建；iproute2 固定 tag | GPL-2.0 | **基础**（`aos-ipc` 用 Unix socket，是神经物理层） |
| 文件系统 | ext4（内核内建）+ e2fsprogs（https://e2fsprogs.sourceforge.net/） | 内核内建；工具固定 tag | GPL-2.0 | **基础** |
| 网络管理 | NetworkManager / wpa_supplicant | — | GPL-2.0 | 可选（`os/packages/base.list:58-61`） |
| Wi-Fi/蓝牙/音频固件 | linux-firmware 中可自由分发子集 | 按许可证白名单 | 逐包核 | 可选（闭源部分默认不进底座，见 §6） |

### 2.3 构建阶段（零预编译自举链）

```mermaid
flowchart LR
    S0["阶段0：256B hex0 文本种子<br/>M 级，Phase 0 哈希一致"] --> S1["阶段1：mescc-tools + M2-Planet<br/>hex0→hex1→hex2→M0→cc_*→M2-Planet"]
    S1 --> S2["阶段2：GCC+Guile 自举产出<br/>（M2-Planet 自举 Phase 14→…→GCC）"]
    S2 --> S3["阶段3：交叉工具链<br/>binutils + gcc，由自举 GCC 产出"]
    S3 --> S4["阶段4：内核 6.18.67 源码编译<br/>CONFIG.min + 模块"]
    S4 --> S5["阶段5：glibc + init + 引导器<br/>chroot 最终系统"]
    S5 --> S6["阶段6：mrustc（C++ 源码）→rustc/cargo<br/>从 release source tarball 自举"]
    S6 --> S7["阶段7：AOS 骨架（aos-ipc + comp 骨架）<br/>cargo build --workspace"]
    S7 --> S8["阶段8：verify + SBOM(M/S/C) + 签名发布"]
```

**未核实的缺口**：stage0-posix README 原文「There is only one 'missing' part that is not bootstrappable from the hex0 seed; a kernel」——README 称由 live-bootstrap（https://github.com/fosslinux/live-bootstrap）与 builder-hex0（https://github.com/ironmeld/builder-hex0）解决到固件层，路径阶段 4 的「内核从种子自举」到固件层**我们尚未实跑，标「未核实」**；当前阶段 4 先以「自举 GCC 编译 kernel.org tarball」落地，内核/固件层完全自举作为后续验证目标。

### 2.4 内核版本取舍对照（已拍板 LTS 6.18.67）

| 维度 | stable 7.3.8（已排除） | LTS 6.18.67（已拍板） | 旧状态 7.2.15（已排除） |
|---|---|---|---|
| 上游支持周期 | 短期，随 7.4 发布滚动 | 长期维护（kernel.org 标注 longterm，2026-12-06） | 已不在 dnf 仓库，靠 koji 归档（`Containerfile:44`） |
| 源码可复现性 | 可（tarball + config 入树） | 可（同上，且窗口更长） | 否（RPM 是别人构建的二进制） |
| i915 DSI 补丁基线 | 事故链中的冲突版本（7.3.4/7.3.5 花屏，`Containerfile:39-42`） | 需重新移植，成败**未核实** | 补丁作者验证过的版本（仅 v7.2 + KDE，`Containerfile:42`） |
| 与自研 Smithay 的兼容 | 需修 modeset 时序冲突 | 需修 modeset 时序冲突（同一根因） | 靠锁内核规避，掩盖问题 |
| 固件依赖 | 仍需 i915 blob | 需核实上游开源回退是否可用 | 强依赖 blob（`:33-34`） |

结论：既然 stable 与 LTS 在 i915 上都要做移植/修复工作，按用户拍板选维护窗口更长、更符合「整机由我们长期编译验证发布」的 **LTS 6.18.67，不设备选**。7.2.15 的「已验证」是**依赖别人的 RPM + 闭源 blob + 未修我们自己的 modeset**换来的，已排除出地基。

### 2.5 最小可启动的验收判据（怎么证明基础够了）

最小系统不追求功能完整，只要求四件事可验证：

1. **能启动到 init**：内核自行编译、引导器加载、rootfs 挂载、udev 建 `/dev`、init 拉起骨架单元；无 dracut initramfs（默认配置下）。
2. **能证明 agent 存在**：headless 启动 `aos-ipc` + 骨架路径，提交一条 `WillPatch` → `will.jsonl` 出现一条 generation 记录 → 广播 `WillApplied`（见 §3.2 时序）。
3. **能证明边界干净**：镜像内扫描不到任何宿主预编译编译器或 C 级项；SBOM 的 `M` 段恰好列出 hex0 种子与自举源码版本，且 Phase 0「编译出的 hex0 == 种子」哈希一致（stage0-posix README）。
4. **能证明可复现**：同一 `SOURCES.lock` + git HEAD 两次构建，关键产物哈希一致（差异必须可解释）。

---

## 3. agent 骨架的最小实现（问题 3）

### 3.1 骨架在最小系统里靠什么存在

骨架 = **神经**，不是界面，也不是应用。四件足以让 agent 存在：

| 能力 | 载体 | 代码落点 | 状态 |
|---|---|---|---|
| 状态即记忆 | `AosState` + `AgentSelf` 一等字段 | `compositor/crates/aos-comp/src/state.rs:219-391`（现状权威）；新增 `agent_self` / `will_generation`（`可塑层文档:336,441`） | 需改 |
| 意志接口 | `WillState` / `WillMutation` + `Will*` 协议 | `compositor/crates/aos-ipc/src/will.rs`（新增，`可塑层文档:301-326`）；`proto.rs:58-258/260-482` 加变体 | 需新增 |
| 落盘记忆 | `~/.config/aos/state.toml` + `~/.local/state/aos/will.jsonl` | 网关写（`ipc_bridge.rs:290-554`），append-only + 快照回滚（`可塑层文档:399,404`） | 需新增 |
| 感官/手脚最小契约 | `Request::Will*` 下发 + `Event::WillChanged/WillApplied` 回报 | `proto.rs`；顺带修 D-IPC-4 的 `request_id`（`梳理文档:679`、`可塑层文档:389`） | 需改 |

**最小可执行体**：`aos-ipc`（契约）+ `aos-comp` 中「`AosState` + 意志网关 + headless 启动路径」+ 出场默认 `os/rootfs/etc/aos/will.default.toml`（新增）。这条路径**不依赖任何 UI crate、不依赖 LLM 引擎**即可证明「OS 即 agent」：agent 提交一条 `WillPatch` → 网关校验授权 → 写 `state.toml`/`will.jsonl` → 投影 → 广播 `WillChanged`。

### 3.2 协议落实位置（只给落点，不写代码）

- `compositor/crates/aos-ipc/src/proto.rs:260-482`：新增 `WillGet` / `WillPatch{actor,path,new,reason}` / `WillSnapshot{label}` / `WillRollback{to_generation}`；`:58-258` 新增 `WillChanged` / `WillApplied{request_id,...}`（枚举边界与现状 `梳理文档:185` 一致）。
- `compositor/crates/aos-ipc/src/will.rs`（新增）：`WillState` / `WillMutation` / 强类型 `WillPath`（避免 `proto.rs` 中 `String` 117 次弱类型债，`梳理文档:221`）。
- `compositor/crates/aos-comp/src/ipc_bridge.rs:290-554`：意志网关分支，授权模型扩展 `auto_reply()`（`aos-agent-chat/src/main.rs:707-722`）加 `system-mutate`，`/usr` 与内核/服务字段一律拒绝（`可塑层文档:458`）。
- `compositor/crates/aos-comp/src/will_apply.rs`（新增）：投影器，复用 `ipc_bridge::apply_theme`（`梳理文档:229`）。
- `compositor/crates/aos-comp/src/state.rs`：加 `agent_self` / `will_generation`；`compositor/crates/aos-will/`（新 crate，CLI）；`os/rootfs/etc/aos/will.default.toml`（新增出厂默认，编译链可验证）。
- 知识跨模型持久：承接 `可塑层文档:664-706` 的 `mind.rs` / `mind_project.rs` / `distill.rs`，其中 `will.jsonl` 是唯一意志真相源；四道防学错门（`可塑层文档:1004-1035`）保持原设定。

```mermaid
sequenceDiagram
    participant A as AgentSelf 的执行器（任意 harness）
    participant GW as 意志网关 ipc_bridge
    participant W as state.toml
    participant L as will.jsonl
    participant ST as AosState + AgentSelf
    participant SH as 可选 shell 进程/界面
    A->>GW: WillPatch{actor,path,new,reason,request_id}
    GW->>GW: 授权校验（system-mutate / 拒 /usr）
    GW->>W: 读旧值→patch→temp+rename 原子写
    GW->>L: append WillMutation{generation,old,new,reason}
    GW->>ST: 投影后更新权威字段 + will_generation
    ST-->>SH: Event::WillChanged（热重载，界面按需订阅）
    GW-->>A: Event::WillApplied{request_id,ok}
```

### 3.2.1 最小 IPC 契约集合（骨架只需要这几条）

骨架的协议面刻意收窄，避免把 67 个 `Request` 变体（`梳理文档:220`）全带进基础：

| 方向 | 契约 | 最小集合 | 现有对应 |
|---|---|---|---|
| 意志写入 | Request | `WillGet` / `WillPatch` / `WillSnapshot` / `WillRollback` | 新增（`可塑层文档:374-385`） |
| 意志回报 | Event | `WillChanged{generation,actor,path,reason}` / `WillApplied{request_id,ok}` | 新增（同上） |
| 查询（保留） | Request | `Subscribe` | `server.rs:94-100` 订阅模型 |
| 关联 | 协议 | `request_id` 字段 | 补 D-IPC-4（`梳理文档:679`） |

不需要进骨架的：全部 `Agent*` 对话事件、`Window*` / `Workspace*` 界面类请求——它们是「界面接口」与「热插拔器官」的契约，按需通过订阅接入，不作为基础启动路径的依赖。

### 3.2.2 「状态即记忆 / 服务即感官 / 应用即手脚 / 配置即意志接口」的代码落点

用户模型的四句话逐条对应到代码，避免停留在口号：

| 模型表述 | 工程落点 | 证据 |
|---|---|---|
| 状态即记忆 | `AosState` 权威 + `AgentSelf` 字段 + `will.jsonl` 账本 | `state.rs:219-391`；`可塑层文档:274,336` |
| 服务即感官 | 系统状态 worker 读 wpctl/nmcli/蓝牙/upower → `Update` → 广播 | `aos-comp/src/system.rs:198-240,618-721`（`梳理文档:70`） |
| 应用即手脚 | agent 的动作通过 skills / 意志网关落到系统，而非直接写 `/usr` | `aos-skills/main.rs:93-139`；`可塑层文档:398,458` |
| 配置即意志接口 | `state.toml` 单一意图文档 + `WillPath` 编译期约束可写字段 | `可塑层文档:301-326,390` |
| LLM 只是逻辑单元 | `dispatch()` 改为「知识直达优先、按需调模型」 | `可塑层文档:1054-1091`；现状无条件调用见 `梳理文档:1048` |

### 3.3 现有 crate 的骨架定位

- **必须进基础/骨架**：`aos-ipc`（神经契约，`compositor/crates/aos-ipc/src/lib.rs:1-7` 明确「不依赖 Smithay 与 Slint，Agent 侧也能直接复用」）、`aos-comp` 的状态与网关部分（`state.rs:219-391`）。
- **骨架最小可执行体的外围**：`aos-shell-kit`（客户端框架，`可塑层文档:439`）、`aos-theme`（意志投影的现有载体，`梳理文档:229`）、`aos-skills`（能力注册/模板，`aos-skills/src/main.rs:283-325`）。
- **完全不进基础**：所有 UI 进程、`aos-agent-chat`（LLM 执行器）、`aos-agentd`（资讯应用）、`aos-starmap`（知识可视化）、OpenCode 引擎。

---

## 4. 逐 crate 归属表（问题 4）

四选一：**进基础 / 骨架最小实现 / 热插拔器官 / 移出或重写**。28 个 workspace crate 全部给出判断，依据 = 职责 + 代码证据 + 身体-神经-界面模型对应。规模来自本次实测 `src/*.rs` 行数（与派工单给出的参考值略有出入，以实测为准）。

| # | crate（行数） | 归属 | 判断依据（职责 + 代码证据 + 模型对应） |
|---|---|---|---|
| 1 | aos-ipc (2108) | **进基础** | 神经契约本身；`lib.rs:1-7`「唯一状态权威 + Unix socket NDJSON + 不依赖 Smithay/Slint」。无它则身体/界面无法互联 |
| 2 | aos-comp (9702) | **骨架最小实现** | 持有 `AosState`（`state.rs:219-391`）与意志网关落点 = 记忆与神经中枢；但大部分是窗口/渲染（界面接口），须可 headless 裁剪 |
| 3 | aos-shell-kit (1250) | **骨架最小实现** | 客户端 IPC + Tick + `apply_theme!` 宏（`可塑层文档:439`）；骨架对外的最小接入基座 |
| 4 | aos-theme (513) | **骨架最小实现** | 18 语义色槽 = 「配置即意志接口」的现有投影载体（`aos-ipc/theme.rs:25-47`，`梳理文档:229`） |
| 5 | aos-skills (451) | **骨架最小实现** | 能力注册/模板/`doctor`（`skills/main.rs:25-42,283-325`）；手脚的登记处，四道门证据校验依赖它 |
| 6 | aos-shell-bar (398) | 热插拔器官 | 顶栏，纯界面接口（进程全景 `梳理文档:39`） |
| 7 | aos-starmap (520) | 热插拔器官 | 知识可视化界面；且有未修 bug：`field.rs:123` 用 `agent.name` 读知识目录 vs `agentd/store.rs:58` 用 `agent.id` 建目录，不一致 |
| 8 | aos-hud (3395) | 热插拔器官 | 三块 HUD，界面接口（`梳理文档:40`） |
| 9 | aos-agent-panel (1271) | 热插拔器官 | 副驾面板，界面接口；`panel/main.rs:627-638` 合并 transcript |
| 10 | aos-agent-console (705) | 热插拔器官 | 控制台界面接口 |
| 11 | aos-capsule (752) | 热插拔器官 | 输入胶囊界面；`capsule/main.rs:355-419` 发 `ShowAgentPanel`/`AgentPrompt` |
| 12 | aos-launcher (1070) | 热插拔器官 | 启动器界面/手脚 |
| 13 | aos-menu (875) | 热插拔器官 | 菜单界面 |
| 14 | aos-control (843) | 热插拔器官 | 控制中心界面 |
| 15 | aos-lock (821) | 热插拔器官 | 锁屏界面 |
| 16 | aos-glance (1052) | 热插拔器官 | 概览界面 |
| 17 | aos-show (144) | 热插拔器官 | 展示界面 |
| 18 | aos-welcome (275) | 热插拔器官 | 首启派生配置；需改为从 `will.default.toml` 派生（`aos-welcome/main.rs:247-262`） |
| 19 | aos-notifyd (836) | 热插拔器官 | 感官扩展：通知（`zbus`，`Cargo.toml:94-95`） |
| 20 | aos-capture (444) | 热插拔器官 | 感官扩展：截屏 |
| 21 | aos-clipboard (400) | 热插拔器官 | 感官/手脚：剪贴板 |
| 22 | aos-idle (428) | 热插拔器官 | 状态机服务（`梳理文档:469`） |
| 23 | aos-voiced (259) | 热插拔器官 | 感官扩展：语音；`voiced/main.rs:92-119` 阻塞主循环属已知 bug（D-SYS-1） |
| 24 | aos-security (593) | 热插拔器官 | 策略服务；授权网关可复用其判断，但服务本身非启动必需 |
| 25 | aos-update (557) | 热插拔器官 | bootc 升级/回滚服务（`aos-update/main.rs:234-255`）；换源码底座后需重写更新语义 |
| 26 | aos-crash (552) | 热插拔器官 | 崩溃观测服务 |
| 27 | aos-agentd (2523) | **移出或重写** | 资讯抓取守护，只产文件不接 IPC（`agentd/main.rs:1-15`）；其知识库 `store.rs:55-84` 与 starmap 目录键冲突，且职责应并入骨架的 `distill`（`可塑层文档:702`） |
| 28 | aos-agent-chat (2735) | **移出或重写** | LLM 执行器：每 150ms 轮询、`dispatch()` 无条件调 LLM（`梳理文档:1047-1049`）；LLM 是可插拔 CPU，须重写为「知识直达 + 按需调用」（`可塑层文档:1054-1091`） |

分布：进基础 1 / 骨架最小实现 4 / 热插拔器官 21 / 移出或重写 2。**没有任何 UI crate 进基础**——视窗只是接口。

---

## 5. 现有构建链的处置（问题 5）

### 5.1 `os/Containerfile` 逐条处置

| 行号 | 现状 | 处置 |
|---|---|---|
| `:11-12` | `FROM quay.io/fedora/fedora-bootc:44` | **必删**：它是别人构建的二进制底座（`梳理文档:584`、`可塑层文档:184`） |
| `:26-36` | `dnf install` 六个 `.list` 的包集合 | **必删**：拼装发行包；清单内容迁入 `build/packages/` 作为**源码配方**（不是包名） |
| `:33-34` | 断言 i915 固件 blob `adlp_dmc.bin.xz` / `adlp_guc_70.bin.xz` | **移出**到可选固件层（见 §6） |
| `:38-55` | `KERNEL_PIN=7.2.15` koji RPM 本地安装 | **必删**：换 kernel.org 源码树自编译（见 §2.1） |
| `:57-75` | 覆盖补丁 `i915.ko.xz` + blacklist xe | **移出/条件删除**：补丁在 6.18 重新移植验证；闭源固件依赖降级可选 |
| `:77-81` | gstreamer libav/ugly-free 解码 | 热插拔（HUD 播放能力） |
| `:83-100` | RPM Fusion **nonfree** akmod 编译 `wl.ko` 固化 | **必删**：闭源模块进默认底座直接违反地基；降级可选并告知用户知情安装 |
| `:102-111` | mise CDN 预编译 tarball（且唯一缺 SHA256） | **必删**：预编译二进制；开发/演示环境可保留 |
| `:113-122` | COPY `build/shell/` + 下载 OpenCode + 30+ 个 `aos-*` 软链 | **拆分**：自研 shell（cargo 产出）保留但按第 4 节收缩；OpenCode 移可选层；软链按归属重列 |
| `:124-126` | COPY skills/ + themes/ | **保留**：可控源码输入，属意志接口的出厂默认（`可塑层文档:412`） |
| `:128-148` | rootfs 覆盖 + enable 一堆服务 | **精简**：只留 init/骨架必需单元；greetd/firewalld/tailscaled/sshd 等转热插拔 |

### 5.2 `build/*.sh` 处置

- **保留（S 级源码自编译）**：`build/build-shell.sh:58` 的 `cargo build --workspace`、`:62-63` 安装二进制；按第 4 节拆成「基础/骨架」与「热插拔」两组 target。注意：正式链里 `cargo`/`rustc` 由 §5.3 的 M 级 mrustc 自举产出，不得用宿主预装 cargo（C 级）。
- **重写**：`build/build-image.sh`——不再以 `podman build + bootc 基础镜像`为正式入口（现状 `:18-35,65-74`），改为消费 `build/bootstrap` 的产出；`--build-arg AOS_BASE` 仅保留为开发演示路径。
- **保留为开发/演示**：`build/build-staging.sh`（头部 `:BASE_IMAGE=quay.io/fedora/fedora:44`、`:RUST_IMAGE`、`:CARGO_MIRROR=ustc`，依赖 rootful podman + dnf + dracut）、`build/build-root-image.sh`、`build/build-installer.sh`、`build/build-iso.sh`、`build/release.sh`（现状 ISO 两路线不闭合，D-BUILD-4，`梳理文档:648`）。
- **必删/移可选**：`build/fetch-opencode.sh:31-45`（npm tarball 下载）。
- **扩展**：`build/verify-image.sh:17-145` 现只查「文件在不在、ldd 缺不缺」（`可塑层文档:263`）；升级为 SBOM 校验 + `will.default.toml` 一致性 + source-to-image 映射；`build/release.sh:41-44` 的 SHA256SUMS 升级为签名 + SBOM 附件。

### 5.3 新构建链目录建议（零预编译自举）

```
build/
  bootstrap/            # 阶段0-8：从 256B hex0 文本种子自举出整条链
    SOURCES.lock        # 每项：URL + tag + SHA256 + license + M|S|C 分级
    seeds/hex0          # 唯一保留的 256B 可打印文本种子（逐字节可审计）
    stage0-hex0.sh      # Phase 0：编译 hex0 并与种子逐字节比对（untainted 断言）
    stage1-mescc.sh     # mescc-tools/M2-Planet：hex0→hex1→hex2→M0→cc_*→M2-Planet
    stage2-gcc.sh       # M2-Planet 自举（Phase 14…）→ GCC+Guile
    stage3-cross.sh     # 自举 GCC 产出交叉 binutils + gcc
    kernel.sh           # kernel.org 6.18.67 tarball + config.min 编译
    stage4-mrustc.sh    # mrustc（C++ 源码）从 release source tarball 自举 rustc/cargo
    stage5-verify.sh    # 逐阶段哈希一致 + SBOM(M/S/C) + 签名
  packages/             # 每组件一配方（替代 os/packages/*.list 的 dnf 包名集合）
    linux/ glibc/ binutils/ gcc/ systemd/ grub/ iproute2/ e2fsprogs/
    aos-shell/          # compositor workspace 的基础/骨架 crate
    firmware-optional/  # 闭源 blob 与 wl.ko，默认不构建
  verify/               # SBOM 生成、复现比对、source-to-image 映射
  dev/                  # 现有 Fedora/bootc 脚本移入，仅开发/演示，标注「非地基」
```

**`build/dev/` 的硬约束**：移入的 `build-staging.sh` / `build-root-image.sh` / `build-installer.sh` / `build-iso.sh` / `fetch-opencode.sh` 全部依赖 Fedora 44 镜像、dnf、npm tarball、CDN 工具（证据见 §5.1-5.2），**只能作演示与兼容旧交付，不得据此宣称地基达成**；正式发布产物必须由 `build/bootstrap/` 全链产出。

**第一步改动清单（文件级，不实施）**：

1. 新建 `build/bootstrap/`（含 `seeds/hex0`）、`build/packages/`、`build/verify/`、`build/dev/` 目录与 `SOURCES.lock`（S/M/C 分级 + 校验和 + hex0 种子哈希）。
2. 新建 `build/bootstrap/stage0-hex0.sh`：实现 Phase 0「编译产物 == 256B 种子」逐字节断言，失败即中止（对齐 stage0-posix README 的 untainted 校验）。
3. `os/Containerfile`：对 `:11-12, :38-55, :83-100, :102-111, :113-122` 加 `TODO(baseline)` 标记并停止作为正式发布入口；`:124-126` 保留。
4. `build/build-image.sh`：增加 `BUILD_MODE=bootstrap|dev`，默认 `dev` 保持现状不破坏交付，`bootstrap` 走 `build/bootstrap/` 全链；`dev` 模式输出须带「非地基」水印标记。
5. 新增 `build/packages/linux/config.min`（见 §6）与 `build/bootstrap/kernel.sh` 配方，内核固定 6.18.67；`build/bootstrap/stage4-mrustc.sh` 按 mrustc README 的 `PARLEVEL=1` 约束落地。

---

## 6. 内核配置的最小起点（问题 6）

原则：**基础必需内建、可选能力模块化、闭源固件不进内核镜像**。以下针对 §2.1 已拍板的内核源码树（LTS 6.18.67，无备选）。

| 配置项 | 建议 | 理由 |
|---|---|---|
| `CONFIG_UNIX=y` | **内建 =y** | `aos-ipc` 的 Unix socket 是神经物理层（`aos-ipc/src/lib.rs:3-5`），不可模块化 |
| `CONFIG_NET=y`, `CONFIG_INET=y`, `CONFIG_PACKET=y` | =y | 最小网络栈 |
| `CONFIG_EXT4_FS=y`, `CONFIG_PROC_FS=y`, `CONFIG_SYSFS=y` | =y | 基础 rootfs 与可观测性 |
| `CONFIG_TMPFS=y`, `CONFIG_DEVTMPFS=y`, `CONFIG_DEVTMPFS_MOUNT=y` | =y | udev 设备管理与 `/dev` |
| `CONFIG_TTY=y`, `CONFIG_VT=y`, `CONFIG_UNIX98_PTYS=y` | =y | 基础终端；LFS 宿主也要求 `CONFIG_UNIX98_PTYS=y`（hostreqs 页） |
| `CONFIG_BLK_DEV_INITRD` | **默认关**（可选层开） | 正式底座内建必需存储/文件系统驱动 → root 直接挂载，减少 dracut 生成物（`build-staging.sh` 现依赖 dracut initramfs）；安装器/开发链保留 |
| `CONFIG_DRM=y`, `CONFIG_DRM_I915=m`, `CONFIG_DRM_SIMPLEDRM=m` | 模块化 | 显示是「界面接口」，可热插拔；`i915` 按 §2.1 重新移植补丁 |
| `CONFIG_FW_LOADER=y`, `CONFIG_EXTRA_FIRMWARE=""` | =y / 空 | **绝不把闭源 blob 编进内核镜像**；固件走运行时 `/lib/firmware` 按需加载 |
| `CONFIG_WIRELESS`, `CONFIG_SOUND`, `CONFIG_BT` | =m | 感官/外设能力，按需加载 |
| `CONFIG_NAMESPACES`, `CONFIG_CGROUPS*`, `CONFIG_BLK_DEV_DM` | =m 或可选 | 容器/LUKS 属应用能力，进可选层 |
| `CONFIG_SECURITY*` | 按发行安全基线 | 需独立审计，未核实具体项 |

**i915 闭源固件 blob 与「完全开源」的冲突隔离（已拍板：默认不进底座，地基优先）**：

- 冲突证据：`Containerfile:33-34` 断言 blob、`intel-gpu-firmware`（`os/packages/base.list:68-69`）、下游 `wl.ko` 来自 RPM Fusion nonfree（`Containerfile:88-100`）；`可塑层文档:186-187` 已将其列为 AOS 自身地基缺口。
- 已拍板处置：① 默认底座移除 blob 断言与闭源固件包，归类 C 级；② `CONFIG_EXTRA_FIRMWARE=""` + 运行时按许可证白名单加载；③ 闭源固件/`wl.ko` 统一放 `build/packages/firmware-optional/`，用户知情选择；④ SBOM 的 `C` 段逐项登记许可证与来源（默认空）；⑤ 代价：Huawei MateBook E 内屏在默认底座可能无法点亮，只在可选层加载闭源固件后点亮——用户已接受此取舍（地基优先）。上游 i915 是否已有开源回退路径可点亮该内屏——**未核实**，须真机验证。

---

## 7. 已拍板记录 + 仍需真机/实跑验证的未决项

### 7.1 用户已拍板（2026-12-09，本文档据此改写）

| # | 拍板结论 | 对应代价 / 落实章节 |
|---|---|---|
| 1 | **内核主线 = LTS 6.18.67**，从 kernel.org tarball 自编译，不再用 koji RPM、不设备选 | i915 DSI 补丁需在 6.18 重新移植并真机验证（成败未核实）；同步修自研 Smithay modeset 时序。见 §2.1/§2.4/§6 |
| 2 | **拒绝「B 级信任锚点 + 其余源码编译」折中，坚持零不透明预编译二进制** | 唯一保留 256B hex0 文本种子（M 级，Phase 0 哈希一致）；宿主预编译 gcc/rustc 与官方 Rust stage0 全部降为 C 级禁用，改走 stage0-posix/M2-Planet + mrustc 自举。见 §1/§5.3 |
| 3 | **闭源固件默认不进底座（地基优先）** | Huawei MateBook E 内屏在默认底座可能无法点亮，仅在可选层加载闭源固件后点亮；用户已接受。见 §6 |

### 7.2 仍需真机/实跑验证的未决项（非方向问题，是验证问题）

1. 6.18.67 上 i915 DSI 补丁移植能否成功、MateBook E 内屏能否点亮——需真机验证。
2. stage0-posix 自举链能否整条跑通到 GCC+Guile，以及内核/固件层（README 称由 live-bootstrap / builder-hex0 解决）——需实跑验证，当前未核实。
3. mrustc 能否在我们的环境复现「1.90.0 产出 binary-equal 1.91.1」，并覆盖 AOS 实际使用的 rustc 版本——需实跑验证。

**唯一仍需用户确认的问题**：256B hex0 **文本**种子是否满足用户对「零预编译二进制」的严格定义？它是可打印、可逐字节审计的文本（非不透明二进制），但毕竟不是数学意义的「零种子」。文档按「接受 M 级文本种子」推进；若用户要求连文本种子也不保留，则自举链起点无法启动，需回到 bootstrappable.org 讨论的种子边界再定。

---

## 8. 未核实项（诚实清单）

- **mrustc 1.90→1.91 binary-equal**：README 称「tested to fully bootstrap (with a binary-equal 1.91.1) version 1.90.0」（https://github.com/thepowersgang/mrustc ，访问 2026-12-09），需在我们的环境复现，并确认覆盖 AOS 实际 rustc 版本。
- **live-bootstrap / builder-hex0 集成**：stage0-posix README 称可解决「kernel 不能从 hex0 种子自举」的缺口（https://github.com/fosslinux/live-bootstrap 、https://github.com/ironmeld/builder-hex0 ，访问 2026-12-09），**未实跑**，阶段 4 内核/固件层完全自举作为后续目标。
- **gccrs 状态**：https://gcc.gnu.org/projects/rust/ 抓取返回 404（访问 2026-12-09），当前状态**未核实**，不作为地基路径断言。
- **256B hex0 种子是否满足用户对「零预编译二进制」的严格定义**：它是可审计文本种子而非数学意义的零种子，需用户确认（见 §7.2）。
- **mrustc 退路**：若 mrustc 在新 rustc 版本上失败，退路是骨架改用可从 GCC 自举的 C 实现（如 C 语言重写骨架核心 + FFI），不经 Rust 工具链——该路径未设计，仅记录方向。
- 6.18.67 上 i915 DSI 补丁能否成功移植并点亮 MateBook E 内屏：未核实，需真机验证。
- LFS **稳定版 12.4** 各包精确版本：未核实（本文引用的 2.45.1 / 15.2.0 / 6.18.7 / 2.43 来自中文**开发版**目录，标注待稳定版核对；LFS 路线已降为 dev 演示轨、非地基）。
- 各上游组件的许可证细节：按项目声明列出，**逐包复核未完成**，发布前须由 SBOM 校验步骤补齐。
- `aos-comp` headless 裁剪的可行性：需读 `compositor/crates/aos-comp/src/main.rs` 的后端启动路径确认能否绕过 DRM/winit 后端，本次未展开。
- 现有 `compositor/spec.md` IPC 章节与代码漂移（8 vs 47/67，`梳理文档:220`）：协议改动前须先同步 spec，否则新增 `Will*` 落点无权威契约。

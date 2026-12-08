# AOS 研发过程、设计与调试环境

> 生成日期：2026-12-03
> 仓库：`/path/to/Documents/aos`
> 当前版本：`VERSION` = 2.0
> 说明：本文是整体视角的研发档案；单点问题的证据与修复见 [`specs/installer-v2/failures.md`](specs/installer-v2/failures.md)。

> **安全提示**：本文按要求记录了调试机的账号与口令，属于**明文凭据**。不要提交到公开仓库、不要随发布包分发、不要贴到公开渠道。若仓库需要公开，请先把第 2 章替换为占位符。

---

## 1. 项目概览

AOS 是一个基于 Fedora bootc 的「Agent 原生」Linux 桌面系统，目标不是再做一个发行版，而是把 AI 副驾做成桌面的第一入口：用户一句话下任务，Agent 在可见、可控、有预算的前提下执行。

当前包含三条并行的工程线：

| 工程线 | 目标 | 代码位置 | 状态 |
|---|---|---|---|
| 系统镜像 | Fedora 44 bootc 地基、驱动/固件/桌面运行栈 | `os/`、`build/build-image.sh`、`build/build-root-image.sh` | 可用，随安装器修复在迭代 |
| 桌面与合成器 | 自研 Wayland 合成器 + Slint 组件 + Agent 面板 | `compositor/`、`skills/`、`themes/` | M0–M16 已完成，M16 真机热部署验证通过 |
| 安装器 v2 | Windows 免 U 盘安装 → 首启图形向导 → 首启即桌面 | `installer/`、`build/build-staging.sh`、`build/test-installer-v2.sh` | P0–P4 完成，P5 收尾中（真机黑屏修复待复测） |

安装器 v1 已整体归档到 `reference/installer-v1/`，v2 三个组件全部推倒重写。

---

## 2. 调试主机、账号与环境

### 2.1 主机清单

| 角色 | 地址 | 系统 | 用途 |
|---|---|---|---|
| 开发机（本机） | 本机 | macOS 26.7.3 / arm64 | 编辑代码、跑 Rust 单测、交叉 `cargo check`、SSH 远程操作 |
| 构建机 | `<builder-host>` | Fedora，容器化构建 | 编译 release 二进制、构建 bootc 镜像与暂存镜像、跑 QEMU 端到端验收、内网分发 |
| 真机（主验收） | `<windows-host>` | Windows 11 + AOS 双系统 | 华为笔记本 321JN1024GB（DRR-WXX），1 TB NVMe GPT，装机与黑屏复现 |
| 真机（副） | `<device-host>` | AOS | 华为 DRR-WXX，桌面热部署验证；当前曾出现重启后离线 |
| 历史 AOS 侧地址 | `<device-host>` | AOS | 旧版并存安装后的固定地址，仅旧文档有效 |

### 2.2 账号与口令

| 环境 | 用户名 | 口令 | 备注 |
|---|---|---|---|
| 开发机 macOS | `<local-user>` | （本机登录口令，未记录） | 仓库在 `/path/to/Documents/aos` |
| 构建机 SSH / sudo | `<builder-user>` | `<sudo-password>` | `<builder-user>@<builder-host>`，sudo 同口令 |
| 真机 Windows | `aos` | REDACTED | 管理员权限；SSH、PowerShell 远程均用此账号 |
| 真机 VNC | — | `REDACTED-VNC-PW` | VNC 服务在真机 `5900`，用于观察安装界面 |
| 真机 AOS 用户（v2 安装） | `aos` | REDACTED | 标准账号；由 cidata/cmdline 传入，首启向导创建。2026-12-05 前的旧装机为 `amy`/`<password>`，重装后统一为 aos/aos |
| 真机 LUKS 解锁 | — | 复用账户口令 | 默认复用账户口令（重装后为 `aos`） |
| 旧版 AOS（v1 安装） | `aos` | REDACTED | 仅历史记录，v2 安装不使用 |

远程操作示例：

```bash
# 构建机
sshpass -p <sudo-password> ssh <builder-user>@<builder-host>
printf '%s\n' '<sudo-password>' | ssh <builder-user>@<builder-host> "sudo -S -p '' <命令>"

# 真机 Windows（只读观察、读事件日志）
sshpass -p REDACTED ssh aos@<windows-host> 'powershell -NoProfile -Command "..."'

# 真机画面
vncdotool -s <windows-host>::5900 -p REDACTED-VNC-PW capture screen.png
```

### 2.3 构建机关键路径与服务

| 项目 | 值 |
|---|---|
| 仓库副本 | `/home/<builder-user>/aos` |
| 镜像构建 | `bash build/build-image.sh`（podman + bootc） |
| 暂存镜像 | `bash build/build-staging.sh` → `dist/staging/{aos-stage.img.zst, staging.json, grub.cfg}` |
| 安装器构建 | `bash build/build-installer.sh` |
| 镜像验收 | `bash build/verify-image.sh` |
| 端到端验收 | `sudo bash build/test-installer-v2.sh all`（QEMU + OVMF + qemu-nbd） |
| 本地镜像仓库 | `127.0.0.1:5000` / `<builder-host>:5000`（zot，insecure） |
| 内网下载 | `http://<builder-host>/downloads/aos/`（`aos-install.exe`、`staging/`、ISO） |
| 备用 HTTP | `http://<builder-host>:8000/`（`python3 -m http.server`） |

### 2.4 软件环境

| 组件 | 版本/说明 |
|---|---|
| Rust | 开发机 rustc / cargo `1.96.0`；构建机随 Fedora 44 |
| 交叉目标 | `x86_64-pc-windows-gnu`（winboot 在 164 容器内交叉编译） |
| 系统地基 | `quay.io/fedora/fedora-bootc:44` |
| 内核 | Fedora 签名内核（7.3.x），Secure Boot 可用 |
| 虚拟化验收 | QEMU、OVMF（4M）、`qemu-nbd` |
| 构建工具 | podman、dnf5、dracut、ostree/bootc、zstd、rsync |
| 桌面栈 | 自研 Wayland 合成器（Rust）、Slint、seatd、greetd、Sway（历史路径） |
| 诊断工具 | `debugfs`/`dumpe2fs`（macOS 侧用 Homebrew e2fsprogs）、`vncdotool`、`journalctl` |

### 2.5 真机磁盘与固件事实

- Disk 0：`321JN1024GB`，1 TB，GPT，NVMe。
- ESP 为 `p1`（约 200 MB）；Windows 系统卷与恢复分区保持原样。
- 华为固件限制：会过滤非 Windows 启动项、NVRAM 可能写保护，因此引导链硬性依赖 `\EFI\BOOT\BOOTX64.EFI` fallback。
- 历史残留：`p6/p7` 曾为旧 AOS 的 `AOSBOOT`（2 GiB）/`AOSROOT`（103 GiB），经 GPT 名称与类型 GUID 核实**不是**华为恢复分区，可清理；本轮已按新规划重建为 AOSSTAGE。

---

## 3. 架构设计

### 3.1 安装器 v2：为什么推翻 v1

v1 的链路是「Windows 引导 → 独立 live 安装器 → 已装系统」。真机失败的根因集中在三点：

1. **live 环境与目标系统不匹配**（最大来源）：nomodeset 两难、黑屏、I2C-HID 输入失效、LUKS 提示被内核日志刷掉、NTFS 权限、CRLF 脚本等问题全部发生在 live 阶段。live 本质是"驱动不完整的第二系统"，每换机型重踩一遍。
2. **固件差异**：华为 NVRAM 保护、过滤非 Windows 启动项、拒绝非 Microsoft EFI。
3. **代码结构混乱**：`engine.rs` 2478 行巨石，补丁式修改难以维护验证。

v2 的核心决策：**消灭独立 live 环境**。

```
Windows 端 aos-install.exe
        │ ① 下载 + SHA256 校验（内网 164 优先，公网兜底，断点续传）
        │ ② 磁盘规划：末尾建 AOSSTAGE，预留根分区空间，不压缩 Windows 卷
        │ ③ ruzstd 流式解压 aos-stage.img.zst 直写分区（ext4，label=AOSSTAGE）
        │ ④ ESP 写 fallback 引导链 \EFI\BOOT\BOOTX64.EFI（shim + grubx64 + 暂存 grub.cfg）
        │ ⑤ NVRAM 项 + BootNext（尽力而为）
        ▼
重启 → 暂存镜像自带 Fedora 签名内核与完整驱动/固件栈
        │ 直接 mount root=LABEL=AOSSTAGE rw（无 squashfs/overlay/NTFS）
        │ 运行 setup 图形向导（Slint 直接 DRM/KMS，失败回退 TUI）
        │ 六步问答：语言/时区 → 磁盘 → 加密 → 账户 → 网络/SSH → 摘要
        │ 11 步执行：建区 → LUKS → 载荷 → fstab → BLS → 首启 → ESP 落位
        │            → 引导断言 → 接管 → efibootmgr → 删暂存并扩容
        ▼
重启 → LUKS 解锁 → greetd → 直接进 AOS 桌面（无二次向导）
```

**关键设计取舍**

| 决策点 | 结论与理由 |
|---|---|
| 暂存介质 | 构建期生成 ext4 文件系统镜像 `aos-stage.img`，而不是 squashfs/overlay；GRUB 的 ext2 模块原生可读，用户态直接挂载，砍掉三层复杂度 |
| 暂存大小 | 动态计算：内容实测大小 × 1.1 + 1 GiB 余量，结果写入 `staging.json`，两端都不硬编码 |
| 引导接管顺序 | winboot 先占 fallback 路径指向暂存；setup 全部断言通过后才替换为正式系统引导；失败重启天然回到暂存，可重入 |
| 可重入 | `/run/aos-setup/state.json` 记录计划指纹与已完成步骤；昂贵操作幂等跳过，运行态（mapper/挂载）自动重建；指纹变化则安全重来 |
| 暂存分区删除时机 | 只在 finalize（引导断言全部通过后）删除，任何失败状态下暂存仍在，用户始终能回 Windows |
| 加密 | LUKS2 默认开启；双启动（Alongside）模式保留非加密选项 |
| Secure Boot | 使用 Fedora 官方签名 shim/GRUB 与签名内核，保持开启也能装 |
| Windows 安全 | 绝不修改 BCD；绝不改写或污染 `\EFI\Microsoft`；`bootmgfw.efi` 必须保持原样 |

### 3.2 安装器代码结构

```
installer/
├── core/      # 安装逻辑唯一权威：模型、分区、LUKS、BLS、fstab、GRUB、
│              # 首启配置、引导断言、无人值守参数、命令描述。纯逻辑，可单测
├── setup/     # 首启向导：Slint GUI + TUI 回退 + 执行引擎（11 步状态机）
└── winboot/   # Windows 端：Win32 原生向导、磁盘/引导操作、下载校验
```

设计约束：

- 安装决策只在 `core`，`setup` 与 `winboot` 共享同一套「安装描述」数据模型，禁止两侧各写一份。
- `core` 只构造 `Cmd`，不执行；执行由 `setup`/`winboot` 注入的 `Executor` 完成，便于单测。
- 分区布局、BLS 生成、引导断言等关键逻辑抽纯函数 + 单测。
- `Cargo.lock` 纳入版本管理；构建统一在 164 执行。

### 3.3 ESP 保护（本轮重点加固）

Windows 启动故障的实证：`\EFI\Microsoft\Boot\bootmgfw.efi` 曾被替换为 shim（大小 1036008，与原引导器 3087240 不符），因此「Windows Boot Manager」这个名字实际执行的是 GRUB，调整启动顺序完全无效。

现在的三层防护：

1. **解包隔离**：`esp.tar.zst` 只解到 `/run/aos-setup/esp-payload`，绝不直接展开到已挂载的 Windows ESP。
2. **白名单复制**：只按 `core::grub::esp_efi_files()` 的清单复制，并对源路径做 `canonicalize` 越界校验；目标路径禁用 `..`，禁止进入 `efi/microsoft`。
3. **回归断言**：QEMU 正常安装与故障重入后，都比对整个 `EFI/Microsoft` 文件集合与 SHA256，并显式断言目录内不存在 `grub*`/`shim*`/`mmx64.efi`；载荷中还会故意放入伪造的 Windows 引导器。

### 3.4 系统镜像与桌面

- 基础：Fedora 44 bootc（ostree 部署），包清单在 `os/packages/*.list`，容器构建在 `os/Containerfile`。
- 驱动与固件：Broadcom wl、iwlwifi（AX211）、Intel BT、ALSA SOF、**Intel GPU（`intel-gpu-firmware`）**、NetworkManager-wifi、wpa_supplicant、iw。
- 桌面：自研 Wayland 合成器 `aos-comp`，配套 `aos-shell-*`（顶栏/启动器/控制中心）、`aos-agentd`/`aos-agent-panel`（Agent）、`aos-notifyd`、`aos-lock`、`aos-idle`、`aos-capture` 等，UI 用 Slint；会话由 seatd + greetd 拉起。
- 首启：消费 `/etc/aos/owner.conf`，清理镜像内 `firstboot.done`，禁止回退演示账号；生成 sshd 主机密钥；按选择持久放行 SSH。

### 3.5 构建与验收流水线

| 脚本 | 作用 |
|---|---|
| `build/build-image.sh` | podman 构建 bootc 系统镜像，推到本地 registry |
| `build/build-root-image.sh` | 导出 ostree 部署为 `root.img.zst`、`boot.tar.zst`、`esp.tar.zst` + `SHA256SUMS` + `payload.json` |
| `build/build-staging.sh` | 组装 ext4 暂存镜像：最小根 + 同款签名内核 + dracut + 固件 + 三件套载荷，输出 `staging.json` |
| `build/build-installer.sh` | 交叉编译 Windows 端 `aos-install.exe` |
| `build/verify-image.sh` | 镜像与暂存包离线断言（组件、固件、单元 enable、哈希同源） |
| `build/test-installer-v2.sh` | QEMU 端到端：prepare → install → boot → verify → fault，含 Windows ESP 不变断言 |
| `build/sync-to-builder.sh` | `rsync` 本地仓库到 `<builder-user>@<builder-host>:~/aos` |

验收断言覆盖：fallback 可引导、BLS 含 `rd.luks.uuid` 且无 `nomodeset`、引导断言生效、LUKS 解锁进 greetd、首启无演示账号回退、暂存已删且根已扩容、Windows 分区与 EFI 字节级不变、故障中断后可重入。

---

## 4. 研发过程时间线

| 阶段 | 内容 | 结果 |
|---|---|---|
| 地基 | 初始化 AOS 镜像骨架：Fedora 44 bootc、Sway 会话、自建快照仓库与构建脚本 | 镜像可构建、可启动 |
| 合成器 C0–C4 | 自研交互层骨架 → 裸机 DRM 后端与 systemd 会话 → 启动器/通知 → 锁屏/Agent 面板/截图/剪贴板 → 打磨 | 合成器主链路打通 |
| 桌面 M0–M2 | eDEX-UI 风格布局、空闲/锁屏/挂起、截图录屏、剪贴板面板、通知增强、系统控制中心 | 日常可用性对齐 |
| 安装器 v1 | Windows 引导 + live 安装器 + 首启 | 真机反复失败，决定归档重写 |
| 安装器 v2 设计 | 需求规格 `specs/installer-v2/spec.md`，确定"消灭 live 环境"方案 | 2026-11-30 评审收敛 |
| 安装器 v2 实现 | core / setup / winboot 三 crate，P0–P4 | 单测全绿，构建通过 |
| QEMU 验收 | `test-installer-v2.sh` happy path + 故障注入 | 164 上全绿，多轮真实缺陷修复 |
| 真机 winboot | 华为笔记本跑通 Windows 端写盘与引导接管 | 成功进入 setup 阶段 |
| 真机 setup 排障 | 向导死锁、磁盘页崩溃、勾选框隐藏、重启按钮隐藏 | 逐项修复并在真机确认 |
| 内屏黑屏定位 | 从 AOSSTAGE 持久化 journal 取证 | 确认缺 `intel-gpu-firmware`，修复待复测 |
| 桌面 M16 | 副驾设置项：模型入口 / 权限策略 / 观察 / 预算 | 真机 220 热部署验证通过 |

### 4.1 关键转折：从"试参数"改为"磁盘取证"

黑屏问题早期曾尝试 `nomodeset`、禁用 `xe/i915`、`plymouth`、`multi-user`、SELinux 等启动参数，均无定论，用户明确要求停止盲试。

转折点是**只读导出真机 AOSSTAGE 分区**，用 `debugfs` 取出 `/var/log/journal/<machine-id>/system.journal`，再用新版 `journalctl` 解析。日志直接给出：

```
i915 ... Direct firmware load for i915/adlp_dmc.bin failed
i915 ... Direct firmware load for i915/adlp_guc_70.bin failed
i915 ... GPU wedged
i915 ... [drm] *ERROR* DSI-1 flip_done timed out
```

根因：Fedora 44 把 Intel GPU 固件从 `linux-firmware` 拆到独立包 `intel-gpu-firmware`，旧暂存根没装，Alder Lake 的 DMC/GuC 固件缺失，GPU 被判定 wedged，内屏 DSI 持续提交超时。

---

## 5. 当前进度

### 5.1 安装器 v2 任务状态

| 阶段 | 状态 | 说明 |
|---|---|---|
| P0 设计契约 | 完成 | 暂存 ext4 镜像、引导接管顺序、载荷清单、动态大小 |
| P1 core | 完成 | 43 项单测 |
| P2 setup | 完成 | GUI/TUI、11 步执行、可重入、28 项测试 |
| P3 winboot | 完成 | 下载/分区/写盘/引导链/Win32 向导，23 项测试 |
| P4 构建分发 | 完成 | 164 全量构建通过，`aos-install.exe` 发布 |
| P5 自动化验收 | 基本完成 | 正常安装 14 项、故障重入 22 项全 PASS |
| P5 真机 | 进行中 | winboot 跑通；setup 黑屏修复待镜像重建与复测 |
| P6 收尾 | 完成 | 文档、镜像验收脚本、遗留清理 |

### 5.2 待办

- [ ] 重建含 `intel-gpu-firmware` 的系统镜像与暂存镜像，跑 `verify-image.sh` 固件断言。
- [ ] 真机复测：setup 图形界面正常显示，完成安装并进入桌面。
- [ ] 真机复测后确认内屏、外接屏、输入、网络、SSH 全部正常。
- [ ] Intel Xe 核显机型、MacBook Air 2015（Boot Camp）两条真机验收。
- [ ] winboot 的 NVRAM 写入失败结果落盘到日志，避免静默失败。
- [ ] 遗留：系统镜像缺 `go`/`rustc`/`cargo`（属 `aos-dev` 工具链，与安装链路无关）。

### 5.3 已知阻塞

- 真机 `<device-host>` 曾重启后从网络消失（无 ping、无 ARP、无 IPv6 邻居），双输出复核受阻。
- 内网分发带宽有限，公网源曾出现 0.4 MB/s；安装包约 4.7 GB，必须依赖断点续传与本地缓存。

---

## 6. 失败原因索引

完整 18 项见 [`specs/installer-v2/failures.md`](specs/installer-v2/failures.md)，按类别速查：

| 类别 | 典型问题 | 状态 |
|---|---|---|
| Windows 引导 | `bootmgfw.efi` 被替换为 shim，启动顺序无效 | 已修复并加固 |
| winboot UI | 持锁重入导致死锁、磁盘页 USER32 崩溃、隐藏控件 | 已修复 |
| 黑屏 | 缺 `intel-gpu-firmware` → i915 wedged → DSI 超时 | 待真机复测 |
| 构建 | DNF zchunk 元数据损坏 | 已绕过 |
| QEMU 验收 | 缺 libinput、sfdisk JSON、相对链接、getty 抢终端、chroot 挂载、firewall D-Bus、ESP 整包解压、自拷截断、BLS `load_video`、growpart 与 LUKS | 已修复 |

取证经验（已写入项目记忆）：

- 真机日志优先读 AOSSTAGE 的 `/var/log/journal/<machine-id>/system.journal`，比 `/run` 下的日志更能跨重启保留。
- Windows 崩溃看 `%LOCALAPPDATA%\CrashDumps` 与 Application 事件日志，不要只看界面表现。
- EFI 问题核对文件大小、SHA256、`.aosbak` 备份与 NVRAM 项，不能只看启动项名称。
- 隔离优于删除：先把可疑引导文件移出，再验证 Windows 能启动。

---

## 7. 常用操作速查

### 7.1 本地（macOS）

```bash
cd /path/to/Documents/aos

# 单测
cargo test --manifest-path installer/Cargo.toml -p aos-winboot -p aos-installer-core -p aos-setup

# 格式检查
cargo fmt --manifest-path installer/Cargo.toml --all -- --check

# 脚本语法
bash -n build/build-staging.sh build/build-root-image.sh build/test-installer-v2.sh

# 同步到构建机
./build/sync-to-builder.sh
```

### 7.2 构建机

```bash
ssh <builder-user>@<builder-host>
cd ~/aos

# 重建系统镜像
sudo env SKIP_SHELL_BUILD=1 SKIP_OPENCODE_FETCH=1 PULL=0 \
  IMAGE=127.0.0.1:5000/aos/os TAG=2.0-firmware bash build/build-image.sh

# 重建暂存镜像
bash build/build-staging.sh

# 端到端验收
sudo bash build/test-installer-v2.sh all
```

### 7.3 真机取证

```bash
# Windows 侧只读导出 AOSSTAGE 分区（PowerShell 读 \\.\PhysicalDrive0 指定偏移）
# 本地用 debugfs 只读查看
debugfs -R 'ls -l /var/log/journal' /tmp/aosstage.img
debugfs -R 'dump /var/log/journal/<machine-id>/system.journal /tmp/system.journal' /tmp/aosstage.img

# 在构建机用新版 journalctl 解析
podman run --rm -v /tmp/system.journal:/tmp/system.journal:ro,z \
  quay.io/fedora/fedora:44 journalctl --file=/tmp/system.journal -k
```

---

## 8. 文档索引

| 文档 | 内容 |
|---|---|
| [`specs/installer-v2/spec.md`](specs/installer-v2/spec.md) | 安装器 v2 需求规格（权威） |
| [`specs/installer-v2/tasks.md`](specs/installer-v2/tasks.md) | 安装器 v2 任务清单与验收记录 |
| [`specs/installer-v2/failures.md`](specs/installer-v2/failures.md) | 失败原因档案（18 项，含证据与修复） |
| [`docs/install.md`](docs/install.md) | 用户安装指南（v2 流程 + ISO 路径） |
| [`docs/known-issues.md`](docs/known-issues.md) | 历史问题与排障入口 |
| [`ROADMAP.md`](ROADMAP.md) | 桌面与 Agent 里程碑看板（M0–M16） |
| [`specs/external-display-reinstall/spec.md`](specs/external-display-reinstall/spec.md) | 外接屏问题与重装记录 |

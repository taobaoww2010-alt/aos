# AOS 安装引导程序 v2 需求规格

> 状态：需求已评审收敛，待拆解任务（tasks.md）
> 日期：2026-11-30
> 决策记录：v1 代码已归档至 `reference/installer-v1/`，三个组件全部推倒重写

## 1. 背景与目标

v1 安装链路（Windows 引导 → 独立 live 安装器 → 已装系统）在真机上反复出错，根因分析：

1. **live 环境与目标系统不匹配**（最大来源）：nomodeset 两难、黑屏、I2C-HID 输入失效、LUKS 提示被日志刷掉、NTFS 权限、CRLF 脚本等问题全部发生在 live 阶段。live 本质是"驱动不完整的第二系统"，每换机型重踩一遍。
2. **固件差异**（华为 NVRAM 保护、过滤非 Windows 启动项、拒绝非 MS EFI）：与交付方式无关，作为设计输入保留。
3. **代码结构混乱**：engine.rs 2478 行巨石，补丁式修改难以维护验证。

**v2 目标**：用户只需「安装 → 重启」，全程零额外手动配置；安装链路消灭独立 live 环境；代码结构清晰可单测；体验升级为向导式图形界面 + 过程可视化 + 首启即桌面。

## 2. 已确认的核心决策

| 决策点 | 结论 |
|---|---|
| 交付架构 | 方案 3：Windows 直写「setup 暂存镜像」+ 首启 setup 向导收尾，消灭独立 live 环境 |
| v1 范围 | 仅 Windows 免 U 盘路径；USB ISO 兜底后续版本再做 |
| 重写范围 | 全部三个组件（core / setup / winboot） |
| Windows 端 UI | 原生 Win32 向导，仅依赖系统 DLL |
| Secure Boot | setup 阶段引导内核使用 Fedora 官方签名内核 |
| 暂存分区大小 | 动态计算：载荷实际大小 + setup 环境 + 固定余量，不写死 |
| 需求基线 | A-E 基线全部保留为硬约束（见 §3） |
| 验收机型 | 华为笔记本、Intel Xe 核显机型、MacBook Air 2015（Boot Camp Windows 路径） |

## 3. 硬约束基线（继承 v1，标注调整项）

### A. 产品形态与流程
- 安装极简：用户只需「安装 → 重启」，无任何额外手动配置
- ~~Windows 端下载 ISO → 写 live 载荷到临时分区 → 复用 live 安装器~~ → **调整为**：Windows 端下载完整安装包 → 直写 setup 暂存镜像 → 首启 setup 向导完成实际安装
- 载荷为预构建根文件系统镜像直接落盘（非 Anaconda/逐包），daoyi.xin 托管 + SHA256 + 断点续传

### B. 磁盘与加密
- LUKS 全盘加密默认开启、要求设置解锁口令；双启动（Alongside）模式保留非加密选项
- 双启动：复用现有 ESP，仅在空闲区建 AOSROOT，不动原系统分区
- 优先未分配空间，不足时自动压缩 C 盘或同物理盘其他可用卷，明确展示各卷可压缩量与缺口
- BitLocker 自动暂停，安装完成首次回 Windows 自动恢复
- 分区操作前校验分区类型与标签（防误删 Recovery）；分区写入后强制重读分区表

### C. 引导链
- Secure Boot 采用 Fedora 签名 shim/GRUB；shim/GRUB 写入 `\EFI\BOOT\BOOTX64.EFI`
- grub.cfg 双写 `\EFI\BOOT` 与 `\EFI\fedora`（覆盖固件 fallback 路径）
- **绝对禁止修改 Windows BCD**（华为 0xc000007b 教训）
- **绝对禁止改写或污染 `\EFI\Microsoft`**，尤其 `\EFI\Microsoft\Boot\bootmgfw.efi` 必须保持 Windows 原引导器；setup 的 ESP 载荷只能解到 `/run` 临时目录，再按 core 白名单复制到 ESP，禁止整包直接展开到已挂载的 Windows ESP
- 创建 NVRAM 启动项的同时必须设置 BootNext 一次性启动项
- **新增硬性要求**：引导链必须能纯靠 `\EFI\BOOT\BOOTX64.EFI` fallback 路径工作，不依赖 NVRAM 启动项存活（覆盖华为固件 NVRAM 写保护与 MacBook 固件差异）
- BLS 必须显式带 `rd.luks.uuid`；内核路径为 `/ostree/...`（不带多余 /boot 前缀）；已安装系统引导配置必须过滤 `nomodeset`
- 内核参数统一由 BLS 生成，不产生 bootuuid.cfg 等额外配置文件
- 安装末尾执行引导断言（loader/配置/内核/initrd 完整性），断言失败即终止安装
- efibootmgr 创建永久 UEFI 启动项（尽力而为，不作为可引导的唯一依据）

### D. 装机配置
- crypt 模块预编进 initramfs；chroot 目标为 ostree deployment 而非根分区顶层
- fstab 写入 deployment 的 /etc，正确挂载独立 `/boot` 与 `/boot/efi`
- 首启消费 `/etc/aos/owner.conf`，清理镜像中 `firstboot.done`，禁止回退演示账号
- 安装流程内完成网络配置（有线/Wi-Fi/跳过）与 SSH 权限开关；生成 sshd 主机密钥（`ssh-keygen -A`）；防火墙显式持久放行 SSH（若开启）
- 镜像内置驱动固件：Broadcom wl（BCM4360）、iwlwifi（AX211）、Intel BT、ALSA SOF、Intel GPU（`intel-gpu-firmware`，含 i915 DMC/GuC）、NetworkManager-wifi、wpa_supplicant、iw
- LUKS 口令提示必须清晰可见：首启文本模式、不被内核日志刷掉（GRUB 引导参数控制，注意与 C 条 nomodeset 过滤规则的边界：仅影响 cryptdump 阶段显示，不写入已安装系统配置）
- cryptsetup 口令传递注意去除换行符（--key-file 教训）

### E. UI
- setup 向导：Slint 直接在 DRM/KMS 渲染，无需桌面环境/logind/D-Bus；启动失败自动回退 TUI
- Slint 软件渲染正确应用 DPI 缩放（像素宽度主判据：≥2200 取 2x，≥3200 取 3x）

## 4. 三阶段流程需求

### 4.1 阶段一：winboot（Windows 端工具）

**界面**：原生 Win32 分步向导（仅系统 DLL）：
1. 下载：内网高速源优先（164），公网 daoyi.xin 兜底；断点续传 + SHA256 校验；校验失败可复用本地缓存（尺寸/哈希参数不得硬编码旧值）
2. 磁盘选择：自动列出物理盘，**标记运行中的系统盘为不可选目标之外仍警示**（沿用 v1 防误写规则：系统盘可作分区宿主但写入范围受限）
3. 空间规划可视化：展示未分配空间、各卷可压缩容量、所需空间与缺口；暂存分区大小动态计算并展示
4. BitLocker 状态与自动暂停确认
5. 摘要确认 → 执行写盘与引导链 → 重启

**动作职责边界**（工具只做确定性的事）：
- 下载/校验安装包
- 磁盘分区规划与创建（暂存分区置于磁盘末尾）
- 写入 setup 暂存镜像（含 Fedora 签名内核、initramfs、setup 程序、载荷镜像、固件）
- ESP 引导链安装（§3-C 规则）
- NVRAM 启动项 + BootNext
- **不做**：LUKS、根文件系统落盘、账户配置（全部交给 setup）

**清理**：安装前检测并清理旧 AOS 残留分区/暂存分区（先校验类型再删，防误删 Recovery；残留旧 AOSBOOT 分区会导致 GRUB 加载旧配置进入 ostree-prepare-root 失败紧急模式）。

### 4.2 阶段二：setup（首启安装向导，即"新安装器"主体）

**运行环境**：暂存镜像自带内核 = Fedora 官方签名内核 + 目标系统同款驱动/固件栈 + initramfs 预编 crypt。Slint/DRM-KMS 渲染，失败回退 TUI。

**向导步骤**：
1. 语言 / 时区
2. 磁盘确认：可视化分区图，默认使用 winboot 预留空间；可调整
3. 加密：LUKS 口令设置（双启动模式提供非加密选项）
4. 账户：用户名/口令 → 写入 owner.conf
5. 网络（有线/Wi-Fi/跳过）+ SSH 开关
6. 摘要确认 → 执行

**执行序列**（每步实时进度 + 日志可查，出错自诊断并可导出）：
1. 创建 AOSROOT（+ LUKS 容器，若加密）
2. 载荷镜像展开/落盘到目标根（chroot 目标为 ostree deployment）
3. fstab 写入 deployment /etc（独立 /boot、/boot/efi）
4. 生成真实系统 BLS 条目（rd.luks.uuid、/ostree 路径、无 nomodeset）
5. 首启配置：owner.conf 落位、清理 firstboot.done、sshd 主机密钥、防火墙按选择放行
6. 引导断言：loader/配置/内核/initrd 完整性校验，失败即终止并报告
7. efibootmgr 永久启动项（尽力而为）+ 确保 fallback 路径可引导
8. 删除暂存分区、AOSROOT 扩容合并空间
9. 重启

**可重入性（硬性要求）**：
- 暂存分区仅在全部成功后删除；任一步失败，重启自动再进 setup 并从失败点续跑或安全重来
- Windows 启动项在整个生命周期保留，任何失败状态下用户都能回到 Windows

### 4.3 阶段三：首启即桌面

- LUKS 解锁 → greetd 登录 → 直接进入 AOS 桌面，无任何后续向导
- 账户/网络/SSH 均已在阶段二配置完成，开箱即用

## 5. 代码结构需求

```
installer/
├── core/      # 共享 crate：安装描述数据模型、磁盘/分区模型、LUKS、
│              # BLS/fstab 生成、引导断言、首启配置——纯逻辑，可单测
├── setup/     # 首启向导：Slint GUI + TUI 回退，调用 core
└── winboot/   # Windows 端工具：Win32 UI、磁盘/引导操作、下载校验，调用 core
```

- 安装逻辑唯一权威在 core；setup 与 winboot 共享同一「安装描述」数据模型，禁止两侧各写一份
- 分区布局、BLS 生成、引导断言等关键逻辑抽纯函数 + 单元测试（对齐合成器测试惯例）
- Cargo.lock 纳入版本管理；构建统一在 <builder-host> 执行
- `build/build-installer.sh`、`build/build-root-image.sh`、`build/verify-image.sh` 等需随新结构调整

## 6. 验收标准

### 自动化（每次提交，164 执行）
- QEMU + OVMF 场景矩阵：全新盘 / 双启动（已有 Windows 分区表）/ 未分配空间不足需压缩模拟 / Secure Boot 关闭
- 断言项：fallback 路径可引导、BLS 含 rd.luks.uuid 且无 nomodeset、引导断言生效、LUKS 解锁进桌面、首启无演示账号回退、暂存分区已删除且空间已合并
- 故障注入：载荷展开中断、引导断言失败 → 重启可重入 setup，Windows 仍可引导

### 真机
1. **华为笔记本**（最高优先级，固件最恶劣环境）：不依赖 F12、不依赖 NVRAM 存活，fallback 自动引导；LUKS 口令提示清晰；I2C-HID 输入正常；无黑屏
2. **Intel Xe 核显机型**：无 nomodeset 下图形/输入/网络正常；SSH 远程可达
3. **MacBook Air 2015**（Boot Camp Windows + winboot 路径）：fallback 引导可用；安装后 broadcom wl Wi-Fi 可用

## 7. 风险与开放问题

| # | 风险/开放项 | 当前态度 |
|---|---|---|
| 1 | 已装系统滚动更新后的内核非 Fedora 签名，Secure Boot 开启时无法引导 | v1 接受 Secure Boot 关闭的验收环境；签名策略（MOK/自签 CA）另行立项 |
| 2 | MacBook Boot Camp 固件对 efibootmgr/启动项支持差 | 依赖 fallback 路径硬性要求，真机验收确认；必要时文档指引 Option 键选择 |
| 3 | 暂存分区动态计算公式的余量取值 | 任务拆解时定：载荷大小 + setup 环境实测大小 + 固定余量（建议 ≥1GB） |
| 4 | 公网分发带宽受限（0.4MB/s 教训） | 内网 164 源优先；公网源需 CDN/镜像加速，属分发侧工作 |
| 5 | winboot 在 Windows 上直写分区表的高权限/高危险操作 | 系统盘保护、二次确认、操作前全量展示分区变更 diff |

## 8. 非目标（v1 明确不做）

- USB ISO / Mac、Linux 宿主原生安装入口
- 多桌面、触摸屏适配（沿用全局约束）
- Secure Boot 开启状态下已装系统的滚动更新签名链
- 安装遥测/统计上报

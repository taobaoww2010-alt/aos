# AOS 安装指南

AOS 安装 v2 的主路径：**在 Windows 里运行安装向导 → 重启 → 回答几个问题 → 完成**。
不需要 U 盘、不需要虚拟机、不用分区工具，Windows 分区与引导文件全程不被改写。

两条安装路径：

| 路径 | 适用 | 说明 |
|---|---|---|
| **Windows 免 U 盘安装（推荐）** | Windows 10/11 电脑 | 本文 §2，v2 流程：`aos-install.exe` 直写暂存分区，重启后进入安装向导 |
| U 盘 ISO 安装 | 无 Windows 或想从 U 盘引导 | 本文 §4-§5，使用 `aos-1.1.iso`（v1 安装器，保留至归档失效） |

---

## 1. 准备

| 项目 | 要求 |
|---|---|
| 电脑 | UEFI 启动（2012 年后的机器基本都支持） |
| Windows 路径 | Windows 10/11 + 管理员权限；GPT 磁盘；同一块系统盘能腾出约 **21 GiB** 空间（向导按安装包清单动态计算并显示精确值） |
| U 盘路径 | U 盘 **≥ 8 GB**（内容会被完全清空）；目标磁盘 ≥ 16 GB |
| Secure Boot | 可以保持开启：安装链路使用 Microsoft 签名的 Fedora shim 与 Fedora 签名内核 |
| BitLocker | 无需手动处理，向导自动暂停（安装完成首次回 Windows 自动恢复） |
| 网络 | Windows 端首次运行需联网下载安装包（支持断点续传）；安装向导本身离线可完成 |

安装包（Windows 路径由工具自动下载，无需手动获取）：

```
清单：https://www.daoyi.xin/downloads/aos/staging/staging.json
载荷：aos-stage.img.zst（大小与 SHA256 一律以清单为准，不硬编码）
```

U 盘路径的 ISO（下载地址：<https://www.daoyi.xin/downloads/aos/>）：

```
aos-1.1.iso                       约 3.8 GB
SHA256: fdea4ce3564f671bb2466b84b62afc1cc6ada0316da8c0add885344e15c9f62b
```

## 2. Windows 免 U 盘安装（v2，推荐）

1. 下载 <https://www.daoyi.xin/downloads/aos/aos-install.exe>
2. 右键选择 **「以管理员身份运行」**（会请求 UAC 权限）
3. 按向导分步操作：
   - **下载**：拉取暂存安装包（内网源优先、公网 daoyi.xin 兜底），断点续传 + SHA256 校验，校验失败自动换源重试
   - **磁盘与空间**：选择目标磁盘；向导展示未分配空间、各卷可压缩量与缺口，优先使用空闲区，不足时自动压缩卷
   - **BitLocker**：展示状态并自动暂停（下次进入 Windows 自动恢复）
   - **摘要确认**：列出将要执行的分区变更 diff，确认后开始写盘
4. 写盘完成后点 **「立即重启」**。工具做的事：
   - 在磁盘**末尾**创建 `AOSSTAGE` 暂存分区，流式写入 setup 暂存镜像（内含安装向导、Fedora 签名内核与完整系统载荷）
   - 在 ESP 写入签名引导链（`\EFI\BOOT\BOOTX64.EFI` 等 fallback 路径），**不碰 Windows 的 BCD 与启动项**
   - 预留 AOS 根分区所需的空闲空间
5. 重启后自动进入 **AOS 安装向导**（见 §3）。如果重启仍回到 Windows，说明固件忽略了新启动项：开机按 **F12**（部分机型 F11/F8/Esc），选择 **HDD / UEFI 默认启动项**（不要选 Windows Boot Manager）即可进入。

要求与说明：

| 项目 | 说明 |
|---|---|
| 磁盘空间 | 暂存分区 + 1 GiB `/boot` + 根分区（≥ 根镜像解压大小 ×1.1），向导按当前安装包动态显示精确数字；暂存分区在安装成功时**自动删除并并入根分区** |
| ESP 剩余空间 | 至少 32 MB（写入默认引导路径） |
| 失败重入 | 任何一步失败，**直接重启**即可再次进入安装向导，从失败点续跑；Windows 启动项始终保留，随时能回 Windows |
| 取消安装 | 退出向导后重启，从固件启动菜单选 Windows Boot Manager；下次重装会自动清理残留暂存分区 |
| 清理日志 | 安装过程日志见 §3「执行阶段」 |

> 校验规则、分区类型判定都来自安装包清单与分区表本身，工具不写死任何大小或哈希。

## 3. AOS 安装向导（首启 setup）

重启进入的是运行在暂存环境里的**图形安装向导**（无可用显卡/显示设备时自动回退到同样流程的文本界面）。

向导六步：

| 步骤 | 内容 |
|---|---|
| 语言 / 键盘 / 时区 | 中文（简体）/ English；常用键盘布局；Asia/Shanghai 等时区 |
| 磁盘 | 分区简图，默认使用安装工具预留的空间，可调整 |
| 加密 | 默认 **LUKS2 全盘加密**，解锁口令默认复用账户口令；双启动可切换为不加密 |
| 账户 | 用户名（小写字母开头）+ 口令 |
| 网络 / SSH | 有线（自动 DHCP）/ Wi-Fi（填名称与口令，装好自动连）/ 跳过；SSH 默认开启 |
| 摘要确认 | 列出全部选择，整盘模式需输入 `erase` 确认 |

确认后开始执行，界面上 11 个步骤实时显示进度与日志：

```
创建 AOSBOOT/AOSROOT 分区 → LUKS 加密与 btrfs 根 → 载荷校验与展开
→ 写入 fstab → 生成 BLS 引导条目 → 首启配置 → ESP 引导链落位
→ 引导断言 → ESP 引导接管 → UEFI 启动项 → 删除暂存并扩容合并
```

- 根文件系统是预构建镜像直接落盘（zstd 解压直写），全程离线，通常 **3–6 分钟**
- **引导断言**失败会立即终止且不接管引导——重启自动回到 Windows 或本向导，不会出现「装完进不去」的黑屏状态
- 过程日志在 `/run/aos-setup/install.log`，向导内可查看与导出（重启后暂存环境消失，需要留日志请在完成前导出）
- 中途断电/失败：直接重启再进向导，已完成的步骤自动跳过续跑；修改了计划选择则会安全重来（已建的 AOS 分区会先清掉）

完成后自动重启，**可拔出安装介质**。首次启动先要求输入磁盘解锁口令（默认与账户口令相同），然后进入登录界面。

## 4. U 盘 ISO 安装（v1 路径）

> 以下为 1.1 ISO 的 U 盘安装路径。ISO 内是 v1 安装器，流程与 v2 向导略有差异（见 §5）。

### 4.1 校验

macOS / Linux：

```bash
shasum -a 256 aos-1.1.iso     # macOS
sha256sum aos-1.1.iso         # Linux
```

Windows（PowerShell）：

```powershell
Get-FileHash .\aos-1.1.iso -Algorithm SHA256
```

结果应等于 §1 列出的 SHA256 值。

### 4.2 写入 U 盘

> 这是**整盘写入**，不是复制文件。选错盘会清空那块盘的数据，先确认盘符/设备名。

macOS：

```bash
diskutil list                       # 找到 U 盘，例如 /dev/disk4
diskutil unmountDisk /dev/disk4
sudo dd if=aos-1.1.iso of=/dev/rdisk4 bs=8m status=progress
diskutil eject /dev/disk4
```

Linux：

```bash
lsblk                               # 找到 U 盘，例如 /dev/sdb
sudo dd if=aos-1.1.iso of=/dev/sdb bs=8M status=progress oflag=sync
sync
```

Windows 推荐 [balenaEtcher](https://etcher.balena.io/)（选 ISO → 选 U 盘 → Flash），
或 [Rufus](https://rufus.ie/)（分区类型 **GPT**、目标系统 **UEFI**、**DD 镜像模式**写入）。

### 4.3 从 U 盘启动

1. 插上 U 盘，开机时按启动菜单键（F12 / F11 / F8 / Esc，视品牌而定）
2. 选择带 **UEFI** 前缀的 U 盘项
3. 如果启动失败或黑屏，进 BIOS：
   - 关闭 **Secure Boot**
   - 关闭 RAID / Intel RST，磁盘模式改为 **AHCI**（否则安装器看不到硬盘）

#### Mac（Intel 机型）

1. 插上 U 盘，开机时按住 **Option（⌥）**，出现启动选择界面后选 **EFI Boot**
2. 带 **T2 芯片**的机型（2018 年后的 MacBook Pro / Mac mini 等）：先在 macOS 的
   「恢复模式 → 启动安全性实用工具」里允许「从外部介质启动」，否则 U 盘不会出现在启动菜单
3. Apple Silicon（M1/M2/M3…）**不支持**：这些机器不提供 UEFI 启动 Linux 的入口
4. 老机型（2012–2015）如果停在黑屏，拔掉其它外设重试；集成显卡走内核 i915 驱动，无需额外设置

##### MacBook Air 兼容性

| 机型 | 能否安装 | 说明 |
|---|---|---|
| Air 2010（3,1 / 3,2） | 可以 | NVIDIA 320M 走 nouveau，图形界面可能慢；失败会自动回退文本界面 |
| Air 2011–2012 | 可以 | Intel HD 3000 / 4000，i915 正常；无线多为 BCM43224，`brcmsmac` 可用 |
| Air 2013–2017 | 可以 | i915 正常；无线为 BCM4360，镜像已内置 `broadcom-wl`，装好即可用 |
| Air 2008–2009 | **不行** | 32 位 EFI 固件，无法启动 x86_64 内核 |

MacBook Air 没有有线网口。安装过程完全离线；2013–2017 机型装好后无线可直接用
（镜像内置 Broadcom `wl` 驱动与 `wpa_supplicant`，属非自由驱动）。2010–2012 的
BCM4322/43224 仍可能不可用，可准备 USB 无线网卡（MediaTek mt7601u / Realtek rtl8xxxu）
或 USB 转以太网（RTL8153 / AX88179）。

安装前在 macOS 里用「磁盘工具」把 APFS / HFS+ 分区压缩出至少 16 GiB 未分配空间；
老系统（El Capitan / Sierra）在「磁盘工具 → 分区」里拖动调整，再到「分区」页把新增空间保持为「空闲」。

### 4.4 U 盘安装器（v1）：回答几个问题

启动后进入**图形安装器**，没有可用显示设备时自动回退文本界面。九行选项：

| 行 | 说明 |
|---|---|
| Language | 中文（简体）/ English |
| Keyboard | us / gb / de / fr / es / jp / kr / ru |
| Timezone | Asia/Shanghai 等 8 个常用时区 |
| Disk | 选中要安装的磁盘（显示容量与型号，已有系统的盘标 `[existing OS]`） |
| Mode | `Erase entire disk` 整盘 / `Alongside existing OS` 并存 |
| Account | 用户名 + 口令（小写字母开头） |
| Encryption | 默认 **LUKS2 全盘加密**，解锁口令默认复用账户口令；可关闭 |
| Network | 有线 / Wi-Fi（装好自动连）/ 跳过 |
| Remote SSH | 开启（默认）/ 关闭 |

文本界面：`↑` `↓` 移动，`←` `→` 修改，`Enter` 继续，`q` 退出；
确认页整盘输入 `erase`、并存输入 `install` 后开始。
日志在 `/var/log/aos-install.log`；装完重启会自动删除 `AOSLIVE` 临时分区、
扩容根分区并移除临时 UEFI 项（清理日志见 `/boot/aos-installer-cleanup.log`）。

## 5. 首次启动

1. 开机先输入磁盘解锁口令（默认与账户口令相同；黑底文本提示，不会被日志刷掉）
2. 在登录界面用安装时设置的账户登录（不是 `aos/aos`）
3. 首次登录会弹出「AOS // 首次启动」：
   - 主题：AOS 默认 / 深色高对比 / 浅色
   - 智能体：OPENCODE
4. 选择后按 `Enter`，进入「AOS // 智能场」桌面

常用快捷键：

| 快捷键 | 功能 |
|---|---|
| `Super + Return` | 打开终端 |
| `Super + A` | 打开副驾（Agent 面板） |
| `Super + G` | 打开 AOS 速览（时钟 / 天气 / 日历） |
| `Super + Tab` | 切换窗口 |
| `Ctrl + Space` | 切换英文键盘 / 中文拼音（默认英文） |

> 智能体需要先安装 CLI：在终端执行 `aos-agentd --install opencode`，之后副驾才能真正下任务。

## 6. 先在虚拟机里试（可选）

不想动真机，可以先用 QEMU 跑一遍 U 盘 ISO：

```bash
qemu-img create -f qcow2 aos-disk.qcow2 40G

qemu-system-x86_64 -enable-kvm -m 4096 -smp 4 -machine q35 \
  -drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
  -drive if=pflash,format=raw,file=/usr/share/OVMF/OVMF_VARS_4M.fd \
  -cdrom aos-1.1.iso \
  -drive file=aos-disk.qcow2,if=virtio,format=qcow2 \
  -vga std -usb -device usb-tablet
```

`-vga std` 让虚拟机有 DRM/KMS 设备，才能看到图形界面；没有显示设备时会自动回退文本界面。
安装时选 `/dev/vda` 这块 40G 的空盘。

Windows 免 U 盘路径（v2）的等价验证由构建机上的 `build/test-installer-v2.sh` 自动化完成
（winboot 等价注入 → 首启 setup → 磁盘引导 → 断言），不需要手动搭虚拟机。

## 7. 常见问题

**重启后没进安装向导，还是 Windows**
固件忽略了新引导项：开机按 F12（或 F11/F8/Esc）选 **HDD / UEFI 默认启动项**，
不要选 Windows Boot Manager。华为等固件可能过滤非 Windows 启动项，fallback 路径
（`\EFI\BOOT\BOOTX64.EFI`）就是为这种情况准备的。

**向导里看不到硬盘**
多半是 RAID / Intel RST 模式，进 BIOS 改成 AHCI。

**安装中失败 / 想重来**
直接重启即可再次进入安装向导：已完成的步骤自动跳过。想改之前的选择（换盘、换加密方式）
也没关系，向导会安全重来（已建的 AOS 分区先清掉再按新计划做）。Windows 分区与引导
在任何失败状态下都不会被破坏。

**装完重启还是进安装向导**
正常情况安装成功会自动删除暂存分区并重启进新系统。如果反复进向导，说明上次安装未走
完引导接管步骤——按向导续跑完成即可；确认 BIOS 启动顺序没有把 U 盘/其它盘排在前面。

**想在 Mac 上装 AOS**
只支持 Intel Mac（Apple Silicon 不支持），走 §4 的 U 盘路径。先备份，再用 macOS
「磁盘工具」压缩 APFS 容器，留出至少 16 GiB **未分配空间**（不要新建 APFS 卷）。
安装方式选 `Alongside existing OS`，AOS 复用 Mac 现有的 EFI 分区新建根分区，不删除 macOS。
之后开机按住 **Option** 选择 `EFI Boot` 进 AOS；回 macOS 用「系统设置 → 启动磁盘」。
（在 Mac 上装过 Boot Camp Windows 的机器也可以直接走 §2 的 Windows 路径。）

**想和 Windows 双启动**
直接用 §2 的 Windows 免 U 盘路径，它就是为双启动设计的：只在空闲区新建 AOS 分区、
复用现有 ESP，原有分区与引导文件不会被改写。开机时在 UEFI 启动菜单里选择系统。

**磁盘加密**
默认启用 LUKS2 全盘加密（整盘与双启动都一样），解锁口令默认复用账户口令（只设一次）。
- 想用不同的解锁口令：在向导「加密」一步单独填写（至少 8 位）
- 想关闭加密：在向导「加密」一步切换为不加密（双启动场景允许）
- 首次启动先在黑底文本界面输入一次解锁口令，再进入登录界面
- TPM2 自动解锁暂未开放

---

当前版本：Windows 免 U 盘安装为 v2 链路（暂存镜像 + 首启 setup 向导）；
U 盘 ISO 仍为 1.1 v1 链路，保留至 v1 归档失效。

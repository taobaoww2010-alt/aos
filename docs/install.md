# AOS 安装指南（1.1 版）

AOS 的安装方式和 Omarchy 一样：**下载镜像 → 写入 U 盘 → 开机回答几个问题 → 完成**。
不需要在 Windows 里先装虚拟机，也不用分区工具手动操作。

---

## 1. 准备

| 项目 | 要求 |
|---|---|
| U 盘 | **≥ 8 GB**，内容会被完全清空 |
| 电脑 | UEFI 启动（2012 年后的机器基本都支持） |
| 目标磁盘 | **≥ 16 GB**，默认整盘安装并启用 LUKS 加密；并存安装需要 ≥ 14 GiB 未分配空间 |
| 网络 | 安装过程不需要联网 |

镜像文件（下载地址：<https://www.daoyi.xin/downloads/aos/>）：

```
aos-1.1.iso                       约 3.8 GB
SHA256: fdea4ce3564f671bb2466b84b62afc1cc6ada0316da8c0add885344e15c9f62b
```

这是标准的可启动 ISO，和 Omarchy 一样用 Etcher / Rufus / `dd` 写盘，不需要额外的写盘器。

## 2. 校验

macOS / Linux：

```bash
shasum -a 256 aos-1.1.iso     # macOS
sha256sum aos-1.1.iso         # Linux
```

Windows（PowerShell）：

```powershell
Get-FileHash .\aos-1.1.iso -Algorithm SHA256
```

结果应等于上面的 SHA256 值。

## 3. 写入 U 盘

> 这是**整盘写入**，不是复制文件。选错盘会清空那块盘的数据，先确认盘符/设备名。

### macOS

```bash
diskutil list                       # 找到 U 盘，例如 /dev/disk4
diskutil unmountDisk /dev/disk4
sudo dd if=aos-1.1.iso of=/dev/rdisk4 bs=8m status=progress
diskutil eject /dev/disk4
```

### Linux

```bash
lsblk                               # 找到 U 盘，例如 /dev/sdb
sudo dd if=aos-1.1.iso of=/dev/sdb bs=8M status=progress oflag=sync
sync
```

### Windows

推荐 [balenaEtcher](https://etcher.balena.io/)：

1. 打开 Etcher，选择 `aos-1.1.iso`
2. 选择 U 盘
3. 点 **Flash**，等待校验完成

也可以用 [Rufus](https://rufus.ie/)：

- 选择 `aos-1.1.iso`
- 分区类型 **GPT**，目标系统 **UEFI**
- 写入方式选 **DD 镜像模式**，开始写入

### Windows 免 U 盘安装（推荐）

Windows 10/11 可以直接运行安装向导，不需要 U 盘，也不会重写 Windows 分区：

1. 下载 <https://www.daoyi.xin/downloads/aos/aos-install.exe>
2. 右键选择 **「以管理员身份运行」**（会请求 UAC 权限）
3. 确认预检信息后点 **「开始安装」**。向导会自动：
   - 下载 `aos-1.1.iso` 并校验 SHA-256（约 3.8 GB，支持断点续传）
   - 暂停 BitLocker（下次进入 Windows 会自动恢复）
   - 优先使用 C 盘右侧的未分配空间；C 盘不够时自动改用同一块系统盘上 D 盘右侧的空间，必要时压缩 D 盘
   - 在空闲区末尾创建 5 GiB 的 `AOSLIVE` 临时 FAT32 分区，复制 ISO 内容与签名引导文件
   - 把 live 引导器写到 ESP 的固件默认路径 `\EFI\BOOT\BOOTX64.EFI`，并设置一次性 UEFI 启动（BootNext）
4. 点 **「立即重启」**，机器会进入 AOS 图形安装器（安装方式已锁定为「与已有系统并存」）。
   如果重启后仍回到 Windows，说明固件忽略了 NVRAM 项：开机按 **F12**，选择 **HDD Device 1**
   （不要选 Windows Boot Manager），就会从默认路径进入安装器。
5. 设置账户与加密口令，完成安装并重启
6. AOS 首次启动会**自动**删除 `AOSLIVE` 临时分区、把根分区扩展到可用空间，并移除临时 UEFI 项

要求与说明：

| 项目 | 要求 |
|---|---|
| 系统 | Windows 10/11，管理员权限 |
| 磁盘 | GPT + UEFI 启动；**同一块系统盘**上至少能腾出 **29 GiB**（24 GiB AOS + 5 GiB 临时分区），C 盘不够时会自动使用 D 盘 |
| Secure Boot | 可以保持开启，安装向导使用 Microsoft 签名的 Fedora shim |
| ESP 剩余空间 | 至少 32 MB（写入默认引导路径） |
| BitLocker | 自动暂停 2 次重启，进入 Windows 后自动恢复 |
| 清理日志 | 安装后的 AOS 里：`/boot/aos-installer-cleanup.log`（若 `/boot` 未挂载则退到 `/etc/aos/installer-cleanup.log`） |

> 如果中途失败，重新运行向导即可：上次残留的 `AOSLIVE` 分区会先被删除再重新创建。
> 若 C 盘和 D 盘都无法腾出足够空间，请先清理磁盘，或改用 U 盘安装。

## 4. 从 U 盘启动

1. 插上 U 盘，开机时按启动菜单键（F12 / F11 / F8 / Esc，视品牌而定）
2. 选择带 **UEFI** 前缀的 U 盘项
3. 如果启动失败或黑屏，进 BIOS：
   - 关闭 **Secure Boot**
   - 关闭 RAID / Intel RST，磁盘模式改为 **AHCI**（否则安装器看不到硬盘）

### Mac（Intel 机型）

1. 插上 U 盘，开机时按住 **Option（⌥）**，出现启动选择界面后选 **EFI Boot**
2. 带 **T2 芯片**的机型（2018 年后的 MacBook Pro / Mac mini 等）：先在 macOS 的
   「恢复模式 → 启动安全性实用工具」里允许「从外部介质启动」，否则 U 盘不会出现在启动菜单
3. Apple Silicon（M1/M2/M3…）**不支持**：这些机器不提供 UEFI 启动 Linux 的入口
4. 老机型（2012–2015）如果停在黑屏，拔掉其它外设重试；集成显卡走内核 i915 驱动，无需额外设置

#### MacBook Air 兼容性

| 机型 | 能否安装 | 说明 |
|---|---|---|
| Air 2010（3,1 / 3,2） | 可以 | NVIDIA 320M 走 nouveau，图形安装器可能慢；失败会自动回退文本界面 |
| Air 2011–2012 | 可以 | Intel HD 3000 / 4000，i915 正常；无线多为 BCM43224，`brcmsmac` 可用 |
| Air 2013–2017 | 可以 | i915 正常；无线为 BCM4360，镜像已内置 `broadcom-wl`，装好即可用 |
| Air 2008–2009 | **不行** | 32 位 EFI 固件，无法启动 x86_64 内核 |

MacBook Air 没有有线网口。安装过程完全离线；2013–2017 机型装好后无线可直接用
（镜像内置 Broadcom `wl` 驱动与 `wpa_supplicant`，属非自由驱动）。2010–2012 的
BCM4322/43224 仍可能不可用，可准备 USB 无线网卡（MediaTek mt7601u / Realtek rtl8xxxu）
或 USB 转以太网（RTL8153 / AX88179）。

安装前在 macOS 里用「磁盘工具」把 APFS / HFS+ 分区压缩出至少 16 GiB 未分配空间；
老系统（El Capitan / Sierra）在「磁盘工具 → 分区」里拖动调整，再到「分区」页把新增空间保持为「空闲」。

## 5. 安装器：回答几个问题

启动后进入**图形安装器**（深色界面，鼠标点击或键盘操作）。没有可用显卡/显示设备时，
会自动回退到同样的文本界面，选项与流程一致。

图形界面里：`‹` `›` 切换选项，账户直接输入用户名与口令，勾选确认后点「开始安装」。
文本界面里：`↑` `↓` 移动，`←` `→` 修改，`Enter` 继续，`q` 退出。

七行选项：

| 行 | 说明 |
|---|---|
| Language | 中文（简体）/ English |
| Keyboard | us / gb / de / fr / es / jp / kr / ru |
| Timezone | Asia/Shanghai 等 8 个常用时区 |
| Disk | 选中要安装的磁盘（会显示容量与型号，已有系统的盘会标 `[existing OS]`） |
| Mode | `Erase entire disk` 整盘安装 / `Alongside existing OS` 与已有系统并存 |
| Account | 用户名 + 口令（用户名需小写字母开头） |
| Encryption | 默认 **LUKS2 全盘加密**，解锁口令默认复用账户口令；也可以关闭 |

操作方式：

- `↑` `↓` 移动，`←` `→` 修改选项
- `Enter` 进入编辑 / 继续
- `q` 退出安装器

选好之后按 `Enter` 进入确认页，页面会列出目标磁盘与安装方式。
整盘安装需要输入 `erase`，并存安装需要输入 `install`，回车后开始。

**安装过程中会做什么**：整盘模式会清空目标磁盘并重建分区（ESP + 2 GiB `/boot` + 根分区）；并存模式在空闲空间新建 `/boot` 与根分区，复用现有 ESP，不改动其它系统。根分区默认用 LUKS2 加密，随后把 ISO 里预装好的根镜像直接解压写入（约 9 GB），再扩容、生成唯一文件系统 UUID、写入引导项。全程离线，通常 **2–5 分钟**，日志在 `/var/log/aos-install.log`。

完成后按 `Enter` 重启，**拔出 U 盘**。首次启动会先要求输入磁盘解锁口令（默认与账户口令相同），然后进入登录界面；UEFI 启动菜单里会保留原系统和 AOS 两项。

## 6. 首次启动

1. 开机进入登录界面
2. 用安装时设置的账户登录（不是 `aos/aos`）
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

## 7. 先在虚拟机里试（可选）

不想动真机，可以先用 QEMU 跑一遍：

```bash
qemu-img create -f qcow2 aos-disk.qcow2 40G

qemu-system-x86_64 -enable-kvm -m 4096 -smp 4 -machine q35 \
  -drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
  -drive if=pflash,format=raw,file=/usr/share/OVMF/OVMF_VARS_4M.fd \
  -cdrom aos-1.1.iso \
  -drive file=aos-disk.qcow2,if=virtio,format=qcow2 \
  -vga std -usb -device usb-tablet
```

`-vga std` 让虚拟机有 DRM/KMS 设备，才能看到图形安装器；没有显示设备时会自动回退文本界面。

安装时选 `/dev/vda` 这块 40G 的空盘。

## 8. 常见问题

**开机直接进了原来的系统**
BIOS 里没选 UEFI 启动项，或者 Secure Boot 拦截了未签名的引导器 → 关闭 Secure Boot、手动选 `UEFI: <U盘>`。

**安装器里看不到硬盘**
多半是 RAID / Intel RST 模式，进 BIOS 改成 AHCI。

**卡在分区或写入阶段失败**
看安装日志 `/var/log/aos-install.log`；换一块 U 盘/接口重试，确认目标盘没有硬件故障。

**装完重启还是进安装器**
U 盘没拔，或 BIOS 启动顺序仍把 U 盘排在前面。

**想在 Mac 上装 AOS**
只支持 Intel Mac（Apple Silicon 不支持）。先备份，再用 macOS「磁盘工具」压缩 APFS 容器，
留出至少 16 GiB **未分配空间**（不要新建 APFS 卷）。安装方式选 `Alongside existing OS`，
AOS 复用 Mac 现有的 EFI 分区新建根分区，不删除 macOS。
之后开机按住 **Option** 选择 `EFI Boot` 进 AOS；回 macOS 用「系统设置 → 启动磁盘」。
Wi-Fi：Broadcom 芯片的部分老机型可能没有驱动，建议先接 USB 网卡或有线网络。

**想和 Windows 双启动**
把安装方式选成 `Alongside existing OS`。要求：磁盘是 GPT、已有 EFI 系统分区（ESP），并且至少留出 16 GiB 未分配空间。
AOS 只会在空闲空间里新建根分区、复用现有 ESP，原有分区与引导文件不会被改写；开机时在 UEFI 启动菜单里选择系统。

**并存安装时选不到 Alongside**
目标磁盘上没有 ESP，或空闲空间不足 14 GiB。先在 Windows 的「磁盘管理」里压缩出空间。

**磁盘加密**
1.1 默认启用 LUKS2 全盘加密：整盘安装时，安装器会把根分区加密，解锁口令默认复用账户口令（只问一次）。装完首次启动时，先在黑底界面输入一次解锁口令，再进入登录界面。
- 想用不同的解锁口令：在图形安装器的「LUKS 口令」里单独填写（至少 8 位）
- 想关闭加密：把「磁盘加密」切到「关闭 — 不加密磁盘」
- 并存安装（与 Windows / macOS 双启动）不加密：它复用现有 ESP，只新建 `/boot` 与根分区
- TPM2 自动解锁暂未开放

---

当前为 1.1 版：系统、桌面、ISO 安装器可用；默认 LUKS2 加密；智能体 CLI 需手动安装。

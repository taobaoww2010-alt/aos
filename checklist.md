# 验收清单：AOS 无 U 盘安装器（Windows 引导 + AOS live 安装 + 首启清理）

## Windows 引导器

- [x] `aos-install.exe` 以管理员权限运行，预检 GPT / UEFI / Secure Boot / BitLocker / C 盘空间。
- [x] 优先使用 C 盘右侧未分配空间；不足时自动压缩 C 盘。
- [x] 分区变更前自动暂停 BitLocker（2 次重启后自动恢复，失败时回退 `manage-bde`）。
- [x] 在空闲区末尾创建 5 GiB FAT32 临时分区（卷标 `AOSLIVE`），复制 ISO 内容与 `aos-bootstrap.conf`。
- [x] 从 `images/esp.tar.zst` 提取 Fedora 签名 shim/grub，写入 `\EFI\fedora`，grub 配置用 `root=live:LABEL=AOSLIVE`。
- [x] （V1，已废弃）通过 `bcdedit` 创建一次性固件启动项 —— 实机 0xc000007b，V2 改为 ESP 默认路径 + 原生 NVRAM，见文末。

## AOS live 安装

- [x] `read_bootstrap()` 读取 `aos-bootstrap.conf`，解析目标磁盘与空闲区间。
- [x] bootstrap 模式只允许「并存安装」，并跳过「目标盘是 live 盘」的拒绝逻辑。
- [x] `sfdisk --append --force --no-reread` 写表后，用 BLKPG ioctl 让内核创建新分区设备。
- [x] 安装完成后写入清理 conf / 脚本 / 一次性 systemd 单元，并立即移除临时 UEFI 项。

## 首启清理

- [x] 删除临时 `AOSLIVE` 分区。
- [x] `growpart` 扩展根分区（实测 32.5 GiB → 37.5 GiB，`sfdisk --resize` 不存在，已替换）。
- [x] `btrfs filesystem resize max` 扩展文件系统（composefs 下 `/sysroot` 只读，改用可写挂载点 `/etc`）。
- [x] 日志写入 `/boot/aos-installer-cleanup.log`（不可写时退到 `/etc/aos/`、`/var/log/`）。
- [x] 清理完成后删除 conf，单元不会重复执行。

## 文档与发布

- [x] `docs/install.md` 增加「Windows 免 U 盘安装（推荐）」章节、要求与清理日志说明。
- [x] `site/index.html` 增加 Windows 安装向导下载入口。
- [x] ISO SHA256 更新为 `88e7a4b3…be3c5b`，`aos-install.exe` 重新交叉编译。
- [x] `aos-install.exe`、`aos-1.1.iso`、校验和上传到 `39.105.218.239:/var/www/daoyi`。
- [x] 线上验证下载链接与 SHA256。

## 根镜像 /var 持久化修复

- [x] 安装器在部署 fstab 写入 `/ostree/deploy/default/var /var none bind 0 0`。
- [x] 安装时创建 `/var/home`、`/var/roothome`、`/var/log/journal`，并补 `home_root_t` / `var_log_t` 标签。
- [x] 实测 `/var` 为可写 bind 挂载；`/var/home` 标签 `home_root_t`，`/var/log` 标签 `var_log_t`。
- [x] 首启 `aos-firstboot` 成功创建 `/var/home/amy`，不再是 `cannot create directory /var/home`。
- [x] `/root -> var/roothome` 与持久 journal 目录均存在。
- [x] 该修复下重新验证首启清理：删分区 3、growpart 32.5→37.5 GiB、btrfs 扩容、日志写入 `/boot`、conf 删除。

## 端到端验证记录（QEMU）

- [x] 48 GiB GPT 测试盘：ESP + 8 GiB 数据分区 + 34.5 GiB 空闲 + 5 GiB `AOSLIVE`。
- [x] live 自动安装通过（5 步全 OK），BLKPG 成功创建 `/dev/vda4`、`/dev/vda5`。
- [x] 重启进入已安装 AOS（UEFI 项 `AOS` 生效）。
- [x] 首启清理日志显示：删除分区 3、growpart 成功后设备增至 40265301504 字节、btrfs 扩容成功。
- [x] 清理后分区表仅剩 ESP / DATA / AOSBOOT / AOSROOT，`AOSLIVE` 与 conf 都已消失。

## 支持安装到 D 盘（同一块系统盘）

- [x] `preflight.ps1` 输出系统盘上所有固定 NTFS 卷的可压缩空间（`vols=C:4.2:198.9,D:80.2:99.0`）。
- [x] `prepare.ps1` 优先用 C 盘；C 盘不足时自动选最靠后的卷（通常 D 盘）压缩并创建临时分区。
- [x] 重试时先删除上次残留的 `AOSLIVE` 分区。
- [x] 以模拟 Storage cmdlet 跑通选择/压缩/建分区数学：D 盘压缩 21.5 GiB，空闲区 24 GiB，临时分区 5 GiB 落到磁盘末尾。
- [x] PowerShell 输出统一 UTF-8，GUI 中文提示不再乱码。
- [x] 三个 `.ps1` 通过 PowerShell 语法解析。
- [x] 新 EXE 发布：SHA256 `12a20d12…6a85c22`。
- [ ] 真机验证（等待用户在 Windows 上运行）。

## V2 引导修正（Omarchy 对照）

- [x] 删除 `boot.ps1` 与所有 BCD 复制/chainload 代码。
- [x] `fw.ps1`：`SeSystemEnvironmentPrivilege` 提权，创建/复用 `Boot####`（`\EFI\BOOT\BOOTX64.EFI`），写 `BootOrder` 与 `BootNext`；失败降级为 F12 提示。
- [x] `prepare.ps1` 输出 ESP 分区号/偏移/大小/GUID/扇区；校验 FAT32 与 ≥32 MB 剩余空间。
- [x] `win::write_esp_boot()`：ESP `\EFI\BOOT\{BOOTX64.EFI,grubx64.efi}` + `\EFI\fedora\grub.cfg`，已有文件备份 `.aosbak`。
- [x] `engine.rs` 删除 `bootuuid.cfg`，由 BLS 生成 `search --label AOSBOOT` 菜单。
- [x] `patch_bls` 强制 `quiet loglevel=3 plymouth.enable=0 rd.udev.log_level=3` 并保证 `rd.luks.uuid`。
- [x] `validate_boot`：loader/config/BLS UUID/内核与 initrd/owner.conf/firstboot 链接任一失败即安装失败。
- [x] `aos-firstboot` 删除 `/etc/aos/owner.conf`；清理服务只删 `AOS Installer` 项。
- [x] `cargo check` 通过（Linux installer + Windows writer）。
- [x] 新 ISO 重建；从 ISO 内提取的 `aos-installer`（`47543cae…`）与 GUI（`3e3589a1…`）与构建产物 SHA256 一致。
- [x] QEMU 冷启动冒烟：GRUB → live → 新 GUI 进入事件循环，无崩溃。
- [x] QEMU 全流程整盘安装（加密关闭）：5 步全 OK，`validate_boot` 各检查点通过，重启后固件从 `\EFI\BOOT\BOOTX64.EFI` 加载 `Boot0008 "AOS"`，GRUB 显示 `AOS` / `AOS (fallback)`。
- [x] 首启 `aos-firstboot` 输出 `created aos` / `removed install config`，图形登录后进入桌面。
- [ ] QEMU 并存安装（需带 Windows 布局的测试盘）。
- [ ] 华为实机：新 EXE 准备 → 重启进入 live → 安装 → 自动解锁/登录。

## 已知限制

- QEMU 测试使用非 Secure Boot 的 OVMF；Secure Boot 链（Microsoft 签名 shim、Fedora 签名 grub/kernel）已单独核对，未在实机验证。
- Windows 实机无法在当前环境运行，仅完成交叉编译、PowerShell 语法解析与逻辑模拟；等待实机验证。
- D 盘必须是**与 C 盘同一块物理系统盘**上的分区；独立第二块硬盘暂不支持（live 安装器要求目标盘已有 ESP）。

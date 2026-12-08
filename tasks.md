# 任务清单：AOS 无 U 盘安装器

> 依赖 spec.md。按顺序执行；每步完成后更新状态。

## T1. AOS live 外壳与清理（Linux 侧）

- [x] `installer/src/engine.rs`
  - 新增 `Bootstrap`、`read_bootstrap()`、`region_is_free()`。
  - `Options` 增加 `free: Option<FreeRegion>`、`bootstrap: Option<Bootstrap>`。
  - bootstrap 模式跳过 live 盘 / 挂载拒绝；使用指定空闲区。
  - 步骤 4 写入清理 conf/script/unit 并启用；删除临时 UEFI 项。
- [x] `installer/gui/src/main.rs`
  - 读取 bootstrap；保留 live 盘；锁定磁盘/安装方式；传 `free`/`bootstrap`。
- [x] `cargo check -p aos-installer && cargo check -p aos-installer-gui`
- [x] `cargo clippy`（不新增 warning）

## T2. Windows 启动器 GUI

- [x] `installer/writer/Cargo.toml`
  - 二进制名 `aos-install`；删除 `lzma-rs`；新增 `ruzstd`、`tar`、`windows-sys`。
- [x] `installer/writer/src/main.rs` 重写为 GUI 入口 + 状态机。
- [x] 新增 `installer/writer/src/ui.rs`：Win32 窗口、进度条、按钮、`WM_TIMER` 轮询。
- [x] 新增 `installer/writer/src/win.rs`：管理员检测/提权、UEFI/Secure Boot/BitLocker 预检、PowerShell 调用。
- [x] 新增 `installer/writer/src/prepare.ps1`（`include_str!`）：暂停 BitLocker、压缩 C:、创建 5 GiB FAT32 `AOSLIVE`、输出键值结果。
- [x] 新增 `installer/writer/src/download.rs`：curl 断点续传、SHA-256 校验、复用已下载文件。
- [x] 新增 `installer/writer/src/iso.rs`：挂载 ISO、robocopy 复制、卸载、提取 esp.tar.zst 的 shim/grub、写 grub.cfg 与 aos-bootstrap.conf。
- [x] 新增 `installer/writer/src/boot.ps1` + `win.rs`：bcdedit 创建 UEFI 项、设置一次性 bootsequence、重启。
- [x] `build/build-writer.sh` 输出改为 `aos-install.exe`。

## T3. 构建与 QEMU 验证

- [x] 构建机重新构建安装器与 ISO（不重建 root 镜像）：
  `sudo SKIP_INSTALLER_BUILD=0 ./build/build-installer.sh`
- [x] 交叉编译：`./build/build-writer.sh`，确认生成 `aos-install.exe` 与 sha256。
- [x] 构造 QEMU 测试盘：GPT + ESP + 数据分区 + 24 GiB 空闲 + 5 GiB FAT32 `AOSLIVE`（ISO 内容 + 签名 shim/grub + aos-bootstrap.conf）。
- [x] OVMF 启动，进入 live 自动安装器并完成并存安装（BLKPG 添加分区）。
- [x] 重启后验证：`AOSLIVE` 已删除、根分区 growpart 扩容（32.5→37.5 GiB）、btrfs 扩容、清理配置已删除、能启动到 AOS。
- [x] 保存 `/boot/aos-installer-cleanup.log`。

## T4. 文档与发布

- [x] `docs/install.md`：新增「Windows 免 U 盘安装」章节与限制说明。
- [x] `site/index.html`：安装区增加 `aos-install.exe` 下载入口。
- [x] 上传 `aos-install.exe`、更新后的 ISO 与校验和到 `root@39.105.218.239:/var/www/daoyi`。
- [x] 线上验证下载链接与 SHA256。

## T5. 根镜像 /var 持久化（追加）

- [x] 安装器写入 `/var` bind 挂载并创建 `home` / `roothome` / `log/journal`，补 SELinux 标签。
- [x] 重建 ISO，QEMU 验证 `/var` 可写、首启创建 `/var/home/amy`、清理流程仍正常。
- [x] 更新 ISO 校验和并重新发布。

---

# V2：按 Omarchy 实际引导设计重做（spec.md §2–§6）

> V1 的 T3/T4 验证的是旧引导路径（BCD chainload），实机已证明不可用。以下任务覆盖替换方案。

## T6. Windows 端：默认引导路径 + 原生 NVRAM BootNext

- [x] 删除 `installer/writer/src/boot.ps1` 与 `win.rs` 中的 BCD 调用。
- [x] 新增 `installer/writer/src/fw.ps1`（PowerShell + Win32 P/Invoke，与 `fw.rs` 等价）：
  - [x] `SeSystemEnvironmentPrivilege` 提权。
  - [x] 读改写 `BootOrder`，创建/复用 `Boot####`（描述 `AOS Installer`，路径 `\EFI\BOOT\BOOTX64.EFI`，ESP GPT 分区）。
  - [x] 写 `BootNext`；失败返回可展示的错误但不中止。
- [x] 临时分区卷标保持 `AOSLIVE`（live 配置与清理逻辑共用）；`GRUB_CFG` 增加 `search --label AOSLIVE`、`timeout=1`。
- [x] `win.rs` 新增 `mount_esp()` / `write_esp_boot()`：写 ESP `\EFI\BOOT\{BOOTX64.EFI,grubx64.efi}` 与 `\EFI\fedora\grub.cfg`，已有文件先备份 `.aosbak`。
- [x] 完成页：BootNext 成功 → 提示自动进入；失败 → 提示 F12 选 `HDD Device 1`。
- [x] 预检：ESP 存在/FAT32/剩余空间 ≥ 32 MB；`prepare.ps1` 输出 ESP 分区号、偏移、大小、GUID、扇区大小。

## T7. AOS 安装器：配置生成、校验与首启

- [x] `engine.rs` 删除 `write_bootuuid()` 及调用。
- [x] `engine.rs` 新增 `render_esp_grub_cfg` / `write_esp_grub` / `install_esp_loader`：由 BLS 生成 `search --label AOSBOOT` 菜单，写 `EFI/aos/grub.cfg`、`EFI/fedora/grub.cfg`、`EFI/BOOT/BOOTX64.EFI`、`EFI/BOOT/grubx64.efi`。
- [x] `patch_bls`：保留 `rd.luks.uuid`；去 `rhgb`，补 `quiet loglevel=3 plymouth.enable=0 rd.udev.log_level=3`；返回 kernel/initrd/options。
- [x] 启动项 loader 固定为 `\EFI\BOOT\BOOTX64.EFI`；`register_aos_boot` 设置 `--bootorder` 与 `--bootnext`；Windows 项减少则安装失败。
- [x] 新增 `validate_boot`：ESP loader/config、BLS 的 UUID/`rd.luks.uuid`、内核/initrd 存在、owner.conf 与 firstboot 链接；失败即安装失败。
- [x] `aos-firstboot`：成功消费后同时删除 `/etc/aos/owner.conf`。
- [x] 清理服务：只删除描述为 `AOS Installer` 的一次性项（正式 `AOS` 项同路径，不能按 loader 删）；保留 `.aosbak` 不恢复，避免首启后失去引导路径。

## T8. 构建、QEMU 与实机验证

- [x] `cargo check`（Linux installer + Windows writer）。
- [x] 重建 ISO（内嵌 `aos-installer` `47543cae…` / `aos-installer-gui` `3e3589a1…`，SHA256 `fdea4ce3…9f62b`）与 `aos-install-full.exe`（SHA256 `f6276743…1fa01`）。
- [x] QEMU 冷启动冒烟：GRUB → live 根只读挂载 → `aos-installer-launch: try gui` → 新 GUI 进入事件循环。
- [x] QEMU 全流程（整盘安装、加密关闭）：确认页 → 5 步 OK → `validate_boot` 通过 → 重启进 GRUB「AOS」→ `aos-firstboot` 建号并删除安装配置 → 图形登录 → 桌面。
- [x] 固件记录 `Boot0008 "AOS"` 指向 `\EFI\BOOT\BOOTX64.EFI`，GRUB 菜单为 `AOS` 与 `AOS (fallback)`。
- [ ] QEMU 并存安装（需 root 权限构造 Windows 布局测试盘；V1 已验证分区/清理逻辑，V2 改动集中在引导文件）。
- [ ] 华为实机：新 EXE 准备 → 自动进入 live（或 F12→HDD Device 1）→ 安装 → 重启无 `no such device`、无手动 cryptsetup。
- [ ] 实机 `efibootmgr -v` 确认 AOS 指向 `\EFI\BOOT\BOOTX64.EFI`，Windows 项仍在。
- [x] 更新 `docs/install.md` 与 `site/index.html` 的引导说明与 SHA256（`fdea4ce3…c9f62b`）。
- [x] 上传 ISO / EXE / SHA256 并在服务器上 `sha256sum -c` 通过。

---

# T9. 安装期配置网络与 SSH（真机体验）

> 真机 <windows-host> 是笔记本，只有 Wi-Fi；装完必须能远程进入。网络与 SSH 选项进安装向导。

- [x] `engine.rs`：`Network` 枚举（Wired / Wifi{ssid,password} / Skip）与 `Options.ssh`。
- [x] `engine.rs::write_network`：非默认选择时写一次性单元 `aos-install-network.service`
      （`/etc/aos/install-network.{conf,sh}`），首启在 NetworkManager 之前落成
      `aos-wifi.nmconnection`（0600 root:root）并按需开关 sshd + firewalld；执行后自删。
- [x] 图形安装器：新增「网络」「远程登录」两行 + Wi-Fi SSID/口令输入；确认页显示选择。
- [x] 文本安装器：同样两行，`--net/--wifi-ssid/--wifi-pass/--ssh` 与 `aos.net=` 等内核参数。
- [x] 缩放修正：按当前帧缓冲模式（而非 connector 支持的最大模式）计算 `SLINT_SCALE_FACTOR`，
      否则 QEMU/外接屏上界面会被放大裁掉。
- [x] `build/verify-image.sh`：镜像默认 sshd 已开启（远程维护），校验期望同步修正。
- [x] 容器内验证首启脚本：Wi-Fi keyfile 内容/权限正确、SSH 关闭分支可执行、配置自删。
- [x] QEMU 截图确认新界面 9 行完整显示、无裁切；Wi-Fi 行出现后仍完整（含左右箭头与底部按钮）。
- [ ] 102 实机：Windows 运行安装包 → 重启进安装器 → 选 Wi-Fi + 开 SSH → 安装 → 进系统后
      从别的机器 `ssh <user>@<windows-host>` 验证。

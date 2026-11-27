# AOS 无 U 盘安装器 Spec（V2：按 Omarchy 的实际引导设计重做）

## 1. 目标与 V2 修正

在 Windows 上运行一个原生 GUI，**不写 U 盘**完成 AOS 安装：

1. Windows 端释放内置 ISO 到临时分区 `AOSLIVE`。
2. 在 ESP 的**默认引导路径** `\EFI\BOOT\BOOTX64.EFI` 安装一次性 live 引导器。
3. 重启后固件从该默认路径进入 live 安装器（不依赖 Windows BCD chainload）。
4. live 内完成并存安装（分区 / LUKS / ostree 不变）。
5. 安装结束时把同一默认路径换成已安装系统的配置，并写 NVRAM + BootNext。
6. 首启消费 `owner.conf`、删除临时分区、扩展根分区。

V2 的硬结论（来自 Omarchy 源码，见 §2）：

- **不能靠 Windows Boot Manager 链式加载 Linux**。Omarchy 从不这么做；它直接把引导器放到 ESP，并让固件通过 `\EFI\BOOT\BOOTX64.EFI` 或 NVRAM 项启动。
- **必须写 BootNext**。Omarchy 明确记录了「某些固件会改写 BootOrder」，因此用 BootNext 保证下一次启动进入刚装好的系统（`phases_impl.py:1543-1556`）。这与本机华为实测一致。
- **引导配置必须在安装末尾校验**。Omarchy 的 `validate_boot` 会断言 `limine.conf`、UKI、`/etc/kernel/cmdline`、加密 cmdline 和至少一条 UEFI 启动路径（`phases_impl.py:3311-3372`）。AOS 目前没有这一步，才让 UUID 写错、BLS 缺 `rd.luks.uuid` 的问题漏到实机。
- **不改 Secure Boot 结论**：保留 Fedora shim 方案（已签名链可用），但只把它放在 ESP 默认路径，不再经过 BCD。

## 2. Omarchy 调研结论（源码级）

本地对照源码：`reference/omarchy-iso/`（commit `2b4d645`）与 `reference/omarchy/`。

| 主题 | Omarchy 实际做法 | 源码位置 |
|---|---|---|
| 安装介质 | 只有 ISO + U 盘；必须关闭 Secure Boot 与 TPM | `omarchy.org/manual/getting-started` |
| 分区 | full-disk 或 free-space；默认 LUKS 全盘/分区加密 | `omarchy.org/manual/dual-boot-install` |
| 根文件系统 | ISO 内置 **预构建 root image**，安装时直接写入目标盘 | `builder/build-root-image.sh`、`phases_impl.py:752-760` |
| 引导器 | **Limine**（唯一支持），不是 GRUB/systemd-boot | `phases_impl.py:1304-1308` |
| 引导器位置 | ESP `\EFI\limine\limine_x64.efi`；`limine.conf` 在 ESP 根 | `phases_impl.py:1396-1422,1718-1720` |
| 默认路径兜底 | 可选 `enable_fallback`：把 loader 放到 `\EFI\BOOT\BOOTX64.EFI` | `phases_impl.py:1409-1411`、`configurator:1010` |
| 启动项 | 创建/复用 "Limine" 项 → `--bootorder` 置顶 → **`--bootnext`**；固件拒绝写 NVRAM 时只告警，提示 F11/F12 | `phases_impl.py:1431-1556` |
| 内核 | **UKI**（mkinitcpio + ukify），放 ESP `\EFI\Linux\*`；cmdline **烧进 UKI** | `phases_impl.py:2803-2908`、`uki_cmdline.py` |
| 加密 cmdline | `cryptdevice=UUID=…:root` + `rd.luks.name=…=root` + `root=/dev/mapper/root`；缺少则安装失败 | `phases_impl.py:1684-1688,3334-3335` |
| 安装末尾校验 | 校验 limine.conf 有系统项、UKI 非空、`/etc/kernel/cmdline` 存在、加密必有 `cryptdevice=`、至少一条 UEFI 启动路径 | `phases_impl.py:3311-3372` |
| 双系统 | 复用现有 ESP；只写自己的目录；**保护 Windows 启动项**（安装中 Windows 项消失就中止） | `phases_impl.py:1364-1383` |
| 首次启动 | `defer-provisioning`：安装时不建用户，首启再问键盘/用户名/口令；口令同时成为 LUKS 口令 | `omarchy.org/manual/getting-started`、`install/provisioning/*` |
| Secure Boot | shim/签名不在 Omarchy 支持范围内，直接要求关闭 | `omarchy.org/manual/getting-started` |

**对 AOS 的直接启示**：AOS 不是要照搬 Limine/UKI，而是照搬它的**约束条件与校验纪律**——
引导器落在固件必然扫描的路径、用 BootNext 保证一次性启动、安装末尾把「能不能启动」变成断言。

## 3. AOS 六个缺陷与 Omarchy 的对应解法

| # | 现状缺陷 | 证据 | V2 解法 |
|---|---|---|---|
| 1 | `bootuuid.cfg` 写入的 UUID 错一位 → GRUB `no such device` | `engine.rs:333-336,535-540`；实机 `Z:\EFI\aos\bootuuid.cfg` | 不再依赖 bootuuid：ESP 配置改为 `search --label AOSBOOT`，标签由 `mkfs.ext4 -L AOSBOOT` 固定；UUID 仅作兜底并现场校验 |
| 2 | BLS 缺 `rd.luks.uuid` → 需手动 cryptsetup | 旧 ISO；源码 `engine.rs:511-514` 已有逻辑 | 保留并**新增断言**：加密安装后逐个 BLS 必须含 `rd.luks.uuid=<luks-uuid>`，否则安装失败 |
| 3 | dracut 口令提示被日志刷掉/105s 超时 | 实机表现 | BLS options 强制去 `rhgb`、补 `quiet loglevel=3 plymouth.enable=0 rd.udev.log_level=3`；减少 console 输出 |
| 4 | `/etc/aos/owner.conf` 未被首启消费 → 退回 `aos/aos` | 实机 | 安装时写 0600、确保 `aos-firstboot.service` 已 enable；首启脚本成功后删除 owner.conf；安装末尾断言 unit 链接存在 |
| 5 | 华为 F12 过滤非 Windows NVRAM 项，BootOrder 首位不生效 | 实机 | 把 shim 同时放到 `\EFI\BOOT\BOOTX64.EFI`（固件 "HDD Device" 必然扫描）；NVRAM "AOS" 项指向它；再用 BootNext 保证下次启动 |
| 6 | Windows BCD chainload shim 失败 0xc000007b | 已实测并回滚 | 彻底删除 BCD 复制/chainload；Windows 端只写 UEFI NVRAM（Boot#### + BootNext） |

## 4. Windows 启动器改动（`installer/writer`）

### 4.1 删除 BCD 方案

删除 `installer/writer/src/boot.ps1` 及其调用；不再 `bcdedit /copy {bootmgr}`、不再改 `path`。

### 4.2 新增 `installer/writer/src/fw.rs`（原始 UEFI 变量写入）

目的：Windows 上没有 efibootmgr，`bcdedit` 也无法给任意 `.efi` 建固件项。用 Win32 API 直接写 NVRAM，等价于 `efibootmgr -c` + `--bootnext` + `--bootorder`。

- 提权：`OpenProcessToken` + `LookupPrivilegeValueW("SeSystemEnvironmentPrivilege")` + `AdjustTokenPrivileges`。
- 全局变量：`{8be4df61-93ca-11d2-aa0d-00e098032b8c}`。
  - `BootOrder`：现有顺序前面插入新 `BootXXXX`。
  - `Boot####`：`LOAD_OPTION_ACTIVE`，`description` = `AOS Installer`，device path = `HD(part, sig=ESP GPT GUID)`，file path = `\EFI\BOOT\BOOTX64.EFI`。
  - `BootNext`：写入新项编号（2 字节）。
- 读取/写入均用 `GetFirmwareEnvironmentVariableExW` / `SetFirmwareEnvironmentVariableExW`；变量属性 `NV+BS+RT`。
- 失败（固件只读/空间不足）不中止：记录日志，完成页提示「重启后按 F12 选择 HDD Device 1」。
- 复用已有同描述、同路径项，避免每次安装堆积。

### 4.3 `installer/writer/src/iso.rs`

- 临时分区卷标由 `AOSLIVE` 改为 **`AOSISO`**，与 ISO 内 live 引导配置的 `CDLABEL`/`LABEL` 一致（`build-installer.sh:260-268`）。
- 从 `esp.tar.zst` 额外提取：
  - `EFI/fedora/shimx64.efi`、`grubx64.efi`（已有）；
  - 不依赖 `EFI/BOOT/BOOTX64.EFI`（mkstandalone 无 `fat` 模块，读不了 FAT32 临时分区）。
- 写临时分区 `\EFI\fedora\grub.cfg`：`search --no-floppy --label AOSISO` + live 内核项（现有 `GRUB_CFG`，仅改标签）。

### 4.4 新增 `win::mount_esp()` 并写 ESP 默认路径

- 用 PowerShell 取 ESP 卷 `UniqueId`，`mountvol <id> <letter>:` 挂载；失败则提示关闭「快速启动」后重试。
- 备份已有 `\EFI\BOOT\BOOTX64.EFI` 为 `BOOTX64.EFI.aosbak`（不存在则跳过）。
- 写 ESP：
  - `\EFI\BOOT\BOOTX64.EFI` ← `shimx64.efi`
  - `\EFI\BOOT\grubx64.efi` ← `grubx64.efi`
  - `\EFI\fedora\grub.cfg` ← live 配置（`set timeout=1`，`search --label AOSISO`）
- 不改动 `\EFI\Microsoft`，不动 BCD。

### 4.5 预检变更

- Secure Boot 仍允许开启（签名链：shim → grub → 已签名 live 内核）。
- 新增：ESP 必须存在且 FAT32；`\EFI\BOOT\BOOTX64.EFI` 若是非本安装留下的文件则备份并记录。
- 新增：临时分区卷标必须为 `AOSISO`，写入 `aos-bootstrap.conf` 时记录 `AOS_TEMP_LABEL='AOSISO'`。

### 4.6 完成后动作

- 调 `fw::set_boot_next()`；成功则 `shutdown /r /t 5`。
- 失败则展示「重启 → F12 → HDD Device 1」，仍允许重启。

## 5. AOS 安装器改动（`installer/src/engine.rs`）

### 5.1 生成并校验 ESP 引导配置

新增：

```rust
fn render_esp_grub_cfg(entries: &[(String, String, String)], boot_uuid: &str, luks_uuid: Option<&str>) -> String
fn write_esp_grub(esp_root: &str, cfg: &str, tx: &Sender<EngineEvent>) -> Result<(), String>
fn validate_boot(tx: &Sender<EngineEvent>, esp_root: &str, luks_uuid: Option<&str>) -> Result<(), String>
```

- `render_esp_grub_cfg` 从已解析的 BLS（内核路径、initrd 路径、options）生成：

```
set timeout=1
set default=0
search --no-floppy --label AOSBOOT --set=root
if [ -z "$root" ]; then search --no-floppy --fs-uuid <boot_uuid> --set=root; fi
set prefix=($root)/grub2
menuentry 'AOS' { linux <kernel> <options>; initrd <initrd> }
```

- 写入两处：`<ESP>/EFI/aos/grub.cfg` 与 `<ESP>/EFI/fedora/grub.cfg`（后者是 shim→grub 的固定前缀）。
- 同时把 `shimx64.efi`/`grubx64.efi` 复制到 `<ESP>/EFI/BOOT/BOOTX64.EFI`、`<ESP>/EFI/BOOT/grubx64.efi`；若原文件存在，先备份为 `.aosbak`。
- 删除 `write_bootuuid()`（`engine.rs:535-540`）与两处调用（`engine.rs:335-336`）。

### 5.2 `patch_bls` 增强（`engine.rs:499-533`）

- 加密时追加 `rd.luks.uuid=<uuid>`（已有）。
- 同一条 `options` 中：删除 `rhgb`；若无 `quiet` 则补；追加 `loglevel=3 plymouth.enable=0 rd.udev.log_level=3`。
- 返回解析出的 `(kernel, initrd, options)`，供 `render_esp_grub_cfg` 使用。

### 5.3 启动项（`engine.rs:376-388`）

- loader 固定为 `\EFI\BOOT\BOOTX64.EFI`（与 Windows 阶段的默认路径一致）。
- `efibootmgr -c -d <disk> -p <esp_part> -L AOS -l '\EFI\BOOT\BOOTX64.EFI'`。
- 解析输出中的 `Boot####`：
  - `efibootmgr --bootorder <num>,<其余>`；
  - `efibootmgr --bootnext <num>`；
  - 两者失败只告警，不中止（与 Omarchy 一致）。
- 并存模式额外安全断言：安装前后 `efibootmgr -v` 中 Windows 项数量不得减少，否则报错。

### 5.4 `validate_boot`（安装末尾、卸载前调用）

任一失败 → `fail(&tx, 3, …)`，不再产出「装完但起不来」的系统：

1. `<ESP>/EFI/BOOT/BOOTX64.EFI` 与 `grubx64.efi` 存在且非空。
2. `<ESP>/EFI/fedora/grub.cfg` 含 `menuentry 'AOS'` 和 `search --no-floppy --label AOSBOOT`。
3. 每个 BLS 条目：`root=UUID=` 指向本次的新 btrfs UUID；加密时 `options` 含 `rd.luks.uuid=<luks-uuid>`。
4. BLS 指向的内核与 initrd 文件在 `/boot` 下真实存在且非空。
5. `<deploy>/etc/aos/owner.conf` 存在且权限 0600；`multi-user.target.wants/aos-firstboot.service` 链接存在。

### 5.5 首启 owner（`os/rootfs/usr/libexec/aos/aos-firstboot`）

- 成功应用 owner.conf 后 `rm -f /etc/aos/owner.conf`，并写 `firstboot.done`。
- 读取顺序保持 `/boot/aos-install.conf` → `/boot/efi/aos-install.conf` → `/etc/aos/owner.conf`。
- 失败时保留 owner.conf 并记录 `/var/log/aos-firstboot.log`，不阻塞登录（保持现状）。

### 5.6 清理服务

- 卷标常量改为 `AOSISO`（`write_cleanup`、`/etc/aos/installer-cleanup.conf`）。
- 删除临时 UEFI 项时按 ESP PARTUUID + `\EFI\BOOT\BOOTX64.EFI` 双条件匹配，避免误删 Windows。
- 清理完成后把 `\EFI\BOOT\BOOTX64.EFI` 恢复为 `.aosbak`（若无则保留 AOS 的，因为此时它就是正式引导器）。

## 6. 引导路径最终形态

| 阶段 | ESP `\EFI\BOOT\BOOTX64.EFI` | 配置 | 谁启动它 |
|---|---|---|---|
| 准备完成 | 签名 shim | `\EFI\fedora\grub.cfg` = live（label AOSISO） | NVRAM "AOS Installer" / BootNext；或 F12 → HDD Device 1 |
| 安装完成 | 签名 shim | `\EFI\fedora\grub.cfg` = AOS 正式菜单（label AOSBOOT） | NVRAM "AOS" + BootNext |
| 首启清理后 | 不变 | 不变 | 固件默认 / F12 → HDD Device 1 |

Windows 保持 `Windows Boot Manager` 原样；F12 里仍可选它。

## 7. 验证

### 7.1 编译

- `cargo check -p aos-installer`、`cargo check -p aos-installer-gui`。
- `cargo check --target x86_64-pc-windows-gnu -p aos-install-writer`（fw.rs 需 `Win32_System_Environment` feature）。
- `cargo clippy` 无新增 warning。

### 7.2 QEMU（OVMF）

1. 造盘：ESP(512M，含 Windows 假 bootmgfw) + Windows 数据分区 + 24 GiB 空闲 + 5 GiB FAT32 `AOSISO`。
2. 运行改造后的 writer 逻辑（等价脚本）写 ESP 默认路径 + NVRAM BootNext。
3. 重启进入 live 安装器 → 并存安装完成。
4. 重启后断言：
   - `/boot/loader/entries/*.conf` 均含 `rd.luks.uuid=` 与 `quiet loglevel=3`；
   - ESP `\EFI\BOOT\BOOTX64.EFI` 存在，`\EFI\fedora\grub.cfg` 含 `menuentry 'AOS'`；
   - 能自动解锁（只弹一次口令）并登录；
   - `/etc/aos/owner.conf` 已删除，用户为安装时输入的用户名；
   - `AOSISO` 分区已删除、根分区已扩容。

### 7.3 实机（华为 MateBook）

1. 用新 EXE 准备 → 重启，验证能自动进入 live（BootNext 生效）。
2. 若未进入：F12 → `HDD Device 1`，验证默认路径兜底生效。
3. 安装完成重启，验证不再出现 `no such device`、不再需要手动 `cryptsetup`。
4. `efibootmgr -v` 确认 AOS 项指向 `\EFI\BOOT\BOOTX64.EFI`；Windows 项仍在。

## 8. 风险与回退

| 风险 | 处理 |
|---|---|
| ESP 空间不足（默认路径副本约 10 MB） | 预检剩余空间 < 32 MB 时报错，提示清理；备份后可回退 |
| 覆盖其它系统的 `\EFI\BOOT\BOOTX64.EFI` | 先备份 `.aosbak`；清理阶段按记录恢复 |
| 固件拒绝 NVRAM 写入 | 只告警；F12 → HDD Device 1 兜底；不阻断安装 |
| 真实 Fedora 的 `\EFI\fedora` 冲突 | 发现该目录有非本次文件时改用 `\EFI\aos` 并在 NVRAM 项直接指向它（shim 同目录） |
| 关闭快速启动缺失 | 预检提示；`mountvol` 失败给出明确指引 |
| owner.conf 首启失败 | 保留文件 + 日志，不阻塞桌面；下次启动重试 |

## 9. 发布

- 重建 `aos-1.1.iso`（含新 engine.rs）与 `aos-install-full.exe`。
- 更新 `docs/install.md` 的「Windows 免 U 盘安装」：关闭快速启动、重启可能需 F12 选 HDD Device 1、不再提 BCD。
- 上传 ISO/EXE/SHA256 到 `root@39.105.218.239:/var/www/daoyi` 并线上校验。

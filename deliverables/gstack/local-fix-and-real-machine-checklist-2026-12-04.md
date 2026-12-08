# 本地修复与真机验证清单（2026-12-04）

## 0. 一句话结论

本地能修的都修完并通过测试了。**真机"安装到一半黑屏"的最可能根因不是安装失败，而是装进去的正式系统镜像用了 7.3.5 内核**（ADL-P 面板 i915 时序失配黑屏，源码里有明确事故记录）。修复（内核锁定 7.3.4 + 固件）一直只在工作区、没进版本库，所以构建机/干净检出拿到的是旧码。

---

## 1. 本地已完成（已在 macOS 验证）

| # | 文件 | 改动 | 验证 |
|---|------|------|------|
| 1 | `installer/core/src/grub.rs` | 新增 `RESCUE_CFG_REL`、`rescue_cfg()`（safe-graphics + text 两条），`boot_menu_cfg()` 末尾 `source` rescue 文件；2 个新单测 | ✅ |
| 2 | `installer/setup/src/engine.rs` | `step_bootloader()` 调 `write_rescue_cfg()`，从 BLS 条目生成 rescue cfg | ✅ |
| 3 | `installer/core/src/verify.rs` | 主菜单断言要求 source rescue；新增 `rescue-menu` 断言；修 P1：遍历全部 BLS 条目（原来只查第一条）；fixture + 2 新测试 | ✅ |
| 4 | `build/build-installer.sh` | P0 preflight：`base.list` 无 `intel-gpu-firmware` 就拒绝出包 | ✅ |
| 5 | `installer/core/src/cidata.rs`（新增）+ `lib.rs` | 卷标 cidata 的 `aos-unattend.json` 无人值守配置解析；拼错字段/缺 disk 直接报错，不静默退向导 | ✅ |
| 6 | `installer/setup/src/main.rs` | 无人值守优先级 cidata > cmdline；挂 `/dev/disk/by-label/{cidata,CIDATA}` 读配置，读完 umount | ✅ |
| 7 | `installer/setup/src/probe.rs` + `engine.rs` | `stage_device_strict()` 枚举全部 AOSSTAGE：多个就列出并拒绝；`discover()` 不再静默选错分区 | ✅ |

- `cargo test --workspace`：**106 项全过**（51+32+23）。
- `cargo build --workspace --release`：**成功**。

### 无需改代码的部分
- `install_boot_vars` 写标准 UEFI `Boot####` 变量、不碰 BCD，做法正确。华为固件忽略 BootNext 是硬件限制，编排层已把 NVRAM 写入失败降级为非致命，fallback `\EFI\BOOT\BOOTX64.EFI` 是硬保证。

---

## 2. 基于华为官方资料的三个坑（已核对）

1. **BIOS 只认 `EFI\Boot\bootx64.efi`**，且必须先关 Secure Boot（F2 → Security → Disable）。→ 我们写 fallback 的路径正确。
2. **启动项"只本次有效"**：华为企业文档明确 Boot From File 只本次启动有效，永久生效必须在固件里 `Boot Maintenance Manager → Boot Options → Add Boot Option → 选 grub.efi → 命名 → F10 → Change Boot Order 置顶 → F10`。→ 解释了为什么 `bcdedit /bootsequence` 一次性引导一直无效。
3. **强制重启概率性启动失败**（华为云文档），需把 grub 固化到 fallback 路径。→ 验证阶段尽量用"完全关机→手动开机"，别用 `shutdown /r`。

---

## 3. 下一步：构建机（<builder-host>）

> 本地 macOS 无法构建 Fedora bootc 镜像，这步必须在构建机做。

```bash
# 1) 同步修复后的工作区（含未提交的 base.list / Containerfile 内核锁定）
cd ~/aos && rsync -az --exclude '.git/' <本地>/ .

# 2) 确认固件修复与内核锁定都在
grep intel-gpu-firmware os/packages/base.list
grep KERNEL_PIN os/Containerfile

# 3) 重建正式系统镜像与安装载荷（需要 rootful podman）
sudo ./build/build-root-image.sh
sudo ./build/build-installer.sh
# build-installer.sh 已有防呆：base.list 缺固件会直接拒绝出包

# 4) 核对载荷内核必须是 7.3.4（不是 7.3.5）
cat build/output/installer/images/payload.json   # "kernel": "7.3.4..."
```

---

## 4. 下一步：真机（<windows-host>）一次性验证与取证

### 4.1 先定性当前黑屏（回 Windows 读三样）
长按电源强制关机 → 开机连按 F12 → 选 **Windows Boot Manager**（固件默认项现在是 GRUB，必须手动选）。回来后执行：

- **A. 分区表**：磁盘 0 是否有 `AOSBOOT` / `AOSROOT` 分区？
  - 有 → 安装其实成功了，黑屏是正式系统内核/固件问题（最可能）。
  - 无 → setup 中途失败，需读日志。
- **B. ext4 挂载次数**：读 AOSSTAGE 超级块 `s_mnt_count`（偏移 +0x14）与 `s_mtime`（+0x2C）。
  - >1 → 内核这次真的挂载过暂存根，setup 跑过。
  - =1（构建值）→ 内核没起来，问题在更前面。
- **C. 诊断日志**：AOSBOOT 分区里 setup 的持久化日志 / `\EFI\` 下诊断，找 `INSTALL_FAILED` 或成功记录。

### 4.2 用修复后的镜像重装
1. 把构建机新出的 ISO / `aos-install-new.exe` + staging 产物传到 Windows。
2. `aos-install-new.exe --cli --disk 0 --yes` 写盘（NVRAM 报错可忽略）。
3. 把 `grubx64.efi` 设为固件默认，或按 4.3 固化启动项。
4. 开机进 GRUB → 自动跑 setup → 装完重启 → **验证进的是正式系统而非安装器**。

### 4.2b 推荐：改用 cidata 卷注入无人值守配置（对标 Omarchy，不再依赖 GRUB 传参）
华为固件上 `aos.*` 内核参数 / GRUB cfg 极易丢失，导致 setup 退回交互向导、表现为"装到一半黑屏"。新代码支持从卷标 cidata 的卷读取配置，优先级高于 cmdline：

准备一个 U 盘/第二分区，FAT32 格式化并打卷标 `cidata`（FAT32 里会是 `CIDATA`，代码两种都认），根目录放 `aos-unattend.json`：

```json
{
  "disk": "/dev/nvme0n1",
  "user": "aos",
  "password": "aos",
  "enc": "none",
  "hostname": "aos",
  "net": "wifi",
  "wifi_ssid": "803",
  "wifi_pass": "<密码>",
  "ssh": "1",
  "timezone": "Asia/Shanghai"
}
```

- 字段拼错 / 缺 `disk` → setup 直接 `INSTALL_FAILED`（退出码 2），**不会**静默退回向导。
- 目标盘务必先 `lsblk` 确认；写错盘不可撤销。
- 不接 cidata 时行为与旧版一致（回退 `aos.*` cmdline → GUI/TUI）。

### 4.3 华为固件固化启动项（推荐，解决 BootNext 无效）
开机按 F2/F12 → Boot Maintenance Manager → Boot Options → Add Boot Option → 选 `\EFI\BOOT\BOOTX64.EFI`（或 grub.efi）→ 命名 AOS → F10 保存 → Change Boot Order 置顶 → F10 保存。

### 4.4 验收标准
- [ ] SSH 可用（用户 aos / aos）
- [ ] Wi-Fi `803` 自动连上
- [ ] 桌面正常显示（不黑屏、i915 生效、非 simpledrm）
- [ ] `uname -r` = 7.3.4-200.fc44.x86_64
- [ ] GRUB 菜单有两条 `AOS rescue:` 兜底项
- [ ] 内核命令行无 `nomodeset`

---

## 5. 若仍黑屏的两个独立方向（别和安装链路混为一谈）

- **known-issues #8**：ADL-P DSI `flip_done` 超时 / pipe state mismatch，与缺固件（DMC/GuC wedged）是两个问题；此时用 GRUB 的 `AOS rescue: safe graphics` 兜底，或 `rpm-ostree rollback`。
- **BIOS 兼容性**：华为社区有 MateBook 休眠黑屏需升级 BIOS 的案例；若确认为重启阶段掉电，检查/升级 BIOS。

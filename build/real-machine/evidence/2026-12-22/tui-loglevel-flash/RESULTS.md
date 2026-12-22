# 内核 printk 压制版 TUI rootfs 真机写盘 — 2026-12-22

## 结论

第三轮拍屏反馈的两行内核 printk（i915 `drm_WARN_ON ... greatest stack depth` + `pci ... deferred probe pending: snd_hda_intel`）修复版已写回真机：**写盘与独立读回全绿**。真机 `/boot/aos-strict-rootfs/usr/lib/systemd/system/aos-tui@.service` 已含 `ExecStartPre=/bin/sh -c 'echo 3 > /proc/sys/kernel/printk || true'`，`BootNext=0002` 一次性。**屏幕效果仍待用户重启拍屏确认，不得写成 PASS。**

## 写盘事实（独立读回）

| 项 | 结果 |
|---|---|
| tar SHA | `310ccee…`（构建机与真机 staging 一致），清单 16/16 自校通过 |
| 写盘脚本 | `57dee850…`（本地与真机一致），门卫 `AOS_REALMACHINE_FLASH_CONFIRM=YES` |
| rootfs 切换 | 原子切换完成；旧版备份 `/boot/aos-strict-rootfs.pre-tui-loglevel`；`.pre-tui` / `.pre-tui-display` 保留 |
| aos-tui | `1abaa60a…`（二进制未变，显示修复版） |
| TUI unit | `ExecStartPre=/bin/sh -c 'echo 3 > /proc/sys/kernel/printk \|\| true'`（压 console 输出；dmesg 环形缓冲区不受影响） |
| 引导 | `BootNext=0002`；`BootCurrent=0004`；`BootOrder=0004,0001,0003,2001,2002,2003,0000` 未动 |
| ESP 未动 | 内核 `22a7f35e…`、initrd-v3 `5223bef1…`、sd-boot `75a4ddfa…`、BLS 未改 |
| 重启 | **未自动重启** |

原始输出：`REALMACHINE-READBACK.raw`（91 行，含完整 flash log + 独立 readback）。

## 本次操作中的环境发现（旧栈，非严格链问题）

- 用户重启回旧栈后，SSH 一度看不到 `/boot/aos-strict-rootfs`：`/boot` 显示为 p8 btrfs 只读子卷，p7（AOSBOOT ext4）未挂载。查证：旧栈 fstab 有 p7→/boot，initramfs 阶段挂载过（journal 13:27:56），ostree switch-root 后部署根 `/boot` 是 p8 子卷，p7 挂载未带过来。
- 手动 `mount /dev/nvme0n1p7 /boot` 后 strict rootfs 与三级备份全部可见；`/boot/efi` 一度显示空目录（挂载点被 p7 上的空目录遮住），`mount -t vfat /dev/nvme0n1p1 /boot/efi` 重挂后文件全出现（`fsck.vfat` 证实 p1 有 279 个文件）。
- **结论**：ESP 与 rootfs 数据完好；严格链下次启动由 initrd 按 `root=/dev/nvme0n1p7 aosroot=aos-strict-rootfs` 自行挂载，不依赖旧栈挂载点。

## 边界

- 写盘正确 ≠ 屏幕效果已验：console_loglevel=3 是否让两行内核日志消失，需用户重启拍屏确认。
- Wi-Fi 关联/DHCP 数据面仍待严格链运行时现场确认，不得写成 PASS。
- console_loglevel=3 保留 KERN_ERR(0–3) 显示（有意），只压 KERN_WARNING(4) 及更低优先级；dmesg 事后可读。

## 回退

用户重启回旧栈后：

```sh
sudo rm -rf /boot/aos-strict-rootfs
sudo mv /boot/aos-strict-rootfs.pre-tui-loglevel /boot/aos-strict-rootfs
sudo efibootmgr -n 0004
```

更早版本：`.pre-tui-display`（显示修复版）、`.pre-tui`（原始 L3 验证版）。

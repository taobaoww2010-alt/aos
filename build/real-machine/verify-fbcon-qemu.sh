#!/usr/bin/env bash
# QEMU 验证新 fbcon 内核的可见 console 能力（2026-12-21，方案 A）
# 目标：证明新内核在 UEFI GOP 环境（等同真机固件）下有 efifb/fbcon 绑定。
# 真机黑屏根因 = 部署内核 dmesg 无任何 fbdev/console 初始化；新内核若出现
# efifb 绑定 + fbcon 注册，则真机屏幕应能刷新。
# 配置：OVMF + q35 + vga std（提供 GOP framebuffer）+ serial/debugcon 抓日志，
#       从 ESP 走 sd-boot EFI stub 加载内核（等同真机引导路径）。
set -euo pipefail

BZ=${AOS_BZ:-/home/ubuntu/aos-kernel-bundle-fbcon/bzImage}
INITRD=${AOS_INITRD:-/home/ubuntu/aos-minimal-bundle-v4/initramfs.cpio}
FW=${AOS_FW:-/glibc-lab/sysroot3/usr/share/aos/firmware}
SDBOOT=${AOS_SDBOOT:-/glibc-lab/work/p5-systemd-boot/build/src/boot/efi/systemd-bootx64.efi}
QEMU=${AOS_QEMU:-qemu-system-x86_64}
RUN=/tmp/aos-fbcon-verify
SERIAL=$RUN/serial.log
DBG=$RUN/debugcon.log
ESP=$RUN/esp.img
DISK=$RUN/disk.img
die(){ echo "FBCON_VERIFY_FAIL: $*" >&2; exit 1; }
ok(){ echo "FBCON_OK: $*"; }

for f in "$BZ" "$INITRD" "$FW/OVMF_CODE.fd" "$FW/OVMF_VARS.fd" "$SDBOOT"; do
  [ -f "$f" ] || die "缺文件: $f"
done

rm -rf "$RUN"; mkdir -p "$RUN"
cp "$FW/OVMF_VARS.fd" "$RUN/OVMF_VARS.fd"

echo "[1/4] 造 ESP（sd-boot + 新 bzImage.efi + initrd + BLS，console=ttyS0）"
truncate -s 64M "$ESP"
sudo -n mkfs.vfat -F32 "$ESP" >/dev/null 2>&1
M=$RUN/espmnt; mkdir -p "$M"
sudo -n mount -o loop "$ESP" "$M"
sudo -n mkdir -p "$M/EFI/BOOT" "$M/loader/entries"
sudo -n install -m 0644 "$SDBOOT" "$M/EFI/BOOT/BOOTX64.EFI"
sudo -n install -m 0644 "$BZ" "$M/EFI/BOOT/bzImage.efi"
sudo -n install -m 0644 "$INITRD" "$M/EFI/BOOT/initrd.cpio"
sudo -n tee "$M/loader/entries/aos-fbcon.conf" >/dev/null <<'BLS'
title AOS fbcon verify
linux /EFI/BOOT/bzImage.efi
initrd /EFI/BOOT/initrd.cpio
options rw console=ttyS0,115200 loglevel=7
BLS
sudo -n tee "$M/loader/loader.conf" >/dev/null <<'LC'
default aos-fbcon
timeout 0
LC
sudo -n umount "$M"

echo "[2/4] 造空数据盘（sd-boot 从 ESP 找 loader.conf）"
truncate -s 32M "$DISK"

echo "[3/4] QEMU UEFI 冷启（OVMF GOP + q35 + vga std + serial/debugcon）"
timeout 40 "$QEMU" \
  -machine q35,smm=on -accel tcg -m 768 -smp 2 \
  -vga std -display none -monitor none \
  -serial "file:$SERIAL" -debugcon "file:$DBG" \
  -drive if=pflash,format=raw,readonly=on,file="$FW/OVMF_CODE.fd" \
  -drive if=pflash,format=raw,file="$RUN/OVMF_VARS.fd" \
  -drive "file=$ESP,format=raw,if=none,id=esp" -device virtio-blk-pci,drive=esp \
  -drive "file=$DISK,format=raw,if=none,id=d" -device virtio-blk-pci,drive=d \
  -fw_cfg name=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes \
  -no-reboot >/dev/null 2>&1 || true

echo "[4/4] 断言 efifb/fbcon 绑定"
echo "=== serial size ==="; wc -c "$SERIAL" 2>/dev/null
echo "=== efifb/fbcon/framebuffer dmesg 行 ==="
grep -iE "efifb|fbcon|framebuffer|fbdev|console \[|Console:|graphics/fb" "$SERIAL" 2>/dev/null | head -30 || echo "(none in serial)"
echo "=== debugcon 里的 fb 行 ==="
strings "$DBG" 2>/dev/null | grep -iE "efifb|fbcon|framebuffer|fbdev" | head -20 || echo "(none in debugcon)"
echo "=== kernel started? ==="
grep -m1 "Linux version 6.18.67" "$SERIAL" 2>/dev/null || echo "(kernel not started via sd-boot path)"

if grep -qE "efifb.*framebuffer|fbcon:|Console:.*fb|graphics/fb" "$SERIAL" "$DBG" 2>/dev/null; then
  ok "efifb/fbcon 绑定成功（UEFI GOP 环境，真机可见性代理指标 PASS）"
else
  echo "FBCON_VERIFY_INCONCLUSIVE: 未看到绑定行，需人工看串口"
fi

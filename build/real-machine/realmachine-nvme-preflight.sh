#!/usr/bin/env bash
# 真机方案A预演（2026-12-21，最终成功版）：用 QEMU NVMe 设备模拟真机磁盘，
# 验证独立 initramfs（nvme 白名单）能从 /dev/nvme0n1pN 的 ext4 rootfs
# UEFI 冷启到 Agent L3_GUEST_VERIFY_OK。零真机风险，纯构建机执行。
#
# 关键：真机盘是 NVMe（nvme0n1p7），不是 QEMU 默认的 virtio-blk（vda）。
# 共用 initramfs 的 /init 只认 root=/dev/vda*，本预演用一份独立 patch 过的
# initramfs（白名单加 root=/dev/nvme0n1p*，不动共用基线）。
#
# 踩坑记录（已在最终版修正）：
#   1. 整盘 ext4 → 设备是 /dev/nvme0n1 无 p1 → 用 sfdisk 建 GPT 分区，rootfs 放 p1
#   2. mkfs.ext4 -E offset 算错 block count → bad geometry → 改用 losetup -P 分区扫描
#   3. 白名单初版硬编码 p7/p8 → QEMU 用 p1 不匹配 → 改通配符 nvme0n1p*
set -euo pipefail

D3=${AOS_D3_WORK:-/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab/work/p8-formal-d3-ovmf-20261218-1005}
CODE=$D3/edk2/Build/OvmfX64/RELEASE_GCC/FV/OVMF_CODE.fd
VARS=$D3/fw/OVMF_VARS.fd
SDBOOT=${AOS_SDBOOT:-/glibc-lab/work/p5-systemd-boot/build/src/boot/efi/systemd-bootx64.efi}
BUNDLE=${AOS_BUNDLE:-/home/ubuntu/aos-minimal-bundle-v4}
INITRD=${AOS_INITRD:-/tmp/aos-realmachine-initrd.cpio}   # 独立 patch 版，非共用基线
ROOTFS=${AOS_ROOTFS:-/tmp/aos-realmachine-l3-rootfs}     # 从已验证 slot-a.ext4 重建
RUN=${AOS_RUN:-/tmp/aos-realmachine-nvme-probe}
QEMU=${AOS_QEMU:-qemu-system-x86_64}
BOOT_TIMEOUT=${AOS_BOOT_TIMEOUT:-80}

die(){ echo "RM_NVME_FAIL: $*" >&2; exit 1; }
ok(){ echo "RM_NVME_OK: $*"; }

for f in "$CODE" "$VARS" "$SDBOOT" "$BUNDLE/bzImage" "$INITRD" "$ROOTFS/SHA256SUMS"; do
    [ -f "$f" ] || die "缺前置: $f"
done
rm -rf "$RUN"; mkdir -p "$RUN"

echo "[1/5] 造 GPT NVMe 镜像（rootfs 放 p1，用 losetup -P 分区扫描）"
DISK=$RUN/nvme-root.img
truncate -s 512M "$DISK"
sudo -n sfdisk "$DISK" >/dev/null 2>&1 <<'EOF'
label: gpt
start=2048, size=1024000, type=L
EOF
LOOP=$(sudo -n losetup -f)
sudo -n losetup -P "$LOOP" "$DISK"
sudo -n mkfs.ext4 -q -F "${LOOP}p1"
sudo -n mount "${LOOP}p1" "$RUN/mnt"
sudo -n cp -a "$ROOTFS"/. "$RUN/mnt"/
sync
[ -x "$RUN/mnt/sbin/init" ] || die "rootfs 缺 /sbin/init"
sudo -n umount "$RUN/mnt"
sudo -n losetup -d "$LOOP"
ok "GPT NVMe 镜像就绪（p1 ext4 rootfs, /sbin/init 在）"

echo "[2/5] 造 ESP（FAT: sd-boot + bzImage.efi + 独立 initrd + BLS）"
ESP=$RUN/esp.img
truncate -s 64M "$ESP"
mkfs.fat -F16 "$ESP" >/dev/null 2>&1
ESPM=$RUN/espmnt; mkdir -p "$ESPM"
sudo -n mount -o loop "$ESP" "$ESPM"
sudo -n mkdir -p "$ESPM/EFI/BOOT" "$ESPM/loader/entries"
sudo -n install -m 0644 "$SDBOOT" "$ESPM/EFI/BOOT/BOOTX64.EFI"
sudo -n install -m 0644 "$BUNDLE/bzImage" "$ESPM/bzImage.efi"
sudo -n install -m 0644 "$INITRD" "$ESPM/initrd-nvme.cpio"
sudo -n tee "$ESPM/loader/loader.conf" >/dev/null <<'EOF'
default aos-nvme.conf
timeout 0
EOF
sudo -n tee "$ESPM/loader/entries/aos-nvme.conf" >/dev/null <<'EOF'
title AOS Strict (NVMe preflight)
version 1
linux /bzImage.efi
initrd /initrd-nvme.cpio
options rw root=/dev/nvme0n1p1 console=ttyS0
EOF
sudo -n umount "$ESPM"
ok "ESP 就绪"

echo "[3/5] 造 OVMF VARS 副本"
cp "$VARS" "$RUN/OVMF_VARS.fd"

echo "[4/5] QEMU UEFI 冷启（nvme 设备，非 vda）"
SERIAL=$RUN/serial.log
timeout "$BOOT_TIMEOUT" "$QEMU" \
    -m 768 -smp 2 -nographic -serial file:"$SERIAL" \
    -drive if=pflash,format=raw,readonly=on,file="$CODE" \
    -drive if=pflash,format=raw,file="$RUN/OVMF_VARS.fd" \
    -drive file="$ESP",format=raw,if=none,id=esp -device virtio-blk-pci,drive=esp \
    -drive file="$DISK",format=raw,if=none,id=nvm -device nvme,drive=nvm,serial=aosstrict \
    -fw_cfg name=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes \
    -machine q35,smm=on >/dev/null 2>&1 || true
ok "QEMU 冷启完成"

echo "[5/5] 断言"
[ -f "$SERIAL" ] || die "无串口日志"
grep -q 'AOS_MINIMAL_IDENTITY_BEGIN' "$SERIAL" || die "无内核启动标识"
grep -q 'root=/dev/nvme0n1p1' "$SERIAL" || die "cmdline 未走 NVMe"
grep -q 'EXT4-fs (nvme0n1p1): mounted filesystem' "$SERIAL" || die "NVMe ext4 未挂载"
grep -q 'AOS_DISK_MOUNT_FAILED' "$SERIAL" && die "NVMe 挂载失败"
grep -q 'L3_GUEST_VERIFY_OK' "$SERIAL" || die "无 L3_GUEST_VERIFY_OK"
ok "场景通过：独立 initramfs 从 /dev/nvme0n1p1 挂载 rootfs → L3_GUEST_VERIFY_OK"
echo "RM_NVME_OK: RESULTS=$SERIAL"

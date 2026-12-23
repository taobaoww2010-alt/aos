#!/usr/bin/env bash
# 真机精确形态预演（2026-12-21）：把 4b660fd 的 NVMe 预演从「p1 分区根」
# 升级为真机将采用的「p7 分区 + 子目录 aos-strict-rootfs」形态，零真机风险。
#
# 为什么需要这一步：
#   - 4b660fd 只证明 initrd 能从 /dev/nvme0n1p1 的 ext4 **根** mount rootfs
#   - 真机方案是把 rootfs 放到 /boot(nvme0n1p7) 的 **子目录** /aos-strict-rootfs/
#     （真机无空闲分区，/boot 有 766M 空闲），BLS 用 root=/dev/nvme0n1p7
#     aosroot=aos-strict-rootfs
#   - initrd /init 的 aosroot= 子目录分支此前从未实测
#
# 复刻真机关键参数：NVMe 设备 + 分区号 p7 + 子目录 aosroot + sd-boot(BLS) + 冷启。
# 引导器/NVRAM 启动项层由 S6 + d3-uefi-coldboot 门覆盖，这里只证内核→initrd→rootfs 链。
set -euo pipefail

D3=${AOS_D3_WORK:-/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab/work/p8-formal-d3-ovmf-20261218-1005}
CODE=$D3/edk2/Build/OvmfX64/RELEASE_GCC/FV/OVMF_CODE.fd
VARS=$D3/fw/OVMF_VARS.fd
SDBOOT=${AOS_SDBOOT:-/glibc-lab/work/p5-systemd-boot/build/src/boot/efi/systemd-bootx64.efi}
BUNDLE=${AOS_BUNDLE:-/home/ubuntu/aos-minimal-bundle-v4}
INITRD=${AOS_INITRD:-/tmp/aos-realmachine-initrd.cpio}
ROOTFS=${AOS_ROOTFS:-/tmp/aos-realmachine-l3-rootfs}
RUN=${AOS_RUN:-/tmp/aos-realmachine-p7-subdir-probe}
QEMU=${AOS_QEMU:-qemu-system-x86_64}
BOOT_TIMEOUT=${AOS_BOOT_TIMEOUT:-90}
SUBDIR=${AOS_SUBDIR:-aos-strict-rootfs}   # 与真机 /boot/aos-strict-rootfs 一致
PARTNUM=${AOS_PARTNUM:-7}                   # 与真机 nvme0n1p7 一致

die(){ echo "P7SUB_FAIL: $*" >&2; exit 1; }
ok(){ echo "P7SUB_OK: $*"; }

for f in "$CODE" "$VARS" "$SDBOOT" "$BUNDLE/bzImage" "$INITRD" "$ROOTFS/SHA256SUMS"; do
    [ -f "$f" ] || die "缺前置: $f"
done
rm -rf "$RUN"; mkdir -p "$RUN"

echo "[1/5] 造 GPT NVMe 镜像：rootfs 放 p$PARTNUM 的 /$SUBDIR/ 子目录（复刻真机）"
DISK=$RUN/nvme-root.img
truncate -s 700M "$DISK"
# p1..p6 小占位，p$PARTNUM 放大分区——保证设备名是 nvme0n1p7
sudo -n sfdisk "$DISK" >/dev/null 2>&1 <<EOF
label: gpt
size=2M, type=L
size=2M, type=L
size=2M, type=L
size=2M, type=L
size=2M, type=L
size=2M, type=L
size=640M, type=L
EOF
LOOP=$(sudo -n losetup -f)
sudo -n losetup -P "$LOOP" "$DISK"
PARTP="${LOOP}p${PARTNUM}"
[ -b "$PARTP" ] || die "分区设备不存在: $PARTP"
sudo -n mkfs.ext4 -q -F "$PARTP"
mkdir -p "$RUN/mnt"
sudo -n mount "$PARTP" "$RUN/mnt"
sudo -n mkdir -p "$RUN/mnt/$SUBDIR"
sudo -n cp -a "$ROOTFS"/. "$RUN/mnt/$SUBDIR"/
sync
[ -x "$RUN/mnt/$SUBDIR/sbin/init" ] || die "子目录 rootfs 缺 /sbin/init"
sudo -n umount "$RUN/mnt"
sudo -n losetup -d "$LOOP"
ok "GPT NVMe 镜像就绪：p$PARTNUM ext4 + /$SUBDIR/ 子目录含 /sbin/init"

echo "[2/5] 造 ESP（sd-boot + bzImage.efi + 独立 initrd + BLS 指向 p$PARTNUM 子目录）"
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
sudo -n tee "$ESPM/loader/entries/aos-nvme.conf" >/dev/null <<EOF
title AOS Strict (NVMe p$PARTNUM subdir)
version 1
linux /bzImage.efi
initrd /initrd-nvme.cpio
options rw root=/dev/nvme0n1p$PARTNUM aosroot=$SUBDIR console=ttyS0
EOF
sudo -n umount "$ESPM"
ok "ESP 就绪：BLS options root=/dev/nvme0n1p$PARTNUM aosroot=$SUBDIR"

echo "[3/5] 造 OVMF VARS 副本"
cp "$VARS" "$RUN/OVMF_VARS.fd"

echo "[4/5] QEMU UEFI 冷启（nvme 设备，分区 p$PARTNUM）"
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

echo "[5/5] 断言（真机精确形态）"
[ -f "$SERIAL" ] || die "无串口日志"
grep -q 'AOS_MINIMAL_IDENTITY_BEGIN' "$SERIAL" || die "无内核启动标识"
grep -q "root=/dev/nvme0n1p$PARTNUM" "$SERIAL" || die "cmdline 未走 nvme0n1p$PARTNUM"
grep -q "aosroot=$SUBDIR" "$SERIAL" || die "cmdline 无 aosroot 子目录参数"
grep -q "EXT4-fs (nvme0n1p$PARTNUM): mounted filesystem" "$SERIAL" || die "nvme0n1p$PARTNUM ext4 未挂载"
grep -q 'AOS_DISK_MOUNT_FAILED' "$SERIAL" && die "ext4 挂载失败"
grep -q 'AOS_DISK_INIT_MISSING' "$SERIAL" && die "子目录 /sbin/init 缺失"
grep -q 'L3_GUEST_VERIFY_OK' "$SERIAL" || die "无 L3_GUEST_VERIFY_OK"
ok "真机精确形态通过：nvme0n1p$PARTNUM → /$SUBDIR/ → switch_root → L3_GUEST_VERIFY_OK"
echo "P7SUB_OK: RESULTS=$SERIAL"

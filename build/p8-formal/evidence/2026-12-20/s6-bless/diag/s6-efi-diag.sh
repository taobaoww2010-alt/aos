#!/usr/bin/env bash
# 一次性诊断：在 S6 bless 探针的 rootfs 镜像里注入 EFI 变量诊断，跑一轮 QEMU 读串口。
set -euo pipefail
D3_WORK=${AOS_D3_WORK:-/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab/work/p8-formal-d3-ovmf-20261218-1005}
CODE=$D3_WORK/edk2/Build/OvmfX64/RELEASE_GCC/FV/OVMF_CODE.fd
VARS=$D3_WORK/fw/OVMF_VARS.fd
QEMU=${AOS_QEMU:-qemu-system-x86_64}
RUN=${AOS_S6_BLESS_RUN:-/tmp/aos-s6-bless-probe}
DIAGDIR=${AOS_DIAG_DIR:-/home/ubuntu/aos-p8/build/p8-formal/diag}
DISK=$RUN/aos-s6-bless.raw
ESP=$RUN/esp.img
SERIAL=$RUN/serial-diag.log

die() { echo "S6_EFI_DIAG_FAIL: $*" >&2; exit 1; }
[ -f "$DISK" ] || die "缺 $DISK，先跑 s6-bless-probe.sh"
[ -f "$ESP" ]  || die "缺 $ESP"

# 用一份诊断专用磁盘副本，避免污染探针原盘
DDISK=$RUN/aos-s6-diag.raw
cp "$DISK" "$DDISK"
MNT=$RUN/diagmnt
sudo -n mkdir -p "$MNT"; sudo -n mount -o loop,rw "$DDISK" "$MNT"
sudo -n install -m 0755 "$DIAGDIR/aos-efi-diag.sh" "$MNT/usr/bin/aos-efi-diag.sh"
sudo -n install -m 0644 "$DIAGDIR/aos-efi-diag.service" "$MNT/usr/lib/systemd/system/aos-efi-diag.service"
sudo -n ln -sf /usr/lib/systemd/system/aos-efi-diag.service \
    "$MNT/etc/systemd/system/multi-user.target.wants/aos-efi-diag.service"
sudo -n bash -c 'cd "$0" && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum | sed "s|  \./|  |" > SHA256SUMS.new && mv SHA256SUMS.new SHA256SUMS' "$MNT"
sudo -n umount "$MNT"

# ESP 复用（当前 aos-b+2-1.conf），再 cp vars
cp "$VARS" "$RUN/OVMF_VARS-diag.fd"
: > "$SERIAL"
set +e
timeout "${AOS_BOOT_TIMEOUT:-120}" "$QEMU" \
    -machine q35,smm=on -accel tcg -m 1024 -display none \
    -serial "file:$SERIAL" \
    -fw_cfg name=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes \
    -drive "if=pflash,unit=0,format=raw,readonly=on,file=$CODE" \
    -drive "if=pflash,unit=1,format=raw,file=$RUN/OVMF_VARS-diag.fd" \
    -drive "file=$ESP,format=raw,if=ide" \
    -drive "file=$DDISK,format=raw,if=virtio,snapshot=on" \
    -nic none > "$RUN/qemu-diag.out" 2>&1
RC=$?
set -e
echo "QEMU rc=$RC"
grep -A40 'AOS_EFI_DIAG_BEGIN' "$SERIAL" | head -60

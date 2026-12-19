#!/usr/bin/env bash
# S6 阶段一可行性探针：systemd-boot 替代 UEFI Shell + startup.nsh，
# 从 ESP 加载 bzImage.efi（内核 EFI stub）并传 root=/dev/vda，一路引导到 Agent。
# 磁盘复用 fullchain 的 aos-l3.raw（单 ext4，root=/dev/vda），不改布局、不动 bundle。
# 仅在构建机执行，QEMU -snapshot，不写基础镜像。
set -euo pipefail

D3_WORK=${AOS_D3_WORK:-/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab/work/p8-formal-d3-ovmf-20261218-1005}
EDK2_BUILD=$D3_WORK/edk2/Build/OvmfX64/RELEASE_GCC/FV
CODE=$EDK2_BUILD/OVMF_CODE.fd
VARS=$D3_WORK/fw/OVMF_VARS.fd
BUNDLE=${AOS_BUNDLE:-/home/ubuntu/aos-minimal-bundle-v4}
DISK=${AOS_L3_DISK:-/home/ubuntu/aos-p8/build/p8-formal/evidence/2026-12-19/l3-runtime-verify/guest/aos-l3.raw}
SDBOOT=${AOS_SDBOOT:-/glibc-lab/work/p5-systemd-boot/build/src/boot/efi/systemd-bootx64.efi}
QEMU=${AOS_QEMU:-qemu-system-x86_64}
RUN=${AOS_S6_RUN:-/tmp/aos-s6-sdboot-probe}
SERIAL=$RUN/serial.log
BOOT_TIMEOUT=${AOS_BOOT_TIMEOUT:-180}

die() { echo "S6_PROBE_FAIL: $*" >&2; exit 1; }
ok()  { echo "S6_PROBE_OK: $*"; }

for f in "$CODE" "$VARS" "$SDBOOT" "$BUNDLE/bzImage" "$BUNDLE/initramfs.cpio" "$DISK"; do
    [ -f "$f" ] || die "缺前置: $f"
done
file "$SDBOOT" | grep -q 'PE32+ executable (EFI application)' || die "systemd-bootx64.efi 非 EFI 应用"

rm -rf "$RUN"; mkdir -p "$RUN/esp/EFI/BOOT" "$RUN/esp/loader/entries"
cp "$SDBOOT" "$RUN/esp/EFI/BOOT/BOOTX64.EFI"
cp "$BUNDLE/bzImage" "$RUN/esp/bzImage.efi"
cp "$BUNDLE/initramfs.cpio" "$RUN/esp/initramfs.cpio"
# loader.conf: default 指向 aos 条目，timeout 0 立即引导
cat > "$RUN/esp/loader/loader.conf" <<'EOF'
default aos
timeout 0
console-mode auto
EOF
# BLS Type #1 条目：linux/initrd/options，root 沿用 initramfs 认的 /dev/vda
cat > "$RUN/esp/loader/entries/aos.conf" <<'EOF'
title AOS (systemd-boot probe)
linux /bzImage.efi
initrd /initramfs.cpio
options console=ttyS0 root=/dev/vda rw panic=-1 aos.sdboot.probe=1
EOF
cp "$VARS" "$RUN/OVMF_VARS.fd"
ok "ESP 就绪（systemd-boot BOOTX64.EFI + loader.conf + aos.conf + bzImage.efi）"

SOCK=$RUN/qmp.sock
: > "$SERIAL"
set +e
timeout "$BOOT_TIMEOUT" "$QEMU" \
    -machine q35,smm=on -accel tcg -m 1024 -display none \
    -qmp "unix:$SOCK,server=on,wait=off" -monitor none \
    -serial "file:$SERIAL" \
    -fw_cfg name=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes \
    -drive "if=pflash,unit=0,format=raw,readonly=on,file=$CODE" \
    -drive "if=pflash,unit=1,format=raw,file=$RUN/OVMF_VARS.fd" \
    -drive "file=fat:rw:$RUN/esp,format=raw,if=ide" \
    -drive "file=$DISK,format=raw,if=virtio,snapshot=on" \
    -nic none > "$RUN/qemu.stdout" 2>&1
RC=$?
set -e
rm -f "$SOCK"
case "$RC" in 0|124) ;; *) die "QEMU 异常退出 rc=$RC（见 $RUN/qemu.stdout）" ;; esac
ok "QEMU 冷启完成（rc=$RC）"

# 断言：固件→systemd-boot→内核→initramfs→systemd→Agent
[ -s "$SERIAL" ] || die "串口日志为空"
grep -q 'BdsDxe: loading Boot' "$SERIAL" || die "A1 无 BdsDxe 加载"
# sd-boot 在 QEMU TCG 下静默引导（banner 走图形 console，不到串口），不能靠 banner 判定。
# 用 BLS options 里注入的 marker 判定：命令行含 aos.sdboot.probe=1 只可能来自 aos.conf，
# 即 systemd-boot 读了 BLS 并构造了命令行（Shell+startup.nsh 路径不会有此 marker）。
grep -q 'aos.sdboot.probe=1' "$SERIAL" || die "A2 命令行无 aos.sdboot.probe=1：systemd-boot 未读 BLS 引导"
grep -q 'Command line: initrd=\\initramfs.cpio' "$SERIAL" || die "A2b 命令行无 initrd= 前缀：非 BLS 构造"
grep -q 'Linux version 6.18.67' "$SERIAL" || die "A3 无内核启动"
grep -q 'AOS_MINIMAL_IDENTITY_BEGIN' "$SERIAL" || die "A4 无 initramfs 身份"
grep -q 'Reached target' "$SERIAL" || grep -q 'switch_root' "$SERIAL" || die "A5 无 systemd/rootfs"
grep -q 'L3_GUEST_VERIFY_OK' "$SERIAL" || die "A6 无 L3_GUEST_VERIFY_OK：Agent 未跑完四门"
if grep -qiE 'CpuDeadLoop|ASSERT.*failed|Kernel panic' "$SERIAL"; then
    die "A7 串口出现 deadloop/assert/panic"
fi
ok "全链断言通过：固件→systemd-boot→内核→initramfs→systemd→Agent"
echo "=== 串口关键行 ==="
grep -E 'BdsDxe|Command line:|aos.sdboot.probe|Linux version|AOS_MINIMAL_IDENTITY|Reached target|L3_GUEST' "$SERIAL" | head -30

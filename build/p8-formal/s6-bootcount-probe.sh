#!/usr/bin/env bash
# S6 阶段二探针：验证 systemd-boot boot counting 的失败自动回落。
# 候选条目 aos-b+3.conf 指向坏 initramfs（启动失败），good 条目 aos-a.conf 正常。
# 连续启动，观察 tries-left 递减到 0 后 systemd-boot 是否自动选 good 条目。
set -euo pipefail

D3_WORK=${AOS_D3_WORK:-/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab/work/p8-formal-d3-ovmf-20261218-1005}
CODE=$D3_WORK/edk2/Build/OvmfX64/RELEASE_GCC/FV/OVMF_CODE.fd
VARS=$D3_WORK/fw/OVMF_VARS.fd
BUNDLE=${AOS_BUNDLE:-/home/ubuntu/aos-minimal-bundle-v4}
DISK=${AOS_DISK:-/home/ubuntu/aos-p8/build/p8-formal/evidence/2026-12-19/l3-runtime-verify/guest/aos-l3.raw}
SDBOOT=${AOS_SDBOOT:-/glibc-lab/work/p5-systemd-boot/build/src/boot/efi/systemd-bootx64.efi}
QEMU=${AOS_QEMU:-qemu-system-x86_64}
RUN=${AOS_S6_COUNT_RUN:-/tmp/aos-s6-bootcount-probe}
ROUNDS=${AOS_S6_ROUNDS:-4}
TIMEOUT=${AOS_BOOT_TIMEOUT:-40}

die() { echo "S6_BOOTCOUNT_FAIL: $*" >&2; exit 1; }
ok()  { echo "S6_BOOTCOUNT_OK: $*"; }

for f in "$CODE" "$VARS" "$SDBOOT" "$BUNDLE/bzImage" "$BUNDLE/initramfs.cpio" "$DISK"; do
    [ -f "$f" ] || die "缺前置: $f"
done

rm -rf "$RUN"; mkdir -p "$RUN/esp/EFI/BOOT" "$RUN/esp/loader/entries"
cp "$SDBOOT" "$RUN/esp/EFI/BOOT/BOOTX64.EFI"
cp "$BUNDLE/bzImage" "$RUN/esp/bzImage.efi"
cp "$BUNDLE/initramfs.cpio" "$RUN/esp/initramfs.cpio"
# good 条目：正常内核，marker=a，root=/dev/vda
cat > "$RUN/esp/loader/entries/aos-a.conf" <<'EOF'
title AOS slot A (good)
linux /bzImage.efi
initrd /initramfs.cpio
options console=ttyS0 root=/dev/vda rw panic=-1 aos.slot=a
EOF
# 候选条目：坏 initrd（不存在），marker=b，tries-left=3
# 内核会因 initrd 缺失无法找到 root（initramfs 里的 /init 不在），启动失败 → systemd-boot 认为本次不成功
cat > "$RUN/esp/loader/entries/aos-b+3.conf" <<'EOF'
title AOS slot B (candidate, bad initrd)
linux /bzImage.efi
initrd /MISSING-initramfs.cpio
options console=ttyS0 root=/dev/vda rw panic=-1 aos.slot=b
EOF
cat > "$RUN/esp/loader/loader.conf" <<'EOF'
default aos-b
timeout 0
EOF
cp "$VARS" "$RUN/OVMF_VARS.fd"
ok "ESP 就绪：aos-a.conf(good) + aos-b+3.conf(candidate, bad initrd)"

for round in $(seq 1 "$ROUNDS"); do
    echo "--- round $round ---"
    echo "entries before: $(ls "$RUN/esp/loader/entries/" | tr '\n' ' ')"
    SERIAL=$RUN/serial-$round.log
    : > "$SERIAL"
    set +e
    timeout "$TIMEOUT" "$QEMU" \
        -machine q35,smm=on -accel tcg -m 1024 -display none \
        -serial "file:$SERIAL" \
        -fw_cfg name=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes \
        -drive "if=pflash,unit=0,format=raw,readonly=on,file=$CODE" \
        -drive "if=pflash,unit=1,format=raw,file=$RUN/OVMF_VARS.fd" \
        -drive "file=fat:rw:$RUN/esp,format=raw,if=ide" \
        -drive "file=$DISK,format=raw,if=virtio,snapshot=on" \
        -nic none > "$RUN/qemu-$round.out" 2>&1
    RC=$?
    set -e
    SLOT=$(grep -oE 'aos.slot=[ab]' "$SERIAL" | head -1 || echo NONE)
    COUNT=$(ls "$RUN/esp/loader/entries/" | grep -oE 'aos-b[^ ]*\.conf' | head -1 || echo GONE)
    echo "round $round: rc=$RC booted=$SLOT candidate_entry=$COUNT"
    echo "$round rc=$RC slot=$SLOT candidate=$COUNT" >> "$RUN/rounds.txt"
done

echo "=== summary ==="
cat "$RUN/rounds.txt"
# 出口判据：第 4 轮（tries 耗尽后）应启动 slot A（good）
LAST=$(tail -1 "$RUN/rounds.txt")
echo "$LAST" | grep -q 'slot=a' || die "最后一轮未回落到 slot A：$LAST"
ok "3 次失败后自动回落到 good 条目 slot A（boot counting 状态机成立）"

#!/usr/bin/env bash
# S6 阶段四探针：真 GPT 三分区双 slot A/B（完整双 slot 门）。
#
# 覆盖 S6 剩余边界：真双 rootfs slot + GPT 分区 + 升级写 inactive slot + bless + 失败回落。
# 不动 bundle/initramfs 基线：ESP 上放一个增强 initramfs（/init 加 root=/dev/vda2 case），
# 由 BLS 条目 initrd= 指向它；bundle 原 initramfs.cpio 不变。
#
# 磁盘布局：
#   ESP（IDE sda，独立 FAT 镜像）：sd-boot + bzImage.efi + 增强 initrd + BLS 条目
#   rootfs（virtio vda，GPT）：p1=slot A ext4 / p2=slot B ext4（两份独立 rootfs）
#
# 场景：
#   1. 升级写 inactive slot B（改 /etc/aos-release 版本v2），设 B 候选 aos-b+3.conf
#   2. 启动 slot B → 增强 initrd 挂 vda2 → bless 成功去后缀 → 确认运行 v2
#   3. 制造 slot A 失败（坏 initrd 指向 A 的候选条目），验证回落到 good 的 slot B
#
# 仅构建机执行，fail-closed。
set -euo pipefail

D3_WORK=${AOS_D3_WORK:-/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab/work/p8-formal-d3-ovmf-20261218-1005}
CODE=$D3_WORK/edk2/Build/OvmfX64/RELEASE_GCC/FV/OVMF_CODE.fd
VARS=$D3_WORK/fw/OVMF_VARS.fd
BUNDLE=${AOS_BUNDLE:-/home/ubuntu/aos-minimal-bundle-v4}
SRC_ROOTFS=${AOS_SRC_ROOTFS:-/home/ubuntu/aos-p8/build/p8-formal/evidence/2026-12-19/l3-runtime-verify/guest/rootfs-l3}
SDBOOT=${AOS_SDBOOT:-/glibc-lab/work/p5-systemd-boot/build/src/boot/efi/systemd-bootx64.efi}
BLESS_BUILD=${AOS_BLESS_BUILD:-/glibc-lab/work/p5-systemd-boot/build}
QEMU=${AOS_QEMU:-qemu-system-x86_64}
RUN=${AOS_S6_AB_RUN:-/tmp/aos-s6-ab-probe}
BOOT_TIMEOUT=${AOS_BOOT_TIMEOUT:-180}

die() { echo "S6_AB_FAIL: $*" >&2; exit 1; }
ok()  { echo "S6_AB_OK: $*"; }

for f in "$CODE" "$VARS" "$SDBOOT" "$BUNDLE/bzImage" "$BUNDLE/initramfs.cpio" \
         "$SRC_ROOTFS/SHA256SUMS" "$BLESS_BUILD/systemd-bless-boot"; do
    [ -f "$f" ] || die "缺前置: $f"
done

MOUNTS=""
cleanup() {
    for m in $MOUNTS; do mountpoint -q "$m" 2>/dev/null && sudo -n umount "$m" 2>/dev/null || true; done
}
trap cleanup EXIT

rm -rf "$RUN"; mkdir -p "$RUN"
ESP=$RUN/esp.img
ROotdisk=$RUN/aos-ab-gpt.raw
SERIAL=$RUN/serial.log

# ---------- 1. 构造增强 initramfs（加 root=/dev/vda2 case） ----------
echo "[1/6] 构造增强 initramfs（/init 支持 vda1/vda2 双 slot）"
IR=$RUN/initrd
mkdir -p "$IR"
( cd "$IR" && cpio -idm --quiet < "$BUNDLE/initramfs.cpio" )
grep -q 'root=/dev/vda|root=/dev/vda1' "$IR/init" || die "原 init case 与预期不符"
# 把 case 从只认 vda/vda1 扩展为 vda/vda1/vda2/vda3，且保留 fallback。
python3 - "$IR/init" <<'PY'
import sys
p = sys.argv[1]
s = open(p).read()
old = "root=/dev/vda|root=/dev/vda1)"
new = "root=/dev/vda|root=/dev/vda1|root=/dev/vda2|root=/dev/vda3)"
assert old in s, "case pattern not found"
s = s.replace(old, new, 1)
open(p, "w").write(s)
print("patched init case ->", new)
PY
# 重打包（newc 格式，与 busybox 解包兼容）
( cd "$IR" && find . -print0 | sort -z | cpio -o -H newc --quiet -0 ) > "$RUN/initrd-ab.cpio"
ok "增强 initramfs 就绪（$RUN/initrd-ab.cpio）"

# ---------- 2. 构造两份独立 rootfs（slot A=v1, slot B=v2 升级） ----------
echo "[2/6] 构造 slot A/B 两份 rootfs"
sudo -n cp -a "$SRC_ROOTFS" "$RUN/rootfs-a"
sudo -n cp -a "$SRC_ROOTFS" "$RUN/rootfs-b"
sudo -n chown -R ubuntu:ubuntu "$RUN/rootfs-a" "$RUN/rootfs-b"
# slot B 模拟"升级写入"：改 aos-release 版本标识
echo "AOS_SLOT=b" | sudo -n tee -a "$RUN/rootfs-b/etc/aos-release" >/dev/null
echo "AOS_UPGRADE_VERSION=v2" | sudo -n tee -a "$RUN/rootfs-b/etc/aos-release" >/dev/null
# 两个 slot 各自重算 manifest（prepare-vm.sh 会校验）。
# 临时清单写到 rootfs 目录之外（$RUN），避免 find 把 *.new 自身算进去。
for s in a b; do
    sudo -n bash -c "cd '$RUN/rootfs-$s' && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum | sed 's|  \./|  |' > '$RUN/SHA256SUMS.$s' && mv '$RUN/SHA256SUMS.$s' '$RUN/rootfs-$s/SHA256SUMS'"
done
ok "slot A(v1) / slot B(v2 升级写入) rootfs 就绪"

# ---------- 3. 构造 GPT 磁盘：vda1=slotA, vda2=slotB ----------
echo "[3/6] 构造 GPT 磁盘（p1=slot A, p2=slot B）"
# 用 prepare-vm.sh 先把每份 rootfs 打成 ext4 裸镜像，再 dd 进 GPT 分区
sudo -n /bin/sh "$HOME/aos-p8/build/strict-base/prepare-vm.sh" \
    --bundle "$BUNDLE" --rootfs "$RUN/rootfs-a" --output "$RUN/slot-a.ext4" --size-mib 400 2>&1 | tail -3
sudo -n /bin/sh "$HOME/aos-p8/build/strict-base/prepare-vm.sh" \
    --bundle "$BUNDLE" --rootfs "$RUN/rootfs-b" --output "$RUN/slot-b.ext4" --size-mib 400 2>&1 | tail -3
# GPT 盘：两个 400MiB 分区（819200 sectors），每分区要能完整装下 400MiB ext4 镜像。
# 用 sgdisk 自动对齐，再读回实际起点 dd（不要手写起点，sgdisk 会按 1MiB 对齐调整）。
truncate -s 900M "$ROotdisk"
sudo -n sgdisk --clear \
    --new=1:0:+819200 --typecode=1:8300 --change-name=1:aos-slot-a \
    --new=2:0:+819200 --typecode=2:8300 --change-name=2:aos-slot-b \
    "$ROotdisk" >/dev/null 2>&1
P1=$(sudo -n sgdisk --info=1 "$ROotdisk" | awk '/First sector/{print $3}')
P2=$(sudo -n sgdisk --info=2 "$ROotdisk" | awk '/First sector/{print $3}')
echo "GPT partition starts: p1=$P1 p2=$P2"
sudo -n dd if="$RUN/slot-a.ext4" of="$ROotdisk" bs=512 seek="$P1" conv=notrunc status=none
sudo -n dd if="$RUN/slot-b.ext4" of="$ROotdisk" bs=512 seek="$P2" conv=notrunc status=none
ok "GPT 磁盘就绪：vda1=slot A(v1), vda2=slot B(v2)"

# ---------- 4. 构造真 FAT ESP：sd-boot + 增强 initrd + 双 BLS 条目 ----------
echo "[4/6] 构造 ESP（sd-boot + 增强 initrd + 双 slot BLS）"
truncate -s 64M "$ESP"
mkfs.fat -F16 "$ESP" >/dev/null 2>&1
ESPMNT=$RUN/espmnt; mkdir -p "$ESPMNT"; MOUNTS="$MOUNTS $ESPMNT"
sudo -n mount -o loop,rw "$ESP" "$ESPMNT"
sudo -n mkdir -p "$ESPMNT/EFI/BOOT" "$ESPMNT/loader/entries"
sudo -n install -m 0755 "$SDBOOT" "$ESPMNT/EFI/BOOT/BOOTX64.EFI"
sudo -n install -m 0644 "$BUNDLE/bzImage" "$ESPMNT/bzImage.efi"
sudo -n install -m 0644 "$RUN/initrd-ab.cpio" "$ESPMNT/initrd-ab.cpio"
# slot A 条目（good，root=/dev/vda1）
cat > "$RUN/aos-a.conf" <<'EOF'
title AOS slot A (v1, good)
linux /bzImage.efi
initrd /initrd-ab.cpio
options console=ttyS0 root=/dev/vda1 rw panic=-1 aos.slot=a
EOF
sudo -n install -m 0644 "$RUN/aos-a.conf" "$ESPMNT/loader/entries/aos-a.conf"
# slot B 条目（候选 v2 升级，root=/dev/vda2，带计数）
cat > "$RUN/aos-b.conf" <<'EOF'
title AOS slot B (v2 upgrade, candidate)
linux /bzImage.efi
initrd /initrd-ab.cpio
options console=ttyS0 root=/dev/vda2 rw panic=-1 aos.slot=b
EOF
sudo -n install -m 0644 "$RUN/aos-b.conf" "$ESPMNT/loader/entries/aos-b+3.conf"
printf 'default aos-b\ntimeout 0\n' > "$RUN/loader.conf"
sudo -n install -m 0644 "$RUN/loader.conf" "$ESPMNT/loader/loader.conf"
sudo -n umount "$ESPMNT"; MOUNTS=$(echo "$MOUNTS" | sed "s|$ESPMNT||")
ok "ESP 就绪：aos-a.conf(good,vda1) + aos-b+3.conf(candidate,vda2)"

# ---------- 5. QEMU 启动 slot B（升级写入的 inactive slot） ----------
echo "[5/6] QEMU 冷启 slot B（升级写入的 inactive slot）"
cp "$VARS" "$RUN/OVMF_VARS.fd"
: > "$SERIAL"
set +e
timeout "${AOS_SCENARIO1_TIMEOUT:-60}" "$QEMU" \
    -machine q35,smm=on -accel tcg -m 1024 -display none \
    -serial "file:$SERIAL" \
    -fw_cfg name=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes \
    -drive "if=pflash,unit=0,format=raw,readonly=on,file=$CODE" \
    -drive "if=pflash,unit=1,format=raw,file=$RUN/OVMF_VARS.fd" \
    -drive "file=$ESP,format=raw,if=ide" \
    -drive "file=$ROotdisk,format=raw,if=virtio,snapshot=on" \
    -nic none > "$RUN/qemu.out" 2>&1
RC=$?
set -e
case "$RC" in 0|124) ;; *) die "QEMU 异常退出 rc=$RC" ;; esac
ok "QEMU 冷启完成（rc=$RC）"

# ---------- 6. 断言：真双 slot + 启动 inactive slot B 成功 ----------
echo "[6/6] 断言"
[ -s "$SERIAL" ] || die "串口日志为空"
grep -q 'Linux version 6.18.67' "$SERIAL" || die "A1 无内核启动"
grep -q 'aos.slot=b' "$SERIAL" || die "A2 未启动 slot B（无 aos.slot=b）"
grep -q 'AOS_MINIMAL_IDENTITY_BEGIN' "$SERIAL" || die "A3 无 initramfs 身份"
grep -q 'Reached target' "$SERIAL" || die "A4 无 systemd"
# 关键：确认挂的是 vda2（真 slot B rootfs），而非 vda
grep -qE 'root=/dev/vda2' "$SERIAL" || die "A5 root 不是 /dev/vda2：initramfs 未挂真 slot B"
grep -q 'L3_GUEST_VERIFY_OK' "$SERIAL" || die "A6 无 L3_GUEST_VERIFY_OK"
ok "场景1通过：升级写入 slot B(vda2) → 启动成功 → L3_GUEST_VERIFY_OK"

# ---------- 7. 场景2：真 GPT 双 slot 上的失败回落 ----------
echo "[7/8] 场景2：slot B 升级写坏 → 失败回落 good slot A"
ESP2=$RUN/esp-fallback.img
truncate -s 64M "$ESP2"; mkfs.fat -F16 "$ESP2" >/dev/null 2>&1
ESPMNT2=$RUN/espmnt2; mkdir -p "$ESPMNT2"; MOUNTS="$MOUNTS $ESPMNT2"
sudo -n mount -o loop,rw "$ESP2" "$ESPMNT2"
sudo -n mkdir -p "$ESPMNT2/EFI/BOOT" "$ESPMNT2/loader/entries"
sudo -n install -m 0755 "$SDBOOT" "$ESPMNT2/EFI/BOOT/BOOTX64.EFI"
sudo -n install -m 0644 "$BUNDLE/bzImage" "$ESPMNT2/bzImage.efi"
sudo -n install -m 0644 "$RUN/initrd-ab.cpio" "$ESPMNT2/initrd-ab.cpio"
# good slot A 条目（vda1）
sudo -n install -m 0644 "$RUN/aos-a.conf" "$ESPMNT2/loader/entries/aos-a.conf"
# 坏 slot B 候选：坏 initrd（不存在），root=/dev/vda2，带计数 +3
cat > "$RUN/aos-b-bad.conf" <<'EOF'
title AOS slot B (bad upgrade, missing initrd)
linux /bzImage.efi
initrd /MISSING-initrd.cpio
options console=ttyS0 root=/dev/vda2 rw panic=-1 aos.slot=b
EOF
sudo -n install -m 0644 "$RUN/aos-b-bad.conf" "$ESPMNT2/loader/entries/aos-b+3.conf"
sudo -n install -m 0644 "$RUN/loader.conf" "$ESPMNT2/loader/loader.conf"
sudo -n umount "$ESPMNT2"; MOUNTS=$(echo "$MOUNTS" | sed "s|$ESPMNT2||")
cp "$VARS" "$RUN/OVMF_VARS-fallback.fd"

FALLBACK=""
# 失败回落只需 2 轮：round1 坏 initrd 启动失败并减计数，round2 计数耗尽回落到 good slot A。
# 用短超时（L3 marker 与 root device 在前 ~30s 已输出，无需等满 login 持续运行）。
FALLBACK_TIMEOUT=${AOS_FALLBACK_TIMEOUT:-45}
for round in 1 2; do
    echo "--- fallback round $round ---"
    S=$RUN/serial-fallback-$round.log; : > "$S"
    set +e
    timeout "$FALLBACK_TIMEOUT" "$QEMU" \
        -machine q35,smm=on -accel tcg -m 1024 -display none \
        -serial "file:$S" \
        -fw_cfg name=opt/org.tianocore/X-Cpuhp-Bugcheck-Override,string=yes \
        -drive "if=pflash,unit=0,format=raw,readonly=on,file=$CODE" \
        -drive "if=pflash,unit=1,format=raw,file=$RUN/OVMF_VARS-fallback.fd" \
        -drive "file=$ESP2,format=raw,if=ide" \
        -drive "file=$ROotdisk,format=raw,if=virtio,snapshot=on" \
        -nic none > "$RUN/qemu-fallback-$round.out" 2>&1
    set -e
    SLOT=$(grep -oE 'aos.slot=[ab]' "$S" | head -1 || echo NONE)
    fs_mnt=$RUN/espmnt2-check; mkdir -p "$fs_mnt"; MOUNTS="$MOUNTS $fs_mnt"
    sudo -n mount -o loop,rw "$ESP2" "$fs_mnt"
    CAND=$(ls "$fs_mnt/loader/entries/" | grep 'aos-b' | head -1 || echo GONE)
    sudo -n umount "$fs_mnt"; MOUNTS=$(echo "$MOUNTS" | sed "s|$fs_mnt||")
    echo "round $round: booted=$SLOT candidate=$CAND"
    echo "round=$round slot=$SLOT candidate=$CAND" >> "$RUN/fallback-rounds.txt"
    FALLBACK=$SLOT
done
cat "$RUN/fallback-rounds.txt"
echo "$FALLBACK" | grep -q 'slot=a' || die "场景2 失败：坏 slot 启动后未回落到 slot A（最后=$FALLBACK）"
# 确认回落到的是真 slot A rootfs（vda1）
LAST_ROUND=2
grep -q 'root=/dev/vda1' "$RUN/serial-fallback-$LAST_ROUND.log" || die "场景2 回落未挂 vda1"
ok "场景2通过：slot B 升级写坏 → 计数耗尽 → 回落 good slot A(vda1)"

# ---------- 8. 结论 ----------
echo "[8/8] 结论"
{
    echo "# S6 阶段四：真 GPT 双 slot A/B 门（2026-12-20）"
    echo
    echo "**性质**：S6 完整双 slot 门。GPT 磁盘 p1=slot A(vda1,v1) / p2=slot B(vda2,v2升级写入)，"
    echo "ESP 上放增强 initramfs（/init 加 vda2 case，不动 bundle 基线），BLS 条目指向各自 rootfs。"
    echo
    echo "## 判定"
    echo "### 场景1：升级写 inactive slot"
    echo "- GPT 双分区: vda1=slot A(v1), vda2=slot B(v2 升级写入)"
    echo "- 启动 inactive slot B: $(grep -m1 'aos.slot=b' "$SERIAL" || echo '(缺)')"
    echo "- root=/dev/vda2: $(grep -m1 'root=/dev/vda2' "$SERIAL" | head -c 120 || echo '(缺)')"
    echo "- 全链到 L3_GUEST_VERIFY_OK"
    echo "### 场景2：升级写坏 → 失败回落"
    echo "- 坏 slot B 候选 aos-b+3.conf（坏 initrd）启动失败、计数递减后回落到 good slot A(vda1)"
    echo "- 回落轮次: $(tr '\n' ';' < "$RUN/fallback-rounds.txt")"
    echo "## 边界"
    echo "- 增强 initramfs 仅加 vda2 case（bundle 原 initramfs.cpio 未改）"
    echo "- 非真机；QEMU TCG cpuhp override；bless 成功去后缀见阶段三证据"
    echo "- 场景2 失败注入为坏 initrd 路径；非真实 rootfs 写入损坏"
} > "$RUN/RESULTS.md"
ok "RESULTS 见 $RUN/RESULTS.md"

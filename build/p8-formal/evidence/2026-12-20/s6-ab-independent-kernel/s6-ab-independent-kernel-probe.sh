#!/usr/bin/env bash
# S6 阶段四·独立内核版本探针：让 slot A/B 各自持有严格链的不同内核构建，而非共用单一 bzImage。
#
# 背景：s6-ab-probe.sh 的边界之一是「两 slot 共用同一内核（ESP 单一 bzImage.efi）」。
# 本门用构建机上两份真实不同的严格链内核产物：
#   - slot A（good）：aos-minimal-bundle/bzImage，SHA ac155380…，构建戳 Mon Dec 14 03:29:00
#   - slot B（升级）：aos-minimal-bundle-bpf/bzImage，SHA d3ccda36…，构建戳 Thu Dec 17 11:33:48
# 两者同为 Linux 6.18.67 + cross2 GCC 15.2.0，但 BuildID/SHA 与编译时间戳不同（真·不同构建），
# 不是改版本号骗绿。每 slot 的 BLS 条目 linux= 指向自己的内核，initrd/rootfs 保持一致。
#
# 磁盘布局：
#   ESP（IDE sda）：sd-boot + bzImage-a.efi(base) + bzImage-b.efi(bpf) + 增强 initrd + 双 BLS
#   rootfs（virtio vda，GPT）：p1=slot A / p2=slot B（复用原门已验证 ext4）
#
# 场景：
#   1. 升级写 inactive slot B：启动 slot B 必须进入 BPF 内核（串口 Thu Dec 17）+ L3_GUEST_VERIFY_OK
#   2. 真实写坏 slot B 的 ext4 → 计数递减 → 回落 good slot A，必须进入 base 内核（Mon Dec 14）
#
# fail-closed：两内核 SHA 必须不同，且串口版本串必须分别命中各自构建戳，否则判假绿。
# 仅构建机执行。
set -euo pipefail

D3_WORK=${AOS_D3_WORK:-/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab/work/p8-formal-d3-ovmf-20261218-1005}
CODE=$D3_WORK/edk2/Build/OvmfX64/RELEASE_GCC/FV/OVMF_CODE.fd
VARS=$D3_WORK/fw/OVMF_VARS.fd
BUNDLE=${AOS_BUNDLE:-/home/ubuntu/aos-minimal-bundle-v4}
# 每 slot 独立内核：slot A=base(bundle-v4/base)，slot B=严格链 BPF 内核（不同构建）。
KERNEL_A=${AOS_KERNEL_A:-/home/ubuntu/aos-minimal-bundle/bzImage}
KERNEL_B=${AOS_KERNEL_B:-/home/ubuntu/aos-minimal-bundle-bpf/bzImage}
STAMP_A=${AOS_STAMP_A:-Mon Dec 14 03:29:00}
STAMP_B=${AOS_STAMP_B:-Thu Dec 17 11:33:48}
SRC_ROOTFS=${AOS_SRC_ROOTFS:-/home/ubuntu/aos-p8/build/p8-formal/evidence/2026-12-19/l3-runtime-verify/guest/rootfs-l3}
SDBOOT=${AOS_SDBOOT:-/glibc-lab/work/p5-systemd-boot/build/src/boot/efi/systemd-bootx64.efi}
BLESS_BUILD=${AOS_BLESS_BUILD:-/glibc-lab/work/p5-systemd-boot/build}
QEMU=${AOS_QEMU:-qemu-system-x86_64}
RUN=${AOS_S6_AB_RUN:-/tmp/aos-s6-ab-independent-kernel-probe}
BOOT_TIMEOUT=${AOS_BOOT_TIMEOUT:-180}
EVID=${AOS_S6_AB_EVID:-$(cd "$(dirname "$0")" && pwd)/evidence/2026-12-20/s6-ab-independent-kernel}
# 复用原门已验证过的 ext4 打包（原 rootfs-l3 源已被回收；slot-a.ext4 是原门场景1
# 实证 L3_GUEST_VERIFY_OK 的那份 rootfs，最可靠）。设置后跳过 rootfs 构造与 prepare-vm。
REUSE_EXT4=${AOS_REUSE_EXT4:-}
REUSE_A=${AOS_REUSE_EXT4_A:-/tmp/aos-s6-ab-probe/slot-a.ext4}
REUSE_B=${AOS_REUSE_EXT4_B:-/tmp/aos-s6-ab-probe/slot-b.ext4}

die() { echo "S6_AB_FAIL: $*" >&2; exit 1; }
ok()  { echo "S6_AB_OK: $*"; }

for f in "$CODE" "$VARS" "$SDBOOT" "$BUNDLE/bzImage" "$BUNDLE/initramfs.cpio" \
         "$BLESS_BUILD/systemd-bless-boot" "$KERNEL_A" "$KERNEL_B"; do
    [ -f "$f" ] || die "缺前置: $f"
done
# 两内核必须是真·不同构建（SHA 不同 + 各自构建戳命中）
KERNEL_A_SHA=$(sha256sum "$KERNEL_A" | awk '{print $1}')
KERNEL_B_SHA=$(sha256sum "$KERNEL_B" | awk '{print $1}')
[ "$KERNEL_A_SHA" != "$KERNEL_B_SHA" ] || die "两 slot 内核 SHA 相同（$KERNEL_A_SHA），不是独立内核版本"
# 先取字符串再 case 匹配（set -o pipefail 下 strings|grep -q 会因 SIGPIPE 假失败，见 OVMF-GATE-SPEC F3）
KA_STRINGS=$(strings "$KERNEL_A")
KB_STRINGS=$(strings "$KERNEL_B")
case "$KA_STRINGS" in *"$STAMP_A"*) ;; *) die "kernel A 版本串缺构建戳 $STAMP_A" ;; esac
case "$KB_STRINGS" in *"$STAMP_B"*) ;; *) die "kernel B 版本串缺构建戳 $STAMP_B" ;; esac
ok "两 slot 独立内核：A=$KERNEL_A_SHA($STAMP_A) B=$KERNEL_B_SHA($STAMP_B)"
if [ -n "$REUSE_EXT4" ]; then
    for f in "$REUSE_A" "$REUSE_B"; do
        [ -f "$f" ] || die "复用模式缺 ext4: $f"
    done
    ok "复用模式：使用原门已验证 ext4（$REUSE_A / $REUSE_B）"
else
    [ -f "$SRC_ROOTFS/SHA256SUMS" ] || die "缺前置 rootfs: $SRC_ROOTFS/SHA256SUMS"
fi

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
if [ -z "$REUSE_EXT4" ]; then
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
else
    echo "[2/6] 复用原门已验证 ext4（不重建 rootfs）"
fi

# ---------- 3. 构造 GPT 磁盘：vda1=slotA, vda2=slotB ----------
echo "[3/6] 构造 GPT 磁盘（p1=slot A, p2=slot B）"
if [ -z "$REUSE_EXT4" ]; then
    # 用 prepare-vm.sh 先把每份 rootfs 打成 ext4 裸镜像，再 dd 进 GPT 分区
    sudo -n /bin/sh "$HOME/aos-p8/build/strict-base/prepare-vm.sh" \
        --bundle "$BUNDLE" --rootfs "$RUN/rootfs-a" --output "$RUN/slot-a.ext4" --size-mib 400 2>&1 | tail -3
    sudo -n /bin/sh "$HOME/aos-p8/build/strict-base/prepare-vm.sh" \
        --bundle "$BUNDLE" --rootfs "$RUN/rootfs-b" --output "$RUN/slot-b.ext4" --size-mib 400 2>&1 | tail -3
else
    sudo -n cp "$REUSE_A" "$RUN/slot-a.ext4"
    sudo -n cp "$REUSE_B" "$RUN/slot-b.ext4"
    ok "复用 ext4 到本轮 RUN（$RUN/slot-a.ext4, slot-b.ext4）"
fi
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
# 每 slot 独立内核：base 给 A，BPF 内核给 B
sudo -n install -m 0644 "$KERNEL_A" "$ESPMNT/bzImage-a.efi"
sudo -n install -m 0644 "$KERNEL_B" "$ESPMNT/bzImage-b.efi"
sudo -n install -m 0644 "$RUN/initrd-ab.cpio" "$ESPMNT/initrd-ab.cpio"
# slot A 条目（good，root=/dev/vda1，linux=base 内核）
cat > "$RUN/aos-a.conf" <<'EOF'
title AOS slot A (v1, good, base kernel)
linux /bzImage-a.efi
initrd /initrd-ab.cpio
options console=ttyS0 root=/dev/vda1 rw panic=-1 aos.slot=a
EOF
sudo -n install -m 0644 "$RUN/aos-a.conf" "$ESPMNT/loader/entries/aos-a.conf"
# slot B 条目（候选 v2 升级，root=/dev/vda2，linux=BPF 内核，带计数）
cat > "$RUN/aos-b.conf" <<'EOF'
title AOS slot B (v2 upgrade, candidate, BPF kernel)
linux /bzImage-b.efi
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
# 独立内核关键断言：slot B 必须进入 BPF 内核（构建戳 STAMP_B），而非 base 内核。
grep -qF "$STAMP_B" "$SERIAL" || die "A7 slot B 未启动 BPF 内核（串口缺构建戳 $STAMP_B）——独立内核未生效"
! grep -qF "$STAMP_A" "$SERIAL" || die "A7 slot B 串口出现 base 内核构建戳（可能加载了错误内核）"
ok "场景1通过：升级写入 slot B(vda2) → 启动 BPF 内核($STAMP_B) → L3_GUEST_VERIFY_OK"

# ---------- 7. 场景2：真实 rootfs 写入损坏 → 失败回落 ----------
echo "[7/8] 场景2：真实写坏 slot B 的 ext4 rootfs → 回落 good slot A"
# 关键区别：不做坏 initrd 路径，而是把 rootdisk 副本上 slot B 分区的 ext4 superblock
# 用 dd 写坏。BLS 条目完全正常（正常 initrd + root=/dev/vda2），失败来自文件系统损坏本身。
# 用副本盘保护场景1 的干净盘；ESP 也用独立副本（计数 EFI 变量在 VARS 文件里持久）。
ROotdiskCorrupt=$RUN/aos-ab-gpt-corrupt.raw
sudo -n cp "$ROotdisk" "$ROotdiskCorrupt"
# ext4 superblock 位于分区起点 +1024 字节（= 512B 块 seek=P2+2），magic 0xEF53 在 sb+0x38。
# 先读损坏前 magic 断言确为 ext4，再写坏 8 个 512B 块（4KiB，覆盖 superblock 及备份头）。
SB_SECTOR=$((P2 + 2))
MAGIC_BEFORE=$(sudo -n dd if="$ROotdiskCorrupt" bs=512 skip="$SB_SECTOR" count=1 status=none | od -An -tx1 -j56 -N2 | tr -d ' \n')
echo "slot B ext4 magic before corruption: $MAGIC_BEFORE"
[ "$MAGIC_BEFORE" = "53ef" ] || die "场景2 前置失败：vda2 分区起点 magic 不是 ext4(53ef)，实得 $MAGIC_BEFORE（字节序）"
sudo -n dd if=/dev/zero of="$ROotdiskCorrupt" bs=512 seek="$SB_SECTOR" count=8 conv=notrunc status=none
MAGIC_AFTER=$(sudo -n dd if="$ROotdiskCorrupt" bs=512 skip="$SB_SECTOR" count=1 status=none | od -An -tx1 -j56 -N2 | tr -d ' \n')
echo "slot B ext4 magic after corruption: $MAGIC_AFTER"
[ "$MAGIC_AFTER" != "53ef" ] || die "场景2 失败：写坏后 magic 仍为 53ef（未真正损坏）"
ok "场景2 前置：vda2 ext4 superblock 已从 53ef 写坏为 $MAGIC_AFTER（真实 rootfs 损坏）"
ESP2=$RUN/esp-fallback.img
truncate -s 64M "$ESP2"; mkfs.fat -F16 "$ESP2" >/dev/null 2>&1
ESPMNT2=$RUN/espmnt2; mkdir -p "$ESPMNT2"; MOUNTS="$MOUNTS $ESPMNT2"
sudo -n mount -o loop,rw "$ESP2" "$ESPMNT2"
sudo -n mkdir -p "$ESPMNT2/EFI/BOOT" "$ESPMNT2/loader/entries"
sudo -n install -m 0755 "$SDBOOT" "$ESPMNT2/EFI/BOOT/BOOTX64.EFI"
sudo -n install -m 0644 "$KERNEL_A" "$ESPMNT2/bzImage-a.efi"
sudo -n install -m 0644 "$KERNEL_B" "$ESPMNT2/bzImage-b.efi"
sudo -n install -m 0644 "$RUN/initrd-ab.cpio" "$ESPMNT2/initrd-ab.cpio"
# good slot A 条目（vda1，base 内核）
sudo -n install -m 0644 "$RUN/aos-a.conf" "$ESPMNT2/loader/entries/aos-a.conf"
# 坏 slot B 候选：BLS 条目完全正常（BPF 内核 + 正常 initrd + root=/dev/vda2），带计数 +3。
# 失败完全来自 rootdisk 副本上 vda2 的 ext4 superblock 损坏，而非 initrd 路径。
cat > "$RUN/aos-b-bad.conf" <<'EOF'
title AOS slot B (corrupted rootfs upgrade, BPF kernel, normal entries)
linux /bzImage-b.efi
initrd /initrd-ab.cpio
options console=ttyS0 root=/dev/vda2 rw panic=-1 aos.slot=b
EOF
sudo -n install -m 0644 "$RUN/aos-b-bad.conf" "$ESPMNT2/loader/entries/aos-b+3.conf"
sudo -n install -m 0644 "$RUN/loader.conf" "$ESPMNT2/loader/loader.conf"
sudo -n umount "$ESPMNT2"; MOUNTS=$(echo "$MOUNTS" | sed "s|$ESPMNT2||")
cp "$VARS" "$RUN/OVMF_VARS-fallback.fd"

FALLBACK=""
# 真 rootfs 损坏每次计数只减 1（+3→+2-1→+1-2→+0-3→bad），需要 3~4 轮才耗尽计数并回落。
# 动态循环：最多 5 轮，一旦 sd-boot 选中 good slot A 就停。
# 用短超时（root device 与 mount 失败在前 ~30s 已输出，无需等满 login）。
FALLBACK_TIMEOUT=${AOS_FALLBACK_TIMEOUT:-45}
MAX_ROUNDS=${AOS_FALLBACK_ROUNDS:-5}
LAST_ROUND=0
for round in $(seq 1 "$MAX_ROUNDS"); do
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
        -drive "file=$ROotdiskCorrupt,format=raw,if=virtio,snapshot=on" \
        -nic none > "$RUN/qemu-fallback-$round.out" 2>&1
    set -e
    SLOT=$(grep -oE 'aos.slot=[ab]' "$S" | head -1 || echo NONE)
    fs_mnt=$RUN/espmnt2-check; mkdir -p "$fs_mnt"; MOUNTS="$MOUNTS $fs_mnt"
    sudo -n mount -o loop,rw "$ESP2" "$fs_mnt"
    CAND=$(ls "$fs_mnt/loader/entries/" | grep 'aos-b' | head -1 || echo GONE)
    sudo -n umount "$fs_mnt"; MOUNTS=$(echo "$MOUNTS" | sed "s|$fs_mnt||")
    echo "round $round: booted=$SLOT candidate=$CAND"
    echo "round=$round slot=$SLOT candidate=$CAND" >> "$RUN/fallback-rounds.txt"
    FALLBACK=$SLOT; LAST_ROUND=$round
    # 一旦回落到 good slot A 即停止（计数耗尽，sd-boot 选了 good 条目）。
    case "$SLOT" in *slot=a*) break ;; esac
done
cat "$RUN/fallback-rounds.txt"
# round1 必须有「真 rootfs 挂载失败」证据（区分于坏 initrd 路径）：
# 串口应出现 initramfs 尝试挂 vda2 但失败（mount 报错 / root device 无有效文件系统 / 无 L3 marker）。
R1=$RUN/serial-fallback-1.log
if grep -qiE 'mount.*failed|mounting.*vda2|bad superblock|EXT4-fs.*error|can.t mount|VFS:.*not found|No filesystem could mount' "$R1"; then
    ok "场景2 round1 串口实证 vda2 真 rootfs 挂载失败（非 initrd 路径）"
else
    # 兜底：round1 若未能进入 mount 阶段（内核更早失败），至少不应出现 L3_GUEST_VERIFY_OK
    ! grep -q 'L3_GUEST_VERIFY_OK' "$R1" || die "场景2 round1 损坏盘竟然跑通 L3（损坏无效）"
    ok "场景2 round1 未见 L3_GUEST_VERIFY_OK（损坏盘未成功启动，具体 mount 错误串口未打印）"
fi
echo "$FALLBACK" | grep -q 'slot=a' || die "场景2 失败：坏 slot 启动后未回落到 slot A（最后=$FALLBACK，共 $LAST_ROUND 轮）"
# 确认回落到的是真 slot A rootfs（vda1）+ base 内核（STAMP_A）
RL=$RUN/serial-fallback-$LAST_ROUND.log
grep -q 'root=/dev/vda1' "$RL" || die "场景2 回落（round $LAST_ROUND）未挂 vda1"
grep -qF "$STAMP_A" "$RL" || die "场景2 回落未进入 base 内核（串口缺 $STAMP_A）——独立内核回落未生效"
ok "场景2通过：slot B 真 rootfs 损坏 → 计数耗尽 → 回落 good slot A(vda1) + base 内核($STAMP_A)"

# ---------- 8. 结论 ----------
echo "[8/8] 结论"
{
    echo "# S6 阶段四·两 slot 独立内核版本门（2026-12-20）"
    echo
    echo "**性质**：补齐 s6-ab-probe 边界「两 slot 共用同一内核」。每 slot 的 BLS linux= 指向各自内核。"
    echo "- slot A(good): $KERNEL_A SHA $KERNEL_A_SHA，构建戳 $STAMP_A"
    echo "- slot B(升级): $KERNEL_B SHA $KERNEL_B_SHA，构建戳 $STAMP_B"
    echo "两内核同为 Linux 6.18.67 + cross2 GCC 15.2.0，但 BuildID/编译戳不同=真·不同构建。"
    echo
    echo "## 判定"
    echo "### 场景1：升级写 inactive slot B → 启动 BPF 内核"
    echo "- 启动 slot B: $(grep -m1 'aos.slot=b' "$SERIAL" || echo '(缺)')"
    echo "- root=/dev/vda2: $(grep -m1 'root=/dev/vda2' "$SERIAL" | head -c 120 || echo '(缺)')"
    echo "- BPF 内核构建戳 $STAMP_B 命中: $(grep -m 1 -F "$STAMP_B" "$SERIAL" | head -c 120 || echo '(缺)')"
    echo "- 全链到 L3_GUEST_VERIFY_OK"
    echo "### 场景2：真实 rootfs 损坏 → 回落 good slot A + base 内核"
    echo "- slot B(vda2) ext4 magic: $MAGIC_BEFORE → $MAGIC_AFTER（dd 写坏，真损坏）"
    echo "- 计数递减后回落到 good slot A(vda1) + base 内核 $STAMP_A"
    echo "- 回落轮次: $(tr '\n' ';' < "$RUN/fallback-rounds.txt")"
    echo "## 边界"
    echo "- 两内核同为 6.18.67（版本号相同），差异在构建戳/BuildID，非语义版本升级"
    echo "- 非真机；QEMU TCG cpuhp override；损坏为 ext4 superblock 写坏非物理坏道"
} > "$RUN/RESULTS.md"
ok "RESULTS 见 $RUN/RESULTS.md"

# ---------- 9. 证据归档 + 自校 + PASS 标记 ----------
mkdir -p "$EVID/serial" "$EVID/esp-config"
cp "$RUN/RESULTS.md" "$EVID/"
cp "$(cd "$(dirname "$0")" && pwd)/s6-ab-independent-kernel-probe.sh" "$EVID/"
cp "$RUN/serial.log" "$EVID/serial/scenario1-normal.log"
cp "$RUN"/serial-fallback-*.log "$EVID/serial/"
cp "$RUN/fallback-rounds.txt" "$EVID/" 2>/dev/null || true
cp "$RUN/aos-a.conf" "$RUN/aos-b.conf" "$RUN/aos-b-bad.conf" "$EVID/esp-config/" 2>/dev/null || true
{
    echo "# S6 A/B independent-kernel-per-slot gate"
    echo "# date=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo "# CODE=$CODE"
    echo "# SDBOOT=$SDBOOT"
    echo "# BUNDLE=$BUNDLE"
    echo "# KERNEL_A=$KERNEL_A sha=$KERNEL_A_SHA stamp=$STAMP_A"
    echo "# KERNEL_B=$KERNEL_B sha=$KERNEL_B_SHA stamp=$STAMP_B"
    echo "# slotB ext4 magic: $MAGIC_BEFORE -> $MAGIC_AFTER"
    echo "# corruption: dd /dev/zero @ sector $SB_SECTOR (P2+2), count=8, conv=notrunc"
    echo "# final_fallback=$FALLBACK"
    echo "# scope: QEMU GPT dual-slot with independent kernels + corruption fallback; NOT bare-metal/physical-disk"
} > "$EVID/PROVENANCE.txt"
( cd "$EVID" && find . -type f ! -name EVIDENCE.SHA256SUMS -print0 | sort -z | xargs -0 sha256sum > EVIDENCE.SHA256SUMS )
( cd "$EVID" && sha256sum -c EVIDENCE.SHA256SUMS >/dev/null ) || die "证据自校失败"
echo "S6_AB_INDEPENDENT_KERNEL_OK"
ok "证据归档 $EVID，S6_AB_INDEPENDENT_KERNEL_OK"

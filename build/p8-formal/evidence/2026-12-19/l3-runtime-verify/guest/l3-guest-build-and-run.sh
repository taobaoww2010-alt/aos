#!/usr/bin/env bash
# 构建「L3 镜像内验证」专用严格链镜像并在 QEMU 内复跑四门。构建机执行。
#
# 输入（构建机固定路径）：
#   ~/aos/strict-agent-rootfs        严格链 P7 rootfs（含 pass3 loader + systemd）
#   ~/aos-minimal-bundle-v4          已验内核 bundle（bzImage/initramfs/config）
#   ~/aos-l3-probe/ws/target/release/{aos-comp-headless,aos-agent-chat,aos-l3-probe}
#     三个静态 ELF（crt-static，无图形库/动态依赖）
# 产物（本证据目录 guest/）：
#   rootfs-l3/  专用于 L3 的 rootfs（加 3 ELF + systemd unit + 驱动脚本）
#   aos-l3.raw + .SHA256SUMS + .provenance.txt
#   serial.log  QEMU 串口全量
#   RESULTS.md  结论
set -euo pipefail

GUEST_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
EVID=$(cd "$GUEST_DIR/.." && pwd)
LAB=${AOS_GLIBC_LAB:-/glibc-lab}
HOME_DIR=$HOME
SRC_ROOTFS=${AOS_L3_ROOTFS:-$HOME/aos/strict-agent-rootfs}
BUNDLE=${AOS_L3_BUNDLE:-$HOME/aos-minimal-bundle-v4}
RELEASE=$HOME/aos-l3-probe/ws/target/release
VM=${AOS_P8_DIR:-$HOME/aos-p8}
BUILDER=$VM/build/strict-base/prepare-vm.sh
QEMU=$VM/build/minimal-vm/run-qemu.sh
ROOTFS=$GUEST_DIR/rootfs-l3
IMAGE=$GUEST_DIR/aos-l3.raw
LOG=$GUEST_DIR/serial.log

die() { echo "L3_GUEST_BUILD_FAIL: $*" >&2; exit 1; }
ok()  { echo "L3_GUEST_BUILD_OK: $*"; }

# ---------- 0. 前置 ----------
for f in "$SRC_ROOTFS/SHA256SUMS" "$SRC_ROOTFS/provenance.txt" "$BUNDLE/bzImage"; do
    [ -f "$f" ] || die "缺前置: $f"
done
for b in aos-comp-headless aos-agent-chat aos-l3-probe; do
    [ -x "$RELEASE/$b" ] || die "缺静态 ELF: $RELEASE/$b"
    file "$RELEASE/$b" | grep -q 'static-pie linked' || die "$b 不是 static-pie: $(file "$RELEASE/$b")"
done
[ -f "$BUILDER" ] && [ -f "$QEMU" ] || die "缺打包/启动脚本"
[ ! -e "$ROOTFS" ] || die "rootfs-l3 已存在，先清理: $ROOTFS"
[ ! -e "$IMAGE" ] || die "aos-l3.raw 已存在，先清理: $IMAGE"

# ---------- 1. 复制严格链 rootfs ----------
echo "复制严格链 rootfs -> $ROOTFS"
# rootfs 含 root-only 文件（shadow/credstore/var/lib/aos），需 sudo 保留权限
sudo -n cp -a "$SRC_ROOTFS" "$ROOTFS"
sudo -n chown -R ubuntu:ubuntu "$ROOTFS"

# ---------- 2. 装 3 个静态 ELF ----------
for b in aos-comp-headless aos-agent-chat aos-l3-probe; do
    install -m 0755 "$RELEASE/$b" "$ROOTFS/usr/bin/$b"
done

# ---------- 3. 装 systemd unit + 驱动脚本 ----------
install -m 0755 "$GUEST_DIR/aos-l3-guest-run.sh" "$ROOTFS/usr/bin/aos-l3-guest-run.sh"
install -m 0644 "$GUEST_DIR/aos-l3-guest.service" "$ROOTFS/usr/lib/systemd/system/aos-l3-guest.service"
WANTS=$ROOTFS/etc/systemd/system/multi-user.target.wants
mkdir -p "$WANTS"
ln -sf /usr/lib/systemd/system/aos-l3-guest.service "$WANTS/aos-l3-guest.service"

# ---------- 4. 重算 rootfs manifest（prepare-vm.sh 会校验）----------
sudo -n bash -c '
    cd "$ROOTFS"
    find . -type f ! -name SHA256SUMS -print0 | sort -z \
        | xargs -0 sha256sum | sed "s|  \./|  |" > SHA256SUMS.new
    mv SHA256SUMS.new SHA256SUMS
' 
echo "L3_GUEST_ROOTFS_SEALED: $(wc -l < "$ROOTFS/SHA256SUMS") files"

# ---------- 5. prepare-vm.sh 打包 ----------
echo "打包镜像 -> $IMAGE"
sudo -n /bin/sh "$BUILDER" --bundle "$BUNDLE" --rootfs "$ROOTFS" \
    --output "$IMAGE" --size-mib 1024 2>&1 | tail -20

# prepare-vm.sh 本版未写 systemd 状态字段，run-qemu.sh 要求显式声明。
# 本镜像 systemd 来自严格链 P7 rootfs、未在真机验证，按 PROVIDED_UNVERIFIED 声明。
PROV="$IMAGE.provenance.txt"
grep -q '^rootfs_systemd=' "$PROV" || sudo -n bash -c "echo 'rootfs_systemd=PROVIDED_UNVERIFIED' >> '$PROV'"
grep -qx 'rootfs_systemd=PROVIDED_UNVERIFIED' "$PROV" || die "无法声明 systemd 状态"

# ---------- 6. QEMU 启动 + 串口抓判定 ----------
echo "QEMU 启动镜像，等待 L3_GUEST_VERIFY_* ..."
python3 "$GUEST_DIR/l3-guest-qemu.py" \
    --qemu "$QEMU" --bundle "$BUNDLE" --disk "$IMAGE" \
    --log "$LOG" --timeout 240

# ---------- 7. 结论 ----------
{
    echo "# L3 四门 · 镜像内运行时验证（严格链 rootfs + QEMU）"
    echo
    echo "性质：三个静态 ELF（aos-comp-headless / aos-agent-chat / aos-l3-probe）装进严格链 P7 rootfs，"
    echo "QEMU --mode disk 冷启，由 systemd unit 在 guest 内跑 G-L3-1..4 + G-L3-2 换模型身份强门，串口判定。"
    echo "这是镜像内运行时证据，不再是构建机宿主 harness。"
    echo
    echo "G-L3-2 强形式：phase1 记录模型身份 A（fallback aos-local/Bonsai-2-27B），phase3 写不同"
    echo "provider/model 配置（alt-provider/Trial-7B）重启 chat，验证身份 A→B 真变了、知识 theme=nord"
    echo "generation 3 与身份 atlas 不变 —— 证明知识属 OS 跨模型持久，不再仅是换 endpoint 弱形式。"
    echo
    echo "## 静态 ELF"
    for b in aos-comp-headless aos-agent-chat aos-l3-probe; do
        echo "- $b sha256=$(sha256sum "$RELEASE/$b" | awk '{print $1}') $(file -b "$RELEASE/$b")"
    done
    echo
    echo "## 判定"
    grep 'L3_GUEST' "$LOG" | sed 's/^/- /'
    echo
    echo "## 边界"
    echo "- 模型恒离线（127.0.0.1:1 / :2 / :3）；G-L3-2 强形式为换 provider/model 配置（A→B），"
    echo "  但仍是离线身份切换、不涉及真实模型权重；真·换权重/真机未验。"
    echo "- 固件为 QEMU virtio 磁盘路径，非真机；真机未验。"
    echo "- 复跑：构建机执行 \`build/p8-formal/evidence/2026-12-19/l3-runtime-verify/guest/l3-guest-build-and-run.sh\`（需先清理上次产物）。"
} > "$GUEST_DIR/RESULTS.md"

ok "镜像内 L3 四门验证完成，证据见 $GUEST_DIR/RESULTS.md"

#!/usr/bin/env bash
# 准备账本跨冷启持久门用的 P7 镜像副本：
#   复制 strict-agent.raw → 挂载 ext4 → 注入扩展版 aos-tools（willget/willpatch）
#   → 清空 /var/lib/aos 账本（确保从 gen0 起）→ 卸载 → 记录 SHA。
# 不动原始 strict-agent.raw（只读来源）。
set -euo pipefail
SRC=/home/ubuntu/aos/strict-agent.raw
TOOLS=/tmp/aos-tools-extended/aos-tools
WORK=/tmp/aos-ledger-persist
IMG=$WORK/ledger-persist.img
MNTDIR=$WORK/mnt

die(){ echo "PERSIST_PREP_FAIL: $*" >&2; exit 1; }
ok(){ echo "PERSIST_PREP_OK: $*"; }

[ -f "$SRC" ] || die "缺源镜像 $SRC"
[ -x "$TOOLS" ] || die "缺扩展版 aos-tools $TOOLS"

rm -rf "$WORK"; mkdir -p "$WORK" "$MNTDIR"
cp "$SRC" "$IMG"
ok "镜像副本就绪 $(sha256sum "$IMG" | cut -c1-16)"

LOOP=$(sudo -n losetup -f --show "$IMG")
trap 'sudo -n umount "$MNTDIR" 2>/dev/null || true; sudo -n losetup -d "$LOOP" 2>/dev/null || true' EXIT
sudo -n mount "$LOOP" "$MNTDIR"
[ -x "$MNTDIR/usr/bin/aos-core" ] || die "镜像内无 aos-core"

echo "[1/3] 注入扩展版 aos-tools"
sudo -n install -m 0755 "$TOOLS" "$MNTDIR/usr/bin/aos-tools"
sudo -n chown root:root "$MNTDIR/usr/bin/aos-tools"

echo "[2/3] 清空账本，确保 gen0 起步"
sudo -n rm -f "$MNTDIR/var/lib/aos/will.jsonl" "$MNTDIR/var/lib/aos/state.toml" "$MNTDIR/var/lib/aos/slot.json" 2>/dev/null || true
sudo -n mkdir -p "$MNTDIR/var/lib/aos"

echo "[3/3] 卸载并记录 SHA"
sudo -n umount "$MNTDIR"
sudo -n losetup -d "$LOOP"
trap - EXIT
sha256sum "$IMG" > "$WORK/ledger-persist.img.sha256"
cat "$WORK/ledger-persist.img.sha256"
ok "镜像准备完成：$IMG（含扩展 aos-tools，账本空）"

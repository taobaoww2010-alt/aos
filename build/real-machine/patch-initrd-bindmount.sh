#!/usr/bin/env bash
# 修复 initrd /init：aosroot 子目录必须先 mount --bind 提升为独立挂载点，
# 否则 BusyBox switch_root 的 mount --move 返回 EINVAL → kernel panic。
# 一手依据：unix.stackexchange.com/questions/455223 + 2026-12-21 QEMU 实测串口。
# 无 aosroot（分区根）场景保持原逻辑不动（/mnt 本身即挂载点）。
set -euo pipefail

SRC_INITRD=${AOS_INITRD:-/tmp/aos-realmachine-initrd.cpio}
OUT_INITRD=${AOS_INITRD_OUT:-/tmp/aos-realmachine-initrd-v2.cpio}
STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT

cd "$STAGE"
cat "$SRC_INITRD" | cpio -idm 2>/dev/null
[ -f init ] || { echo "PATCH_INITRD_FAIL: 解包无 init" >&2; exit 1; }

python3 - <<'PY'
p = 'init'
s = open(p).read()
old = '''                if [ -x "$newroot/sbin/init" ]; then
                    exec switch_root "$newroot" /sbin/init
                fi'''
new = '''                if [ -x "$newroot/sbin/init" ]; then
                    # switch_root needs NEW_ROOT to be a mount point; a plain
                    # subdir of /mnt is not, so bind-mount it first (fix EINVAL).
                    if [ "$newroot" != /mnt ]; then
                        mkdir -p /newroot
                        mount --bind "$newroot" /newroot || {
                            printf 'AOS_BIND_MOUNT_FAILED=%s\\n' "$newroot" >&2
                            start_serial_shell
                        }
                        newroot=/newroot
                    fi
                    exec switch_root "$newroot" /sbin/init
                fi'''
assert old in s, 'INIT_PATTERN_NOT_FOUND: /init 结构与预期不符，拒绝盲改'
open(p, 'w').write(s.replace(old, new, 1))
print('PATCH_INITRD_OK: /init 插入 bind-mount 提升逻辑')
PY

find . -mindepth 1 -print0 | cpio -o -0 -H newc > "$OUT_INITRD" 2>/dev/null
echo "OUT=$OUT_INITRD size=$(stat -c %s "$OUT_INITRD")"
sha256sum "$OUT_INITRD"

#!/usr/bin/env bash
# 构建诊断版 initrd-v3 + 带启动里程碑 marker 的 rootfs（2026-12-21）
# 目的：真机严格链引导失败但无串口/无网络，用埋点写到 p7，重启回旧栈后读 AOS_STRICT_DIAG.txt
# 定位 hang 在哪些阶段（内核/initrd mount/switchroot/systemd/L3）。
# 基于已验证的 initrd-v2（bind-mount 修复版），只插入诊断，不改启动逻辑。
set -euo pipefail

BASE=${AOS_INITRD_V2:-/tmp/aos-realmachine-initrd-v2.cpio}
OUT=${AOS_INITRD_V3:-/tmp/aos-realmachine-initrd-v3.cpio}
ROOTFS=${AOS_ROOTFS:-/tmp/aos-realmachine-l3-rootfs}
ROOTFS_TAR=${AOS_ROOTFS_TAR:-/tmp/aos-l3-rootfs-v2.tar}
MARK=/dev/nvme0n1p7

die(){ echo "DIAG_BUILD_FAIL: $*" >&2; exit 1; }

echo "[1/3] 基于 initrd-v2 插入诊断埋点"
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
cd "$T"
cat "$BASE" | cpio -idm 2>/dev/null
[ -f init ] || die "解包无 init"
python3 - <<'PY'
s = open('init').read()
# 1) 定义 aos_diag：把阶段 + cmdline + dmesg 尾部追加到 /mnt/AOS_STRICT_DIAG.txt（/mnt=p7 根）
anchor = 'start_serial_shell() {'
diag = '''aos_diag() {
    dstage=$1
    {
        echo "=== AOS_DIAG stage=$dstage uptime=$(cat /proc/uptime) ==="
        echo "cmdline=$(cat /proc/cmdline)"
        dmesg 2>/dev/null | tail -200
        echo "=== END stage=$dstage ==="
    } >> /mnt/AOS_STRICT_DIAG.txt 2>/dev/null || true
}

'''
assert anchor in s, 'ANCHOR_FUNC_NOT_FOUND'
assert 'aos_diag()' not in s, 'ALREADY_PATCHED'
s = s.replace(anchor, diag + anchor, 1)
# 2) mount p7 成功后埋点
anchor2 = '                # optional subdir: rootfs placed under a directory on the mounted device'
assert anchor2 in s, 'ANCHOR_MOUNT_NOT_FOUND'
s = s.replace(anchor2, '                aos_diag initrd_mounted\n' + anchor2, 1)
# 3) switch_root 前埋点
anchor3 = '                    exec switch_root "$newroot" /sbin/init'
assert anchor3 in s, 'ANCHOR_SWITCH_NOT_FOUND'
s = s.replace(anchor3, '                    aos_diag before_switchroot\n' + anchor3, 1)
open('init', 'w').write(s)
print('INIT_PATCHED: initrd_mounted / before_switchroot 两个埋点')
PY
find . -mindepth 1 -print0 | cpio -o -0 -H newc > "$OUT" 2>/dev/null
echo "initrd-v3: $(sha256sum "$OUT" | cut -d' ' -f1) size=$(stat -c %s "$OUT")"

echo "[2/3] rootfs 加 systemd 里程碑 service（systemd_reached / l3_ready）"
cat > "$ROOTFS/etc/systemd/system/aos-bootmark.service" <<'EOF'
[Unit]
Description=AOS strict boot milestone (diagnostic)
DefaultDependencies=no
After=local-fs.target
Before=aos-core.service

[Service]
Type=oneshot
ExecStart=/bin/sh -c 'mkdir -p /aos-bootmark; mount -o rw /dev/nvme0n1p7 /aos-bootmark 2>/dev/null; echo "=== AOS_DIAG stage=systemd_reached uptime=$(cat /proc/uptime) ===" >> /aos-bootmark/AOS_STRICT_DIAG.txt 2>/dev/null; dmesg >> /aos-bootmark/AOS_STRICT_DIAG.txt 2>/dev/null; umount /aos-bootmark 2>/dev/null || true'
RemainAfterExit=yes

[Install]
WantedBy=multi-user.target
EOF
mkdir -p "$ROOTFS/etc/systemd/system/multi-user.target.wants"
ln -sf ../aos-bootmark.service "$ROOTFS/etc/systemd/system/multi-user.target.wants/aos-bootmark.service"
# L3 完成后再埋一个点（挂到 aos-l3-guest.service 之后）
L3UNIT="$ROOTFS/etc/systemd/system/aos-l3-after.service"
cat > "$L3UNIT" <<'EOF'
[Unit]
Description=AOS strict L3-reached milestone (diagnostic)
After=aos-l3-guest.service
Requires=aos-l3-guest.service

[Service]
Type=oneshot
ExecStart=/bin/sh -c 'mkdir -p /aos-bootmark; mount -o rw /dev/nvme0n1p7 /aos-bootmark 2>/dev/null; echo "=== AOS_DIAG stage=l3_reached uptime=$(cat /proc/uptime) ===" >> /aos-bootmark/AOS_STRICT_DIAG.txt 2>/dev/null; umount /aos-bootmark 2>/dev/null || true'
RemainAfterExit=yes

[Install]
WantedBy=multi-user.target
EOF
ln -sf ../aos-l3-after.service "$ROOTFS/etc/systemd/system/multi-user.target.wants/aos-l3-after.service"
echo "marker services 就位"

echo "[3/3] 重新打包 rootfs"
cd "$ROOTFS"
tar -cf "$ROOTFS_TAR" .
echo "rootfs-v2: $(sha256sum "$ROOTFS_TAR" | cut -d' ' -f1) size=$(stat -c %s "$ROOTFS_TAR")"
echo "DIAG_BUILD_OK"

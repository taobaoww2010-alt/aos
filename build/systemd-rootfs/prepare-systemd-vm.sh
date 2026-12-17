#!/bin/sh
# Prepare a new raw ext4 disk for the diagnostic systemd rootfs.
set -eu
SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
MINIMAL_DIR=$(CDPATH= cd -- "$SCRIPT_DIR/../minimal-vm" && pwd)
. "$MINIMAL_DIR/common.sh"

usage() {
    cat <<'EOF'
Usage: prepare-systemd-vm.sh --bundle DIR --rootfs DIR --output NEW.raw \
       [--size-mib 128]
--bundle must be a verified minimal-vm bundle (bzImage/initramfs/provenance).
The image is never attached to a physical device. Run with minimal-vm/run-qemu.sh.
A sibling NEW.raw.bundle contains the reused kernel plus an initramfs preflight
placeholder; the actual PID1 always comes from the ext4 rootfs.
EOF
}

bundle=
rootfs=
output=
size_mib=128
while [ "$#" -gt 0 ]; do
    case $1 in
        --bundle) [ "$#" -ge 2 ] || die "--bundle needs a value"; bundle=$2; shift 2 ;;
        --rootfs) [ "$#" -ge 2 ] || die "--rootfs needs a value"; rootfs=$2; shift 2 ;;
        --output) [ "$#" -ge 2 ] || die "--output needs a value"; output=$2; shift 2 ;;
        --size-mib) [ "$#" -ge 2 ] || die "--size-mib needs a value"; size_mib=$2; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) die "unknown argument: $1" ;;
    esac
done
for value in "$bundle" "$rootfs" "$output"; do [ -n "$value" ] || die "missing mandatory option"; done
case $size_mib in *[!0-9]*|'') die "--size-mib must be numeric MiB" ;; esac
[ "$size_mib" -ge 64 ] || die "--size-mib must be at least 64 MiB"
require_cmd python3
require_cmd qemu-img
require_cmd mkfs.ext4
require_cmd cpio
require_bundle "$bundle"
verify_manifest "$rootfs/SHA256SUMS" "$rootfs"
grep -qx 'AOS_SYSTEMD_ROOTFS_FORMAT=1' "$rootfs/provenance.txt" || die "unsupported rootfs provenance"
[ -L "$rootfs/sbin/init" ] || die "rootfs /sbin/init must be a symlink"
[ "$(readlink "$rootfs/sbin/init")" = /usr/lib/systemd/systemd ] || die "rootfs PID1 is not systemd"
[ -x "$rootfs/usr/lib/systemd/systemd" ] || die "missing executable systemd"
[ -x "$rootfs/glibc-lab/sysroot/lib/systemd/systemd-shutdown" ] || die "missing graceful systemd-shutdown helper"
[ -x "$rootfs/usr/lib/systemd/systemctl" ] || die "missing executable systemctl"
[ -x "$rootfs/glibc-lab/sysroot/lib/systemd/systemd-executor" ] || die "missing systemd-executor"
[ -f "$rootfs/etc/systemd/system/default.target" ] || [ -L "$rootfs/etc/systemd/system/default.target" ] || die "missing default.target"
grep -qx 'root:x:0:0:root:/root:/bin/sh' "$rootfs/etc/passwd" || die "root account missing"
grep -Eq '^[0-9a-f]{32}$' "$rootfs/etc/machine-id" || die "invalid machine-id"
grep -qx 'CONFIG_CGROUPS=y' "$bundle/config" || die "kernel lacks CONFIG_CGROUPS=y"
grep -qx 'CONFIG_DEVTMPFS=y' "$bundle/config" || die "kernel lacks CONFIG_DEVTMPFS=y"
grep -qx 'CONFIG_PROC_FS=y' "$bundle/config" || die "kernel lacks CONFIG_PROC_FS=y"
grep -qx 'CONFIG_SYSFS=y' "$bundle/config" || die "kernel lacks CONFIG_SYSFS=y"
grep -qx 'CONFIG_EXT4_FS=y' "$bundle/config" || die "kernel lacks CONFIG_EXT4_FS=y"
grep -qx 'CONFIG_VIRTIO_BLK=y' "$bundle/config" || die "kernel lacks CONFIG_VIRTIO_BLK=y"
grep -qx 'CONFIG_SERIAL_8250=y' "$bundle/config" || die "kernel lacks CONFIG_SERIAL_8250=y"
bpf_status=disabled_or_unset_not_a_boot_blocker_for_minimal_unit_set
if grep -qx 'CONFIG_BPF_SYSCALL=y' "$bundle/config"; then bpf_status=enabled; fi
for file in "$output" "$output.SHA256SUMS" "$output.provenance.txt" "$output.bundle"; do
    [ ! -e "$file" ] && [ ! -L "$file" ] || die "output already exists: $file"
done
work=$(mktemp -d "${TMPDIR:-/tmp}/aos-systemd-disk.XXXXXX")
trap 'rm -rf "$work"' EXIT HUP INT TERM
staging=$work/rootfs
mkdir -p "$staging"
cp -a "$rootfs/." "$staging/"
for directory in proc sys dev run tmp root mnt; do mkdir -p "$staging/$directory"; done
chmod 1777 "$staging/tmp"
# BusyBox switch_root tests an absolute /sbin/init symlink before chroot.
# Install only a never-executed preflight placeholder in the reused initramfs;
# after chroot the same absolute symlink resolves to the real strict systemd.
mkdir -p "$work/initramfs"
(cd "$work/initramfs" && cpio -idmu --quiet) < "$bundle/initramfs.cpio"
[ ! -e "$work/initramfs/usr/lib/systemd/systemd" ] || die "source initramfs unexpectedly contains systemd"
mkdir -p "$work/initramfs/usr/lib/systemd"
cat > "$work/initramfs/usr/lib/systemd/systemd" <<'EOF'
#!/bin/sh
# Initramfs preflight placeholder only; not the systemd PID1 binary.
exit 127
EOF
chmod 0755 "$work/initramfs/usr/lib/systemd/systemd"
qemu-img create -f raw "$output" "${size_mib}M"
if ! mkfs.ext4 -F -q -L AOS_SYSTEMD -d "$staging" "$output"; then
    rm -f "$output"
    die "mkfs.ext4 population failed"
fi
bundle=$(CDPATH= cd -- "$bundle" && pwd)
rootfs=$(CDPATH= cd -- "$rootfs" && pwd)
mkdir "$output.bundle"
cp "$bundle/bzImage" "$bundle/config" "$output.bundle/"
(cd "$work/initramfs" && find . -print0 | cpio --null -o --format=newc --quiet > "$output.bundle/initramfs.cpio")
cat > "$output.bundle/provenance.txt" <<EOF
AOS_MINIMAL_VM_FORMAT=1
created_utc=$(date -u +%Y-%m-%dT%H:%M:%SZ)
kernel_source=$bundle
kernel_sha256=$(sha256 "$bundle/bzImage")
kernel_config_sha256=$(sha256 "$bundle/config")
source_initramfs_sha256=$(sha256 "$bundle/initramfs.cpio")
initramfs_patch=add never-executed /usr/lib/systemd/systemd preflight placeholder only
host_binaries_in_initramfs=none
boot_boundary=QEMU-only; direct-kernel is not UEFI pass-through
EOF
python3 - "$output.bundle" <<'PY'
import hashlib
import pathlib
import sys
root = pathlib.Path(sys.argv[1])
lines = []
for name in ("bzImage", "initramfs.cpio", "config", "provenance.txt"):
    path = root / name
    lines.append(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {name}\n")
(root / "SHA256SUMS").write_text("".join(lines), encoding="utf-8")
PY
verify_manifest "$output.bundle/SHA256SUMS" "$output.bundle"
machine_id=$(tr -d '\r\n' < "$rootfs/etc/machine-id")
cat > "$output.provenance.txt" <<EOF
AOS_DISK_FORMAT=1
created_utc=$(date -u +%Y-%m-%dT%H:%M:%SZ)
bundle=$bundle
bundle_manifest_sha256=$(sha256 "$bundle/SHA256SUMS")
kernel_sha256=$(sha256 "$bundle/bzImage")
kernel_config_sha256=$(sha256 "$bundle/config")
initramfs_sha256=$(sha256 "$output.bundle/initramfs.cpio")
runtime_bundle=$output.bundle
rootfs=$rootfs
rootfs_manifest_sha256=$(sha256 "$rootfs/SHA256SUMS")
rootfs_provenance=$rootfs/provenance.json
rootfs_systemd=PROVIDED_UNVERIFIED
rootfs_systemd_verification=UNVERIFIED until systemd-smoke.py passes
rootfs_target=aos.target-diagnostic-NOT-basic.target
machine_id=$machine_id
filesystem=ext4
raw_base_write_policy=QEMU-snapshot-or-overlay-only
kernel_bpf_syscall=$bpf_status
boot_boundary=QEMU-only; direct-kernel is not UEFI pass-through
EOF
python3 - "$output" "$output.SHA256SUMS" <<'PY'
import hashlib
import pathlib
import sys
image = pathlib.Path(sys.argv[1])
digest = hashlib.sha256()
with image.open("rb") as stream:
    for chunk in iter(lambda: stream.read(1024 * 1024), b""):
        digest.update(chunk)
pathlib.Path(sys.argv[2]).write_text(f"{digest.hexdigest()}  {image.name}\n", encoding="utf-8")
PY
verify_image_manifest "$output.SHA256SUMS" "$output"
printf 'Prepared diagnostic systemd ext4 image: %s\n' "$output"
printf 'AOS_DISK_SYSTEMD_UNVERIFIED: runtime validation requires systemd-smoke.py\n' >&2

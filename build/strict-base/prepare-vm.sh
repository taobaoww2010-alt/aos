#!/bin/sh
# T04: turn a verified AOS strict-base rootfs tree into a bootable ext4 image.
#
# Reuses the accepted minimal-vm kernel bundle (bzImage + initramfs + config)
# and the same mkfs.ext4 -d population technique.  Differences from the
# minimal-vm builder:
#
#   * the root filesystem UUID is *read out of* the rootfs' /etc/fstab and then
#     forced onto the filesystem with `mkfs.ext4 -U`, so fstab and the actual
#     filesystem can never disagree,
#   * /sbin/init must be a regular executable file (build-rootfs.py makes it a
#     hardlink to systemd), which is what BusyBox' switch_root requires,
#   * the produced image is only ever attached with QEMU `snapshot=on`; the base
#     image is never written by a test run, and its SHA-256 is recorded before
#     and after by the acceptance harness.
#
# Refuses to overwrite any existing output.
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/../minimal-vm/common.sh"

usage() {
    cat <<'EOF'
Usage: prepare-vm.sh --bundle DIR --rootfs DIR --output NEW.raw [--size-mib 768]
  --bundle   verified minimal-vm bundle (bzImage, initramfs.cpio, config,
             provenance.txt, SHA256SUMS)
  --rootfs   verified strict-base rootfs (provenance.json, SHA256SUMS)
  --output   new raw ext4 image; must not exist
Existing outputs are refused.  Nothing is attached to a VM or a real device.
EOF
}

bundle=
rootfs=
output=
size_mib=768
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
case $size_mib in *[!0-9]*|'') die "--size-mib must be numeric" ;; esac
[ "$size_mib" -ge 256 ] || die "--size-mib must be at least 256"

require_cmd python3
require_cmd qemu-img
require_cmd mkfs.ext4
require_bundle "$bundle"
# common.sh's verify_manifest runs python3 as the build user.  A sealed rootfs
# legitimately contains root-only files (/etc/gshadow is 0600 root:root), so
# the same verification has to run privileged here.  The algorithm is kept
# identical, including the path-traversal checks.
verify_rootfs_manifest() {
    manifest=$1
    base=$2
    [ -f "$manifest" ] || die "missing manifest: $manifest"
    sudo -n python3 - "$manifest" "$base" <<'PY'
import hashlib
import pathlib
import sys

manifest = pathlib.Path(sys.argv[1]).resolve()
base = pathlib.Path(sys.argv[2]).resolve()
lines = manifest.read_text(encoding="utf-8").splitlines()
if not lines:
    raise SystemExit(f"ERROR: empty manifest: {manifest}")
for number, line in enumerate(lines, 1):
    if not line.strip():
        continue
    parts = line.split(None, 1)
    if len(parts) != 2 or len(parts[0]) != 64:
        raise SystemExit(f"ERROR: malformed manifest line {number}")
    expected, name = parts
    name = name.strip()
    if name.startswith("*"):
        name = name[1:]
    relative = pathlib.PurePosixPath(name)
    if relative.is_absolute() or ".." in relative.parts or not relative.parts:
        raise SystemExit(f"ERROR: unsafe manifest path on line {number}")
    path = base / relative
    if not path.is_file():
        raise SystemExit(f"ERROR: missing artifact: {path}")
    try:
        path.resolve().relative_to(base)
    except ValueError:
        raise SystemExit(f"ERROR: manifest path escapes artifact directory: {path}")
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    if digest.hexdigest() != expected.lower():
        raise SystemExit(f"ERROR: SHA256 mismatch: {path}")
PY
}
verify_rootfs_manifest "$rootfs/SHA256SUMS" "$rootfs"
grep -qx 'AOS_STRICT_BASE_ROOTFS_FORMAT=1' "$rootfs/provenance.txt" \
    || die "unsupported rootfs provenance: $rootfs/provenance.txt"
for file in "$output" "$output.SHA256SUMS" "$output.provenance.txt"; do
    [ ! -e "$file" ] && [ ! -L "$file" ] || die "output already exists: $file"
done

# --- structural preconditions on the rootfs -------------------------------
[ -f "$rootfs/usr/lib/systemd/systemd" ] || die "rootfs has no systemd binary"
[ -f "$rootfs/sbin/init" ] && [ ! -L "$rootfs/sbin/init" ] \
    || die "rootfs /sbin/init must be a regular file (hardlink to systemd)"
[ -x "$rootfs/sbin/init" ] || die "rootfs /sbin/init is not executable"
[ -f "$rootfs/usr/lib/ld-linux-x86-64.so.2" ] || die "rootfs has no pass3 loader"
for link in bin sbin lib lib64; do
    [ -L "$rootfs/$link" ] || die "rootfs /$link is not a symlink (not merged-usr)"
    [ "$(readlink "$rootfs/$link")" = "usr/$link" ] || die "rootfs /$link does not point at usr/$link"
done
[ -f "$rootfs/usr/sbin/modprobe" ] || die "rootfs has no modprobe"
[ -f "$rootfs/usr/bin/findmnt" ] || die "rootfs has no findmnt"
[ -d "$rootfs/usr/lib/modules" ] || die "rootfs has no /lib/modules"

# --- kernel options this rootfs depends on --------------------------------
for option in CONFIG_MODULES=y CONFIG_CGROUPS=y CONFIG_DEVTMPFS=y CONFIG_TMPFS=y \
              CONFIG_PROC_FS=y CONFIG_SYSFS=y CONFIG_EXT4_FS=y CONFIG_VIRTIO_BLK=y \
              CONFIG_SERIAL_8250=y CONFIG_UNIX=y; do
    grep -qx "$option" "$bundle/config" || die "kernel lacks $option"
done

# --- filesystem UUID must match /etc/fstab --------------------------------
root_uuid=$(sed -n 's|^UUID=\([0-9a-fA-F-]\{36\}\)[[:space:]]\+/[[:space:]].*|\1|p' "$rootfs/etc/fstab" | head -1)
[ -n "$root_uuid" ] || die "could not read the root filesystem UUID from $rootfs/etc/fstab"
echo "root filesystem UUID from /etc/fstab: $root_uuid"

kernel_release=$(sed -n 's|^kernel_release=||p' "$rootfs/provenance.txt" | head -1)
[ -n "$kernel_release" ] || die "rootfs provenance does not record kernel_release"
[ -d "$rootfs/usr/lib/modules/$kernel_release" ] \
    || die "rootfs has no module tree for $kernel_release"

# --- build the image ------------------------------------------------------
work=$(mktemp -d "${TMPDIR:-/tmp}/aos-strict-base.XXXXXX")
trap 'rm -rf "$work"' EXIT HUP INT TERM

qemu-img create -f raw "$output" "${size_mib}M" > "$work/qemu-img.log" 2>&1 \
    || die "qemu-img create failed"
# -d has to descend root-only directories in the sealed rootfs (notably
# /etc/credstore, 0700 root:root), so population itself needs privilege.
# The image is chowned back to the caller afterwards; it is still only ever
# attached read-only through QEMU's snapshot=on.
if ! sudo -n mkfs.ext4 -F -q -L AOS_STRICT_BASE -U "$root_uuid" -d "$rootfs" "$output" \
        > "$work/mkfs.log" 2>&1; then
    tail -20 "$work/mkfs.log" >&2
    rm -f "$output"
    die "mkfs.ext4 population failed (is --size-mib large enough?)"
fi
sudo -n chown "$(id -un):$(id -gn)" "$output"

bundle=$(CDPATH= cd -- "$bundle" && pwd)
rootfs=$(CDPATH= cd -- "$rootfs" && pwd)
cat > "$output.provenance.txt" <<EOF
AOS_DISK_FORMAT=1
created_utc=$(date -u +%Y-%m-%dT%H:%M:%SZ)
bundle=$bundle
bundle_manifest_sha256=$(sha256 "$bundle/SHA256SUMS")
kernel_sha256=$(sha256 "$bundle/bzImage")
kernel_config_sha256=$(sha256 "$bundle/config")
initramfs_sha256=$(sha256 "$bundle/initramfs.cpio")
rootfs=$rootfs
rootfs_manifest_sha256=$(sha256 "$rootfs/SHA256SUMS")
rootfs_provenance=$rootfs/provenance.json
rootfs_format=AOS_STRICT_BASE_ROOTFS_FORMAT=1
rootfs_kernel_release=$kernel_release
rootfs_uuid=$root_uuid
rootfs_init=/sbin/init regular file, byte-for-byte copy of /usr/lib/systemd/systemd (mkfs.ext4 -d does not preserve hardlinks)
rootfs_default_target=multi-user.target
initramfs_patch=none; the accepted minimal-vm initramfs is used byte-for-byte
filesystem=ext4
raw_base_write_policy=QEMU-snapshot-or-overlay-only
boot_boundary=QEMU-only; no kexec, no flashing, no real hardware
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

printf 'Prepared strict-base ext4 image: %s\n' "$output"
printf 'root UUID: %s\n' "$root_uuid"
printf 'kernel release: %s\n' "$kernel_release"
printf 'base image SHA-256: %s\n' "$(sha256 "$output")"

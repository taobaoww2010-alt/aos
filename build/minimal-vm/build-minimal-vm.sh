#!/bin/sh
# Build an uncompressed newc initramfs containing only explicitly supplied BusyBox.
set -eu
SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/common.sh"

usage() {
    cat <<'EOF'
Usage: build-minimal-vm.sh --kernel-dir DIR --busybox FILE --output DIR \
       --busybox-sha256 HEX --provenance TEXT
Only the explicit kernel bundle and static BusyBox enter the initramfs.
EOF
}

kernel_dir=
busybox=
output=
busybox_sha256=
provenance=
while [ "$#" -gt 0 ]; do
    case $1 in
        --kernel-dir) [ "$#" -ge 2 ] || die "--kernel-dir needs a value"; kernel_dir=$2; shift 2 ;;
        --busybox) [ "$#" -ge 2 ] || die "--busybox needs a value"; busybox=$2; shift 2 ;;
        --output) [ "$#" -ge 2 ] || die "--output needs a value"; output=$2; shift 2 ;;
        --busybox-sha256) [ "$#" -ge 2 ] || die "--busybox-sha256 needs a value"; busybox_sha256=$2; shift 2 ;;
        --provenance) [ "$#" -ge 2 ] || die "--provenance needs a value"; provenance=$2; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) die "unknown argument: $1" ;;
    esac
done
[ -n "$kernel_dir$busybox$output$busybox_sha256$provenance" ] || usage
for value in "$kernel_dir" "$busybox" "$output" "$busybox_sha256" "$provenance"; do
    [ -n "$value" ] || die "all options are mandatory"
done
# Reject an existing destination before reading any kernel/config fixture.
[ ! -e "$output" ] || die "output must not already exist: $output"
require_cmd python3
case $busybox_sha256 in
    *[!0-9a-fA-F]*|????????????????????????????????????????????????????????????) die "invalid SHA256" ;;
esac
kernel_dir=$(CDPATH= cd -- "$kernel_dir" && pwd)
busybox=$(CDPATH= cd -- "$(dirname -- "$busybox")" && pwd)/$(basename -- "$busybox")
[ -f "$kernel_dir/bzImage" ] || die "kernel bundle lacks bzImage"
[ -f "$kernel_dir/SHA256SUMS" ] || die "kernel bundle lacks SHA256SUMS"
verify_manifest "$kernel_dir/SHA256SUMS" "$kernel_dir"
verify_sha256 "$busybox_sha256" "$busybox"
validate_elf_static "$busybox"
config=$(find "$kernel_dir" -maxdepth 1 -type f -name 'config-*' | sort | head -n 1)
[ -n "$config" ] || die "kernel bundle lacks config-*"
for setting in CONFIG_BLK_DEV_INITRD=y CONFIG_PROC_FS=y CONFIG_SYSFS=y CONFIG_SERIAL_8250_CONSOLE=y; do
    grep -qx "$setting" "$config" || die "kernel config lacks $setting"
done
mkdir -p "$output"
output=$(CDPATH= cd -- "$output" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/aos-minimal-vm.XXXXXX")
trap 'rm -rf "$work"' EXIT HUP INT TERM
root=$work/root
for directory in bin sbin etc proc sys dev tmp run root mnt usr/bin usr/sbin; do
    mkdir -p "$root/$directory"
done
chmod 1777 "$root/tmp"
cp "$busybox" "$root/bin/busybox"
chmod 0755 "$root/bin/busybox"
cp "$SCRIPT_DIR/init" "$root/init"
cp "$SCRIPT_DIR/net" "$root/sbin/net"
chmod 0755 "$root/init" "$root/sbin/net"
for applet in sh ash mount umount mkdir mknod chmod cat uname sleep poweroff halt reboot ls echo printf ping nslookup ip ifconfig route udhcpc grep readlink switch_root setsid cttyhack; do
    ln -s busybox "$root/bin/$applet"
done
ln -s ../bin/busybox "$root/sbin/init"
ln -s ../bin/init "$root/sbin/aos-init"
ln -s ../bin/busybox "$root/sbin/poweroff"
ln -s ../bin/busybox "$root/sbin/reboot"
cp "$kernel_dir/bzImage" "$output/bzImage"
cp "$config" "$output/config"
input_sha=$(sha256 "$busybox")
kernel_sha=$(sha256 "$kernel_dir/bzImage")
config_sha=$(sha256 "$config")
cat > "$root/etc/aos-release" <<EOF
NAME="AOS Minimal VM"
ID=aos
VERSION_ID=minimal-vm
PRETTY_NAME="AOS minimal BusyBox verification initramfs"
EOF
cat > "$root/etc/aos-inputs.sha256" <<EOF
$input_sha  /bin/busybox
$kernel_sha  /bzImage
$config_sha  /config
EOF
cat > "$output/provenance.txt" <<EOF
AOS_MINIMAL_VM_FORMAT=1
created_utc=$(date -u +%Y-%m-%dT%H:%M:%SZ)
kernel_dir=$kernel_dir
kernel_sha256=$kernel_sha
kernel_config_sha256=$config_sha
busybox=$busybox
busybox_sha256=$input_sha
busybox_source=$provenance
initramfs_format=newc-uncompressed
host_binaries_in_initramfs=none
boot_boundary=QEMU-only; direct-kernel is not UEFI pass-through
EOF
python3 - "$root" "$output/initramfs.cpio" <<'PY'
import os
import pathlib
import stat
import sys

root = pathlib.Path(sys.argv[1])
output = pathlib.Path(sys.argv[2])
def write_header(out, name: str, mode: int, size: int, inode: int, nlink: int) -> None:
    encoded = name.encode() + b"\0"
    fields = [inode, mode, 0, 0, nlink, 0, size, 0, 0, 0, 0, len(encoded), 0]
    raw = b"070701" + b"".join(f"{value:08x}".encode() for value in fields)
    assert len(raw) == 110
    out.write(raw)
    out.write(encoded)
    out.write(b"\0" * ((-(110 + len(encoded))) % 4))

with output.open("wb") as out:
    entries = sorted([root, *root.rglob("*")], key=lambda p: p.relative_to(root).as_posix())
    inode = 1
    for path in entries:
        rel = "." if path == root else path.relative_to(root).as_posix()
        info = path.lstat()
        if stat.S_ISLNK(info.st_mode):
            data = os.readlink(path).encode()
            mode = stat.S_IFLNK | 0o777
            nlink = 1
        elif stat.S_ISDIR(info.st_mode):
            data = b""
            mode = stat.S_IFDIR | (info.st_mode & 0o777)
            nlink = 2 + sum(1 for child in path.iterdir() if child.is_dir() and not child.is_symlink())
        elif stat.S_ISREG(info.st_mode):
            data = path.read_bytes()
            mode = stat.S_IFREG | (info.st_mode & 0o777)
            nlink = 1
        else:
            raise SystemExit(f"ERROR: unsupported initramfs file type: {path}")
        write_header(out, rel, mode, len(data), inode, nlink)
        out.write(data)
        out.write(b"\0" * ((-(len(data))) % 4))
        inode += 1
    write_header(out, "TRAILER!!!", 0, 0, inode, 1)
    out.write(b"\0" * ((-(out.tell())) % 512))
PY
initramfs_sha=$(sha256 "$output/initramfs.cpio")
printf 'initramfs_sha256=%s\n' "$initramfs_sha" >> "$output/provenance.txt"
cd "$output"
for artifact in bzImage config initramfs.cpio provenance.txt; do
    python3 -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest()+"  "+sys.argv[1])' "$artifact"
done > SHA256SUMS
verify_manifest SHA256SUMS "$output"
printf 'Built verified minimal VM bundle: %s\n' "$output"
printf 'initramfs SHA256: %s\n' "$initramfs_sha"

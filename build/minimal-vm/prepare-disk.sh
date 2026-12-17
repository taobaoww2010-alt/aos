#!/bin/sh
# Prepare a NEW ext4 raw image and an optional explicit OVMF/GRUB UEFI payload.
set -eu
SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/common.sh"

usage() {
    cat <<'EOF'
Usage: prepare-disk.sh --bundle DIR --busybox FILE --busybox-sha256 HEX \
       --output NEW.raw [--size-mib 64] [--rootfs DIR --rootfs-provenance TEXT]
       [--uefi-output NEW.raw --uefi-dir NEW_DIR --grub-efi FILE --grub-sha256 HEX]
Existing outputs are refused. No image is attached to a VM or physical device.
EOF
}

bundle=
busybox=
busybox_sha256=
output=
rootfs=
rootfs_provenance=
size_mib=64
uefi_output=
uefi_dir=
grub_efi=
grub_sha256=
while [ "$#" -gt 0 ]; do
    case $1 in
        --bundle) [ "$#" -ge 2 ] || die "--bundle needs a value"; bundle=$2; shift 2 ;;
        --busybox) [ "$#" -ge 2 ] || die "--busybox needs a value"; busybox=$2; shift 2 ;;
        --busybox-sha256) [ "$#" -ge 2 ] || die "--busybox-sha256 needs a value"; busybox_sha256=$2; shift 2 ;;
        --output) [ "$#" -ge 2 ] || die "--output needs a value"; output=$2; shift 2 ;;
        --rootfs) [ "$#" -ge 2 ] || die "--rootfs needs a value"; rootfs=$2; shift 2 ;;
        --rootfs-provenance) [ "$#" -ge 2 ] || die "--rootfs-provenance needs a value"; rootfs_provenance=$2; shift 2 ;;
        --size-mib) [ "$#" -ge 2 ] || die "--size-mib needs a value"; size_mib=$2; shift 2 ;;
        --uefi-output) [ "$#" -ge 2 ] || die "--uefi-output needs a value"; uefi_output=$2; shift 2 ;;
        --uefi-dir) [ "$#" -ge 2 ] || die "--uefi-dir needs a value"; uefi_dir=$2; shift 2 ;;
        --grub-efi) [ "$#" -ge 2 ] || die "--grub-efi needs a value"; grub_efi=$2; shift 2 ;;
        --grub-sha256) [ "$#" -ge 2 ] || die "--grub-sha256 needs a value"; grub_sha256=$2; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) die "unknown argument: $1" ;;
    esac
done
[ -n "$bundle$busybox$busybox_sha256$output" ] || usage
for value in "$bundle" "$busybox" "$busybox_sha256" "$output"; do [ -n "$value" ] || die "missing mandatory option"; done
require_cmd python3
require_bundle "$bundle"
verify_sha256 "$busybox_sha256" "$busybox"
validate_elf_static "$busybox"
case $size_mib in *[!0-9]*|'') die "--size-mib must be numeric" ;; esac
[ "$size_mib" -ge 32 ] || die "--size-mib must be at least 32"
[ ! -e "$output" ] || die "output must not already exist: $output"
[ ! -e "$output.SHA256SUMS" ] || die "output manifest already exists"
[ ! -e "$output.provenance.txt" ] || die "output provenance already exists"
if [ -n "$rootfs" ]; then
    [ -d "$rootfs" ] || die "missing rootfs directory: $rootfs"
    [ -n "$rootfs_provenance" ] || die "--rootfs requires --rootfs-provenance"
fi
require_cmd qemu-img
require_cmd mkfs.ext4
work=$(mktemp -d "${TMPDIR:-/tmp}/aos-disk.XXXXXX")
trap 'rm -rf "$work"' EXIT HUP INT TERM
staging=$work/rootfs
mkdir -p "$staging"
if [ -n "$rootfs" ]; then
    cp -a "$rootfs/." "$staging/"
fi
for directory in bin sbin etc proc sys dev tmp run root mnt; do
    mkdir -p "$staging/$directory"
done
chmod 1777 "$staging/tmp"
cp "$busybox" "$staging/bin/busybox"
chmod 0755 "$staging/bin/busybox"
for applet in sh ash mount umount mkdir mknod chmod cat uname sleep poweroff halt reboot ls echo printf ping nslookup ip ifconfig route udhcpc grep readlink switch_root setsid cttyhack; do
    ln -sf busybox "$staging/bin/$applet"
done
cp "$SCRIPT_DIR/init" "$staging/init"
cp "$SCRIPT_DIR/net" "$staging/sbin/net"
chmod 0755 "$staging/init" "$staging/sbin/net"
printf '%s  /bin/busybox\n' "$busybox_sha256" > "$staging/etc/aos-inputs.sha256"
if [ ! -e "$staging/etc/aos-release" ]; then
    cat > "$staging/etc/aos-release" <<'EOF'
NAME="AOS Minimal VM"
ID=aos
VERSION_ID=minimal-vm
PRETTY_NAME="AOS minimal BusyBox disk root"
EOF
fi
if [ -e "$staging/sbin/init" ] || [ -L "$staging/sbin/init" ]; then
    if [ ! -x "$staging/sbin/init" ]; then
        die "provided rootfs has non-executable /sbin/init"
    fi
else
    cat > "$staging/sbin/init" <<'EOF'
#!/bin/sh
# Keep PID 1 on the AOS /init script after switch_root.
export AOS_DISK_INIT_ACTIVE=1
exec /init
EOF
    chmod 0755 "$staging/sbin/init"
fi
systemd_status=NOT_PROVIDED
if [ -x "$staging/usr/lib/systemd/systemd" ] || [ -x "$staging/lib/systemd/systemd" ]; then
    systemd_status=PROVIDED_UNVERIFIED
    [ "$(readlink "$staging/sbin/init")" = /usr/lib/systemd/systemd ] || \
        [ "$(readlink "$staging/sbin/init")" = /lib/systemd/systemd ] || \
        [ -x "$staging/sbin/init" ] || die "systemd rootfs needs an executable /sbin/init"
fi
printf 'AOS_DISK_ROOT=busybox\n' > "$staging/etc/aos-root"
printf 'AOS_DISK_SYSTEMD_STATUS=%s\n' "$systemd_status" > "$staging/etc/aos-systemd-status"
qemu-img create -f raw "$output" "${size_mib}M"
if ! mkfs.ext4 -F -q -L AOS_MINIMAL -d "$staging" "$output"; then
    rm -f "$output"
    die "mkfs.ext4 population failed"
fi
bundle_sha=$(sha256 "$bundle/SHA256SUMS")
cat > "$output.provenance.txt" <<EOF
AOS_DISK_FORMAT=1
created_utc=$(date -u +%Y-%m-%dT%H:%M:%SZ)
bundle=$bundle
bundle_manifest_sha256=$bundle_sha
busybox=$busybox
busybox_sha256=$busybox_sha256
rootfs_source=${rootfs:-NONE_BUSYBOX_ONLY}
rootfs_provenance=${rootfs_provenance:-explicit BusyBox from minimal-vm}
rootfs_systemd=$systemd_status
rootfs_systemd_verification=UNVERIFIED; no boot/runtime claim is made
filesystem=ext4
raw_base_write_policy=QEMU-snapshot-or-overlay-only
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
verify_manifest "$output.SHA256SUMS" "$(dirname -- "$output")"
printf 'Prepared ext4 image: %s (rootfs_systemd=%s)\n' "$output" "$systemd_status"
[ "$systemd_status" != PROVIDED_UNVERIFIED ] || \
    printf 'AOS_DISK_SYSTEMD_UNVERIFIED: explicit rootfs supplied; runtime boot remains UNVERIFIED\n' >&2

# Optional firmware payload: no OVMF or distro GRUB is discovered implicitly.
if [ -n "$uefi_output$uefi_dir$grub_efi$grub_sha256" ]; then
    [ -n "$uefi_output$uefi_dir$grub_efi$grub_sha256" ] || die "all --uefi-* and --grub-* options are required together"
    [ ! -e "$uefi_output" ] || die "UEFI output must not already exist: $uefi_output"
    [ ! -e "$uefi_dir" ] || die "UEFI directory must not already exist: $uefi_dir"
    verify_sha256 "$grub_sha256" "$grub_efi"
    require_cmd mkfs.fat
    require_cmd mmd
    require_cmd mcopy
    mkdir -p "$uefi_dir"
    cp "$bundle/bzImage" "$uefi_dir/bzImage"
    cp "$bundle/initramfs.cpio" "$uefi_dir/initramfs.cpio"
    cp "$bundle/config" "$uefi_dir/config"
    cp "$grub_efi" "$uefi_dir/grubx64.efi"
    cat > "$uefi_dir/grub.cfg" <<'EOF'
set timeout=0
serial --unit=0 --speed=115200
terminal_input serial
terminal_output serial
search --no-floppy --file --set=root /EFI/BOOT/grub.cfg
set prefix=($root)/EFI/BOOT
linux /bzImage console=ttyS0 root=/dev/vda rw panic=-1 rdinit=/init
initrd /initramfs.cpio
boot
EOF
    qemu-img create -f raw "$uefi_output" 64M
    mkfs.fat -F 32 "$uefi_output"
    mmd -i "$uefi_output" ::/EFI ::/EFI/BOOT
    mcopy -i "$uefi_output" "$grub_efi" ::/EFI/BOOT/GRUBX64.EFI
    mcopy -i "$uefi_output" "$uefi_dir/grub.cfg" ::/EFI/BOOT/grub.cfg
    mcopy -i "$uefi_output" "$uefi_dir/bzImage" ::/bzImage
    mcopy -i "$uefi_output" "$uefi_dir/initramfs.cpio" ::/initramfs.cpio
    cat > "$uefi_dir/provenance.txt" <<EOF
AOS_UEFI_FORMAT=1
kernel_efi_stub=CONFIG_EFI_STUB=y
grub_efi=$grub_efi
grub_sha256=$grub_sha256
ovmf_policy=explicit --ovmf-code and --ovmf-vars required at run time
verification=UNVERIFIED until OVMF smoke test passes
EOF
    python3 - "$uefi_dir" <<'PY'
import hashlib
import pathlib
import sys
root = pathlib.Path(sys.argv[1])
lines = []
for name in ["bzImage", "initramfs.cpio", "config", "grubx64.efi", "grub.cfg", "provenance.txt"]:
    path = root / name
    lines.append(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {name}\n")
(root / "SHA256SUMS").write_text("".join(lines), encoding="utf-8")
PY
    verify_manifest "$uefi_dir/SHA256SUMS" "$uefi_dir"
    python3 - "$uefi_output" "$uefi_dir/SHA256SUMS" <<'PY'
import hashlib
import pathlib
import sys
image = pathlib.Path(sys.argv[1])
digest = hashlib.sha256()
with image.open("rb") as stream:
    for chunk in iter(lambda: stream.read(1024 * 1024), b""):
        digest.update(chunk)
path = pathlib.Path(str(image) + ".SHA256SUMS")
path.write_text(f"{digest.hexdigest()}  {image.name}\n", encoding="utf-8")
PY
    verify_manifest "$uefi_output.SHA256SUMS" "$(dirname -- "$uefi_output")"
    printf 'Prepared UEFI payload directory and ESP: %s %s\n' "$uefi_dir" "$uefi_output"
fi

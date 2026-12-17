#!/bin/sh
# QEMU launcher. Every mode verifies artifact manifests before execution.
set -eu
SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/common.sh"

usage() {
    cat <<'EOF'
Usage: run-qemu.sh --mode direct-kernel --bundle DIR [--accel tcg|kvm] \
         [--hostfwd HOST:GUEST] [--qmp-socket PATH] [--dry-run]
       run-qemu.sh --mode disk --bundle DIR --disk IMAGE [--ack-systemd-unverified]
       run-qemu.sh --mode uefi --bundle DIR --disk IMAGE --uefi-disk ESP.raw \
         --uefi-dir DIR --ovmf-code FILE --ovmf-vars FILE
--mode direct-kernel is explicitly NOT a UEFI pass-through test.
--accel defaults to tcg for portability; kvm must be requested explicitly.
--qmp-socket accepts a new absolute Unix socket path for network fault injection.
All disk modes use QEMU -snapshot; the prepared base image is never written.
EOF
}

mode=
bundle=
disk=
hostfwd=
qmp_socket=
qemu=qemu-system-x86_64
memory=512
accel=tcg
dry_run=0
ack_systemd=0
uefi_disk=
uefi_dir=
ovmf_code=
ovmf_vars=
ovmf_code_sha256=
ovmf_vars_sha256=
while [ "$#" -gt 0 ]; do
    case $1 in
        --mode) [ "$#" -ge 2 ] || die "--mode needs a value"; mode=$2; shift 2 ;;
        --bundle) [ "$#" -ge 2 ] || die "--bundle needs a value"; bundle=$2; shift 2 ;;
        --disk) [ "$#" -ge 2 ] || die "--disk needs a value"; disk=$2; shift 2 ;;
        --uefi-disk) [ "$#" -ge 2 ] || die "--uefi-disk needs a value"; uefi_disk=$2; shift 2 ;;
        --uefi-dir) [ "$#" -ge 2 ] || die "--uefi-dir needs a value"; uefi_dir=$2; shift 2 ;;
        --ovmf-code) [ "$#" -ge 2 ] || die "--ovmf-code needs a value"; ovmf_code=$2; shift 2 ;;
        --ovmf-vars) [ "$#" -ge 2 ] || die "--ovmf-vars needs a value"; ovmf_vars=$2; shift 2 ;;
        --ovmf-code-sha256) [ "$#" -ge 2 ] || die "--ovmf-code-sha256 needs a value"; ovmf_code_sha256=$2; shift 2 ;;
        --ovmf-vars-sha256) [ "$#" -ge 2 ] || die "--ovmf-vars-sha256 needs a value"; ovmf_vars_sha256=$2; shift 2 ;;
        --hostfwd) [ "$#" -ge 2 ] || die "--hostfwd needs a value"; hostfwd=$2; shift 2 ;;
        --qmp-socket) [ "$#" -ge 2 ] || die "--qmp-socket needs a value"; qmp_socket=$2; shift 2 ;;
        --qemu) [ "$#" -ge 2 ] || die "--qemu needs a value"; qemu=$2; shift 2 ;;
        --memory) [ "$#" -ge 2 ] || die "--memory needs a value"; memory=$2; shift 2 ;;
        --accel) [ "$#" -ge 2 ] || die "--accel needs a value"; accel=$2; shift 2 ;;
        --ack-systemd-unverified) ack_systemd=1; shift ;;
        --dry-run) dry_run=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) die "unknown argument: $1" ;;
    esac
done
case $mode in direct-kernel|disk|uefi) ;; *) die "--mode must be direct-kernel, disk, or uefi" ;; esac
case $accel in tcg|kvm) ;; *) die "--accel must be tcg or kvm" ;; esac
[ -n "$bundle" ] || die "--bundle is required"
if [ -n "$qmp_socket" ]; then
    case $qmp_socket in /*) ;; *) die "--qmp-socket must be an absolute Unix socket path" ;; esac
    [ ! -e "$qmp_socket" ] && [ ! -L "$qmp_socket" ] || die "--qmp-socket path already exists: $qmp_socket"
fi
case $memory in *[!0-9]*|'') die "--memory must be numeric MiB" ;; esac
[ "$memory" -ge 128 ] || die "--memory must be at least 128 MiB"
require_cmd python3
require_bundle "$bundle"
bundle=$(CDPATH= cd -- "$bundle" && pwd)
if [ -n "$hostfwd" ]; then
    python3 - "$hostfwd" <<'PY'
import ipaddress
import re
import sys
text = sys.argv[1]
if not re.fullmatch(r"tcp::[0-9]+-[0-9.]+:[0-9]+", text):
    raise SystemExit("ERROR: --hostfwd requires tcp::HOSTPORT-GUESTADDR:GUESTPORT")
host, tail = text[5:].split("-", 1)
address, guest = tail.rsplit(":", 1)
ipaddress.IPv4Address(address)
if not (1 <= int(host) <= 65535 and 1 <= int(guest) <= 65535):
    raise SystemExit("ERROR: invalid hostfwd port")
PY
fi
net_arg=user,id=aosnet,model=virtio-net-pci
[ -z "$hostfwd" ] || net_arg="$net_arg,hostfwd=$hostfwd"
set -- -machine q35 -accel "$accel" -m "$memory" -nographic -monitor none \
    -no-reboot -nic "$net_arg"
[ -z "$qmp_socket" ] || set -- "$@" -qmp "unix:$qmp_socket,server=on,wait=off"
if [ "$mode" = direct-kernel ]; then
    [ ! -e "$disk" ] || die "direct-kernel does not accept a disk; use --mode disk"
    set -- "$@" -kernel "$bundle/bzImage" -initrd "$bundle/initramfs.cpio" \
        -append 'console=ttyS0 root=/dev/ram0 rdinit=/init panic=-1'
else
    [ -n "$disk" ] || die "--disk is required for disk/uefi modes"
    [ -f "$disk" ] || die "missing disk image: $disk"
    [ -f "$disk.SHA256SUMS" ] || die "missing disk manifest: $disk.SHA256SUMS"
    [ -f "$disk.provenance.txt" ] || die "missing disk provenance: $disk.provenance.txt"
    verify_image_manifest "$disk.SHA256SUMS" "$disk"
    grep -qx 'AOS_DISK_FORMAT=1' "$disk.provenance.txt" || die "unsupported disk provenance"
    if grep -qx 'rootfs_systemd=PROVIDED_UNVERIFIED' "$disk.provenance.txt"; then
        [ "$ack_systemd" -eq 1 ] || die "systemd rootfs is PROVIDED_UNVERIFIED; pass --ack-systemd-unverified only after review"
    elif ! grep -qx 'rootfs_systemd=NOT_PROVIDED' "$disk.provenance.txt"; then
        die "disk provenance lacks systemd verification status"
    fi
    set -- "$@" -drive "file=$disk,format=raw,if=virtio,snapshot=on"
    if [ "$mode" = disk ]; then
        [ -z "$uefi_disk$uefi_dir$ovmf_code$ovmf_vars$ovmf_code_sha256$ovmf_vars_sha256" ] || die "firmware inputs are only valid in uefi mode"
        set -- "$@" -kernel "$bundle/bzImage" -initrd "$bundle/initramfs.cpio" \
            -append 'console=ttyS0 root=/dev/vda rw panic=-1'
    else
        [ -n "$uefi_disk$uefi_dir$ovmf_code$ovmf_vars$ovmf_code_sha256$ovmf_vars_sha256" ] || die "uefi mode requires all firmware inputs and SHA256 values"
        for file in "$uefi_disk" "$ovmf_code" "$ovmf_vars"; do
            [ -f "$file" ] || die "missing UEFI input: $file"
        done
        verify_sha256 "$ovmf_code_sha256" "$ovmf_code"
        verify_sha256 "$ovmf_vars_sha256" "$ovmf_vars"
        [ -f "$uefi_disk.SHA256SUMS" ] || die "missing UEFI ESP manifest"
        verify_image_manifest "$uefi_disk.SHA256SUMS" "$uefi_disk"
        [ -f "$uefi_dir/SHA256SUMS" ] || die "missing UEFI payload manifest"
        verify_manifest "$uefi_dir/SHA256SUMS" "$uefi_dir"
        [ -f "$uefi_dir/grub.cfg" ] || die "missing reviewed UEFI grub.cfg"
        grep -q '^CONFIG_EFI_STUB=y' "$bundle/config" || die "kernel lacks CONFIG_EFI_STUB=y"
        if [ "$dry_run" -eq 1 ]; then
            vars_copy=$ovmf_vars
        else
            vars_copy=$(mktemp "${TMPDIR:-/tmp}/aos-ovmf-vars.XXXXXX")
            cp "$ovmf_vars" "$vars_copy"
            trap 'rm -f "$vars_copy"' EXIT HUP INT TERM
        fi
        set -- "$@" -drive "file=$uefi_disk,format=raw,if=virtio,readonly=on" \
            -drive "if=pflash,unit=0,format=raw,readonly=on,file=$ovmf_code" \
            -drive "if=pflash,unit=1,format=raw,file=$vars_copy"
    fi
fi
printf 'AOS_BOOT_MODE=%s\n' "$mode"
printf 'AOS_UEFI_PASS_THROUGH=%s\n' "$([ "$mode" = uefi ] && printf yes || printf 'no (direct-kernel/disk modes bypass firmware)')"
printf 'AOS_DISK_STATELESS=yes\n'
if [ "$dry_run" -eq 1 ]; then
    printf 'AOS_QEMU_COMMAND='
    printf '%s ' "$@"
    printf '\n'
    exit 0
fi
require_cmd "$qemu"
if "$qemu" "$@"; then
    status=0
else
    status=$?
fi
[ -z "${vars_copy:-}" ] || rm -f "$vars_copy"
[ -z "$qmp_socket" ] || [ ! -S "$qmp_socket" ] || rm -f "$qmp_socket"
exit "$status"

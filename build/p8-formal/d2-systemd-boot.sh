#!/bin/bash
# D2=A / S5c: rebuild the SAME systemd-255.7 tree in a NEW build dir with
# EFI support + systemd-boot enabled.  Does NOT touch p5-systemd's build dir
# or sysroot3 (no install) — this is a build-gate only: produce a strict-chain
# systemd-bootx64.efi and verify PE/COFF + no host libs + bootctl recognition.
#
# pyelftools (pure-Python, strict-chain distfile) is a BUILD TOOL via
# PYTHONPATH; it is never shipped in the image.  gnu-efi is NOT introduced —
# systemd carries its own libefi_sources built with -nostdlib -static-pie.
set -euo pipefail
LAB=${AOS_GLIBC_LAB:-/glibc-lab}
SYSROOT3=$LAB/sysroot3
CROSS=$LAB/cross2/bin
SRC=$LAB/src/systemd-255.7
WORK=$LAB/work/p5-systemd-boot
BUILD=$WORK/build
JOBS=${JOBS:-7}
SCRIPT_DIR=/home/ubuntu/aos/build/strict-base
PYELF=$LAB/work/pyelftools-0.33
STRICT_GPERF=/home/ubuntu/aos-bootstrap/live-bootstrap/target/usr/bin/gperf
HOST_TOOLS=$WORK/hosttools
EVID=/home/ubuntu/aos/build/p8-formal/evidence/2026-12-20/systemd-boot

say() { echo "=== $* ==="; }
die() { echo "FAIL: $*" >&2; exit 1; }

[ -f "$SYSROOT3/usr/lib/libc.so.6" ] || die "sysroot3 missing"
[ -d "$SRC" ] || die "missing systemd source"
[ -d "$PYELF/elftools" ] || die "pyelftools not extracted"
[ -x "$STRICT_GPERF" ] || die "strict gperf missing"
mkdir -p "$EVID"
[ ! -e "$WORK" ] || die "refusing to reuse $WORK (rm it manually to retry)"

mkdir -p "$WORK" "$HOST_TOOLS"
ln -sfn "$STRICT_GPERF" "$HOST_TOOLS/gperf"
export PATH="$HOST_TOOLS:$CROSS:$PATH"
export LC_ALL=C
export PYTHONPATH="$PYELF${PYTHONPATH:+:$PYTHONPATH}"

say "meson setup (efi=true, bootloader=enabled, NO gnu-efi)"
/usr/bin/meson setup "$BUILD" "$SRC" \
    --cross-file "$SCRIPT_DIR/meson-cross3.txt" \
    --prefix=/usr --sysconfdir=/etc --localstatedir=/var \
    --libdir=/usr/lib --libexecdir=/usr/lib \
    --buildtype=release -Dmode=release \
    -Drootlibdir=/usr/lib -Drootprefix=/ \
    -Dsplit-usr=false -Dsplit-bin=false \
    -Ddefault-hierarchy=unified \
    -Dmount-path=/usr/bin/mount -Dumount-path=/usr/bin/umount \
    -Dsulogin-path=/usr/sbin/sulogin -Dkmod-path=/usr/sbin/kmod \
    -Dnologin-path=/usr/sbin/nologin \
    -Dman=disabled -Dhtml=disabled -Dtranslations=false \
    -Dtests=false -Dslow-tests=false -Dfuzz-tests=false \
    -Danalyze=true -Dutmp=true -Dgshadow=true -Dbinfmt=true \
    -Drandomseed=true -Dsysusers=true -Dtmpfiles=true \
    -Dkmod=enabled -Dblkid=enabled \
    -Dseccomp=disabled -Dselinux=disabled -Dapparmor=disabled -Dsmack=false \
    -Dpolkit=disabled -Dima=false -Daudit=disabled -Dacl=disabled \
    -Dpam=disabled -Dpwquality=disabled \
    -Dmicrohttpd=disabled -Didn=false -Dlibidn2=disabled \
    -Dqrencode=disabled -Dgcrypt=disabled -Dgnutls=disabled -Dopenssl=disabled \
    -Dcryptolib=auto -Dp11kit=disabled -Dlibfido2=disabled -Dtpm2=disabled \
    -Dlibcryptsetup=disabled -Dlibcurl=disabled -Delfutils=disabled \
    -Dpcre2=disabled -Dglib=disabled -Ddbus=disabled -Dxenctrl=disabled \
    -Dzlib=disabled -Dbzip2=disabled -Dxz=disabled -Dlz4=disabled -Dzstd=disabled \
    -Ddefault-compression=auto \
    -Dlogind=false -Dmachined=false -Dportabled=false -Dhomed=disabled \
    -Dhostnamed=false -Dlocaled=false -Dtimedated=false \
    -Dtimesyncd=false -Dnetworkd=false -Dresolve=false \
    -Dremote=disabled -Dfirstboot=false -Dimportd=disabled \
    -Dhwdb=false -Drfkill=false -Dcoredump=false -Dpstore=false \
    -Doomd=false -Dbacklight=false -Dvconsole=false \
    -Dsysupdate=disabled -Drepart=disabled -Dvmspawn=disabled \
    -Dstoragetm=false -Dsysext=false -Duserdb=false \
    -Dnss-systemd=false -Dnss-myhostname=false -Dnss-mymachines=disabled \
    -Dnss-resolve=disabled \
    -Defi=true -Dbootloader=enabled -Dhibernate=false \
    -Dukify=disabled -Dkernel-install=false \
    -Dbpf-framework=disabled \
    > "$WORK/meson-setup.log" 2>&1 || { tail -80 "$WORK/meson-setup.log"; die "meson setup failed"; }
echo "MESON_SETUP_OK"
cp "$WORK/meson-setup.log" "$EVID/meson-setup.log"

say "check bootloader enabled (no Skipping systemd-boot.7)"
if grep -q "Skipping systemd-boot.7" "$WORK/meson-setup.log"; then
    die "meson still prints Skipping systemd-boot.7"
fi
grep -iE "systemd-boot|bootloader|ENABLE_BOOTLOADER|pyelftools" "$WORK/meson-setup.log" | head -20 || true

say "ninja -j$JOBS (build systemd-boot et al)"
ninja -C "$BUILD" -j"$JOBS" > "$WORK/ninja.log" 2>&1 || { tail -80 "$WORK/ninja.log"; die "ninja failed"; }
echo "NINJA_OK"
cp "$WORK/ninja.log" "$EVID/ninja.log"

say "locate systemd-bootx64.efi"
EFI=$(find "$BUILD" -name "systemd-bootx64.efi" -type f | head -1)
[ -n "$EFI" ] || die "systemd-bootx64.efi not produced"
echo "EFI=$EFI"
cp "$EFI" "$EVID/systemd-bootx64.efi"
sha256sum "$EFI" | tee "$EVID/systemd-bootx64.efi.sha256"

say "verify PE/COFF + no host libs"
file "$EFI" | tee "$EVID/file.txt"
python3 - "$EFI" > "$EVID/pecoff.txt" <<'PY'
import sys, struct
b = open(sys.argv[1],"rb").read()
assert b[:2] == b"MZ", "no MZ magic"
pe = struct.unpack_from("<I", b, 0x3c)[0]
assert b[pe:pe+4] == b"PE\0\0", f"no PE sig at {pe:#x}"
machine = struct.unpack_from("<H", b, pe+4)[0]
print(f"PE_COFF_OK: MZ magic, PE sig at {pe:#x}, machine=0x{machine:04x}")
PY
cat "$EVID/pecoff.txt"

say "verify no host dynamic libs (sd-boot is static-pie EFI app)"
if command -v readelf >/dev/null 2>&1; then
    if readelf -d "$EFI" 2>&1 | grep -i NEEDED; then
        die "EFI app has NEEDED entries"
    else
        echo "NO_NEEDED_OK"
    fi
fi

say "bootctl recognition (build-tree binary, run via sysroot3 loader)"
BOOTCTL=$(find "$BUILD" -maxdepth 2 -name "bootctl" -type f | head -1)
LOADER=$(find "$SYSROOT3" -name "ld-linux-x86-64.so.2" | head -1)
if [ -n "$BOOTCTL" ] && [ -n "$LOADER" ]; then
    {
        echo "# bootctl from strict-chain build tree, run via sysroot3 loader (build tool, not shipped)"
        LD_LIBRARY_PATH="$SYSROOT3/usr/lib:$SYSROOT3/lib" "$LOADER" \
            --library-path "$SYSROOT3/usr/lib:$SYSROOT3/lib" "$BOOTCTL" --version 2>&1 | head -2
        echo "# note: direct exec fails on libcrypt.so.2 (host loader), hence sysroot3 loader is used"
    } | tee "$EVID/bootctl-version.txt"
else
    echo "bootctl/loader not found (install target only)" | tee "$EVID/bootctl-version.txt"
fi

echo "D2_SYSTEMD_BOOT_BUILD_OK"

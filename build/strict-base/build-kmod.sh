#!/bin/bash
# T02: kmod 34.4 for the AOS strict base (modprobe/depmod/lsmod + libkmod).
#
# Compression and signature verification are switched off on purpose:
#   -Dzstd=disabled   no libzstd in the strict chain
#   -Dxz=disabled     no liblzma in the strict chain
#   -Dzlib=disabled   no zlib in the strict chain (modules ship uncompressed)
#   -Dopenssl=disabled  no OpenSSL; module signature *verification* is therefore
#                       off.  AOS accepts that trade-off: the kernel is built
#                       from the strict chain in the same tree and module
#                       signing would only add a second trust root (OpenSSL)
#                       that cannot itself be bootstrapped from hex0 yet.
#
# Source: kmod-34.4.tar.xz, sha256 pinned in pins/sources.lock and re-checked
# here before extraction.
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/../minimal-vm/common.sh"

LAB=${AOS_GLIBC_LAB:-/glibc-lab}
SYSROOT3=$LAB/sysroot3
CROSS=$LAB/cross2/bin
JOBS=${JOBS:-7}
WORK=$LAB/work/p5-kmod
TARBALL=${AOS_KMOD_TARBALL:-$HOME/aos-downloads/kmod-34.4.tar.xz}
PINNED=4c7942dda4793d08f975270322db582c9701438afd4d76ed9e6e7cf4094cb967

say() { echo "=== $* ==="; }

VERIFY_ONLY=0
case ${1:-} in
    --verify-only) VERIFY_ONLY=1 ;;
    '') ;;
    *) die "usage: $0 [--verify-only]" ;;
esac

[ -f "$SYSROOT3/usr/lib/libc.so.6" ] || die "sysroot3 missing; run build-glibc-pass3.sh first"
[ -f "$TARBALL" ] || die "missing kmod tarball: $TARBALL"
verify_sha256 "$PINNED" "$TARBALL"
if [ "$VERIFY_ONLY" -eq 1 ]; then
    [ -x "$SYSROOT3/usr/bin/kmod" ] || die "--verify-only: kmod was not installed"
else
    [ ! -e "$WORK" ] || die "refusing to reuse existing build dir $WORK (use --verify-only)"
    mkdir -p "$WORK"
    tar -C "$WORK" -xf "$TARBALL"
    [ -d "$WORK/kmod-34.4" ] || die "unexpected kmod tarball layout"
fi

export PATH=$CROSS:$PATH
export LC_ALL=C

if [ "$VERIFY_ONLY" -eq 0 ]; then
say "meson setup kmod 34.4 (cross, sysroot3)"
/usr/bin/meson setup "$WORK/build" "$WORK/kmod-34.4" \
    --cross-file "$SCRIPT_DIR/meson-cross3.txt" \
    --prefix=/usr \
    --libdir=/usr/lib \
    --sbindir=/usr/sbin \
    --buildtype=release \
    -Dzstd=disabled \
    -Dxz=disabled \
    -Dzlib=disabled \
    -Dopenssl=disabled \
    -Dmanpages=false \
    -Ddocs=false \
    -Dbuild-tests=false \
    -Dlogging=false \
    -Dmoduledir=/lib/modules \
    > "$WORK/meson-setup.log" 2>&1 || { tail -50 "$WORK/meson-setup.log"; die "kmod meson setup failed"; }
echo "MESON_SETUP_OK"
grep -E "^(zstd|xz|zlib|openssl|tools|moduledir)\b" "$WORK/build/meson-info/intro-buildoptions.json" 2>/dev/null | head -1 || true

say "ninja -j$JOBS"
ninja -C "$WORK/build" -j"$JOBS" > "$WORK/ninja.log" 2>&1 || { tail -50 "$WORK/ninja.log"; die "kmod build failed"; }
echo "NINJA_OK"

say "install kmod into sysroot3"
for artefact in "$SYSROOT3/usr/sbin/modprobe" "$SYSROOT3/usr/sbin/depmod" "$SYSROOT3/usr/lib/libkmod.so"; do
    [ ! -e "$artefact" ] || die "refusing to overwrite $artefact"
done
DESTDIR="$SYSROOT3" ninja -C "$WORK/build" install > "$WORK/install.log" 2>&1 \
    || { tail -50 "$WORK/install.log"; die "kmod install failed"; }
echo "INSTALL_OK"
ls -l "$SYSROOT3/usr/sbin"/{kmod,modprobe,depmod,insmod,rmmod,lsmod,modinfo} 2>&1 | head -10
ls -l "$SYSROOT3/usr/lib/libkmod.so"* 2>&1 | head -5
else
say "--verify-only: reusing the already installed kmod binaries"
[ -f "$WORK/install.log" ] || die "--verify-only: no install.log to verify"
echo "INSTALL_ALREADY_VERIFIED"
fi

# kmod installs modprobe/insmod/rmmod/lsmod as symlinks to /usr/bin/kmod.
say "assert kmod artefacts are pass3-clean"
python3 - "$SYSROOT3" <<'PY'
import pathlib
import subprocess
import sys

root = pathlib.Path(sys.argv[1])
targets = ["usr/bin/kmod", "usr/sbin/modprobe", "usr/sbin/depmod",
           "usr/sbin/insmod", "usr/sbin/rmmod", "usr/sbin/lsmod", "usr/sbin/modinfo"]
failures = []
for name in targets:
    path = root / name
    resolved = path.resolve()
    if not resolved.is_file():
        failures.append(f"{name}: missing")
        continue
    if b"glibc-lab" in resolved.read_bytes():
        failures.append(f"{name}: contains the string glibc-lab")
    dynamic = subprocess.run(["readelf", "-d", str(resolved)], text=True,
                             stdout=subprocess.PIPE, check=True).stdout
    for forbidden in ("libzstd", "liblzma", "libz.so", "libcrypto", "libssl"):
        if forbidden in dynamic:
            failures.append(f"{name}: NEEDED {forbidden} (compression/signature should be off)")
    comment = subprocess.run(["readelf", "-p", ".comment", str(resolved)], text=True,
                             stdout=subprocess.PIPE, check=True).stdout
    if "15.2.0" not in comment:
        failures.append(f"{name}: .comment is not GCC 15.2.0")
print(f"checked {len(targets)} artefacts")
if failures:
    for failure in failures:
        print("FAIL: " + failure)
    raise SystemExit(1)
print("kmod artefacts: no glibc-lab, no zstd/lzma/zlib/openssl, GCC 15.2.0")
PY

say "T02 kmod DONE"

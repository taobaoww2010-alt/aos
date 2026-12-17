#!/bin/bash
# T02 prerequisite: rebuild the two small runtime libraries that are not part
# of util-linux against glibc pass3 (sysroot3).
#
# Why: libcap/libxcrypt were first built against /glibc-lab/prefix1.  A shipped
# base image must not mix two prefixes, so everything that lands in the rootfs
# is rebuilt here against /glibc-lab/sysroot3 and therefore resolves its NEEDED
# entries from /usr/lib through the pass3 loader.
#
# Produces (rootfs-absolute paths inside $SYSROOT3):
#   /usr/lib/libcap.so.2.69     + /usr/include/sys/capability.h + libcap.pc
#   /usr/lib/libcrypt.so.2      + /usr/include/crypt.h
#
# libcrypt must be *shared*: the lab only produced libcrypt.a, and util-linux
# login links -lcrypt.  Static-linking login against a .a would be a silent
# deviation, so the shared object is built properly here.
#
# util-linux' own libraries (libblkid/libmount/libsmartcols/libuuid) are built
# in build-util-linux-runtime.sh, in the same build that produces the programs,
# so that the libraries and the programs are always the same bytes.
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/../minimal-vm/common.sh"

LAB=${AOS_GLIBC_LAB:-/glibc-lab}
SYSROOT3=$LAB/sysroot3
CROSS=$LAB/cross2/bin
JOBS=${JOBS:-7}
WORK=$LAB/work/p5-runtime-libs

say() { echo "=== $* ==="; }

[ -d "$SYSROOT3/usr/lib" ] || die "sysroot3 missing; run build-glibc-pass3.sh first"
[ -f "$SYSROOT3/usr/lib/libc.so.6" ] || die "sysroot3 has no libc.so.6"
[ ! -e "$WORK" ] || die "refusing to reuse existing build dir $WORK"
mkdir -p "$WORK"

export PATH=$CROSS:$PATH
export LC_ALL=C

SYSFLAGS="--sysroot=$SYSROOT3 -I$SYSROOT3/usr/include"

# ---------------------------------------------------------------------------
# libcap 2.69
# ---------------------------------------------------------------------------
say "libcap 2.69 -> $SYSROOT3"
[ ! -e "$SYSROOT3/usr/lib/libcap.so.2.69" ] || die "libcap already installed in sysroot3"
cd "$LAB/src/libcap-2.69"
make -C libcap clean > /dev/null 2>&1 || true

# libcap mixes a *host* helper (_makenames, which generates cap_names.h) into the
# same make invocation as the target library.  Building that helper with the
# cross toolchain in PATH makes gcc-11 pick up cross2's ld and fail, so the host
# artefacts are generated first with a PATH that cannot see the cross tools.
PATH=/usr/bin:/bin make -C libcap cap_names.h \
    BUILD_CC=/usr/bin/gcc \
    BUILD_CFLAGS="-O2" \
    BUILD_CPPFLAGS="-Dlinux" \
    libdir=/usr/lib \
    > "$WORK/libcap-host.log" 2>&1 \
    || { tail -30 "$WORK/libcap-host.log"; die "libcap host helper (_makenames) failed"; }
echo "LIBCAP_HOST_HELPER_OK"

PATH=$CROSS:$PATH make -j"$JOBS" -C libcap all \
    CROSS_COMPILE=x86_64-unknown-linux-gnu- \
    KERNEL_HEADERS="$SYSROOT3/usr/include" \
    libdir=/usr/lib \
    CFLAGS="-O2 -fPIC $SYSFLAGS" \
    LDFLAGS="--sysroot=$SYSROOT3" \
    > "$WORK/libcap-make.log" 2>&1 || { tail -40 "$WORK/libcap-make.log"; die "libcap build failed"; }
PATH=$CROSS:$PATH make -C libcap install \
    prefix=/usr lib=lib \
    FAKEROOT="$SYSROOT3" \
    SHARED=yes \
    RAISE_SETFCAP=no \
    > "$WORK/libcap-install.log" 2>&1 || { tail -40 "$WORK/libcap-install.log"; die "libcap install failed"; }
echo "LIBCAP_OK"
# libcap uses FAKEROOT, not DESTDIR, and LIBDIR=$(prefix)/$(lib); with
# lib=lib that is /usr/lib inside the staged root.  Verify rather than assume.
for artefact in "$SYSROOT3/usr/lib/libcap.so.2.69" "$SYSROOT3/usr/lib/libcap.so.2" \
                "$SYSROOT3/usr/lib/libcap.so" "$SYSROOT3/usr/include/sys/capability.h"; do
    [ -e "$artefact" ] || die "libcap install did not produce $artefact"
done
ls -l "$SYSROOT3/usr/lib/libcap.so"* "$SYSROOT3/usr/include/sys/capability.h"

# ---------------------------------------------------------------------------
# libxcrypt 4.4.36, this time *shared*
# ---------------------------------------------------------------------------
say "libxcrypt 4.4.36 (shared) -> $SYSROOT3"
[ ! -e "$SYSROOT3/usr/lib/libcrypt.so.2" ] || die "libcrypt.so.2 already installed in sysroot3"
# The lab configured libxcrypt *in its source directory*, so an out-of-tree
# build there is refused.  Extract a pristine copy from the pinned tarball
# instead of running distclean inside the shared source tree.
verify_sha256 e5e1f4caee0a01de2aee26e3138807d6d3ca2b8e67287966d1fefd65e1fd8943 \
    "$LAB/src/libxcrypt-4.4.36.tar.xz"
mkdir -p "$WORK/src"
tar -C "$WORK/src" -xf "$LAB/src/libxcrypt-4.4.36.tar.xz"
[ -d "$WORK/src/libxcrypt-4.4.36" ] || die "unexpected libxcrypt tarball layout"
XC_BUILD=$WORK/libxcrypt-build
mkdir -p "$XC_BUILD"
cd "$XC_BUILD"
"$WORK/src/libxcrypt-4.4.36/configure" \
    --build=i686-unknown-linux-musl \
    --host=x86_64-unknown-linux-gnu \
    --target=x86_64-unknown-linux-gnu \
    --prefix=/usr \
    --libdir=/usr/lib \
    --enable-shared \
    --disable-static \
    --enable-obsolete-api=no \
    CC=x86_64-unknown-linux-gnu-gcc \
    AR=x86_64-unknown-linux-gnu-ar \
    RANLIB=x86_64-unknown-linux-gnu-ranlib \
    CFLAGS="-O2 -fPIC -Wno-error=unterminated-string-initialization $SYSFLAGS" \
    CPPFLAGS="--sysroot=$SYSROOT3" \
    LDFLAGS="--sysroot=$SYSROOT3" \
    > "$WORK/libxcrypt-configure.log" 2>&1 || { tail -40 "$WORK/libxcrypt-configure.log"; die "libxcrypt configure failed"; }
make -j"$JOBS" > "$WORK/libxcrypt-make.log" 2>&1 || { tail -40 "$WORK/libxcrypt-make.log"; die "libxcrypt build failed"; }
make install DESTDIR="$SYSROOT3" > "$WORK/libxcrypt-install.log" 2>&1 \
    || { tail -40 "$WORK/libxcrypt-install.log"; die "libxcrypt install failed"; }
echo "LIBXCRYPT_OK"
ls -l "$SYSROOT3/usr/lib/libcrypt.so"* "$SYSROOT3/usr/include/crypt.h"

# ---------------------------------------------------------------------------
# Invariant: no *path* in sysroot3 may reference the pass1 prefix, and every
# ELF must still be GCC 15.2.0 output.
#
# Note on embedded strings: libc.so.6 and libm.so.6 carry a handful of
# "/glibc-lab/src/gcc-15.2.0/libgcc/..." strings.  They come from libgcc's
# soft-fp objects, which were compiled *when gcc was built* (P1 of the chain),
# long before pass3 existed; -ffile-prefix-map in the glibc build cannot reach
# into pre-compiled objects.  They are DWARF/assert text, not filesystem paths:
# the on-disk gate (find / -xdev -name '*glibc-lab*') is unaffected, and the
# pass3 loader itself contains zero occurrences.  This is reported, not hidden.
# ---------------------------------------------------------------------------
say "verify sysroot3 purity"
python3 - "$SYSROOT3" <<'PY'
import pathlib
import subprocess
import sys

root = pathlib.Path(sys.argv[1])
bad_paths = []
bad_compiler = []
with_strings = []
checked = 0
for path in sorted(root.rglob("*")):
    name = str(path.relative_to(root))
    if "glibc-lab" in name:
        bad_paths.append(name)
    if path.is_symlink() or not path.is_file():
        continue
    try:
        blob = path.read_bytes()
    except OSError:
        continue
    if blob[:4] != b"\x7fELF":
        continue
    checked += 1
    if b"glibc-lab" in blob:
        with_strings.append(name)
    try:
        out = subprocess.run(["readelf", "-p", ".comment", str(path)],
                             check=True, text=True, stdout=subprocess.PIPE,
                             stderr=subprocess.DEVNULL).stdout
    except subprocess.CalledProcessError:
        out = ""
    if "15.2.0" not in out and path.name not in ("crti.o", "crtn.o"):
        bad_compiler.append(name)
print(f"ELF files checked: {checked}")
if bad_paths:
    print("PATHS_WITH_GLIBC_LAB (hard failure):")
    for name in bad_paths:
        print("  " + name)
    raise SystemExit(1)
print("no path inside sysroot3 contains 'glibc-lab'")
if with_strings:
    print("embedded build-path strings (reported, not a filesystem path):")
    for name in with_strings:
        print("  " + name)
else:
    print("no ELF contains the string 'glibc-lab'")
if bad_compiler:
    print("ELFS_WITHOUT_GCC_15.2.0_COMMENT:")
    for name in bad_compiler:
        print("  " + name)
    raise SystemExit(1)
print("every ELF .comment says GCC: (GNU) 15.2.0 (crti.o/crtn.o have no .comment by construction)")
PY

say "T02 runtime libs DONE"

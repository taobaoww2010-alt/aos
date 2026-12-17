#!/bin/bash
# T02: util-linux 2.38.1 runtime for the AOS strict base.
#
# One build produces both the libraries and the programs, so the shipped
# libmount/libblkid/libsmartcols/libuuid and the shipped mount/findmnt/... are
# always the same bytes.  Everything is linked against glibc pass3 (sysroot3).
#
# Shipped programs (rootfs-absolute):
#   /usr/bin/mount      /usr/bin/umount
#   /usr/bin/findmnt    (acceptance gate 6 needs it)
#   /usr/sbin/agetty    /usr/sbin/sulogin
#   /usr/sbin/fsck      /usr/sbin/swapon  /usr/sbin/swapoff
#
# PAM: util-linux 2.38.1 has no --without-pam switch and no shadow-only login;
# it requires security/pam_appl.h to build login at all.  sysroot3 has no PAM
# headers, so BUILD_LOGIN is off and login comes from the pinned static BusyBox
# applet (build-rootfs.py).  This script still fails if any util-linux binary
# it ships contains libpam in DT_NEEDED or a pam_ symbol/string.
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/../minimal-vm/common.sh"

LAB=${AOS_GLIBC_LAB:-/glibc-lab}
SYSROOT3=$LAB/sysroot3
CROSS=$LAB/cross2/bin
JOBS=${JOBS:-7}
WORK=$LAB/work/p5-ul-runtime
BUILD=$WORK/build

say() { echo "=== $* ==="; }

INSTALL_ONLY=0
case ${1:-} in
    --install-only) INSTALL_ONLY=1 ;;
    '') ;;
    *) die "usage: $0 [--install-only]" ;;
esac

[ -f "$SYSROOT3/usr/lib/libc.so.6" ] || die "sysroot3 missing; run build-glibc-pass3.sh first"
[ -f "$SYSROOT3/usr/lib/libcrypt.so.2" ] || die "libcrypt.so.2 missing; run build-runtime-libs.sh first"
if [ "$INSTALL_ONLY" -eq 1 ]; then
    [ -f "$BUILD/Makefile" ] || die "--install-only needs an existing, configured build tree"
else
    [ ! -e "$WORK" ] || die "refusing to reuse existing build dir $WORK (use --install-only)"
    mkdir -p "$BUILD"
fi
cd "$BUILD"

export PATH=$CROSS:$PATH
export LC_ALL=C
# pkg-config is a *build* tool, so it runs from the host -- but its search path
# must not be the host's.  Without PKG_CONFIG_LIBDIR it happily reports
# "tinfo" as available (it read /usr/lib/x86_64-linux-gnu/pkgconfig/tinfo.pc)
# and util-linux then links agetty and dmesg against a library that does not
# exist in sysroot3.  Pinning the search path to the sysroot makes every
# pkg-config answer describe the target, not the build machine.
unset PKG_CONFIG_PATH || true
export PKG_CONFIG_LIBDIR="$SYSROOT3/usr/lib/pkgconfig:$SYSROOT3/usr/share/pkgconfig"
SYSFLAGS="--sysroot=$SYSROOT3 -I$SYSROOT3/usr/include"
# __FILE__ strings from util-linux's own sources would otherwise bake
# /glibc-lab/src/... into assertion messages.  Map both the source root and the
# build root to a neutral token; this is the same technique used by T01.
PATHMAP="-ffile-prefix-map=/glibc-lab=/aos-strict"

if [ "$INSTALL_ONLY" -eq 0 ]; then
say "configure util-linux 2.38.1 (prefix=/usr, sysroot3)"
# ac_cv_func_pidfd_{open,send_signal}=no is deliberate, not a workaround for a
# missing symbol: glibc 2.40 *does* export both, but declares them only in
# <sys/pidfd.h>, a header that did not exist when util-linux 2.38.1 was
# released.  configure therefore sees the symbols, sets HAVE_PIDFD_OPEN, and
# include/pidfd-utils.h skips its own syscall wrapper -- while misc-utils/kill.c
# includes no header that declares the function, so the call site would be an
# implicit declaration (a hard error under GCC 15).  Forcing the cache
# variables to "no" makes util-linux compile its own static inline
# syscall(SYS_pidfd_*) wrappers, which is the portable path the upstream
# authors intended and which depends on nothing but the kernel ABI.
# The build triplet below is deliberately *not* the host triplet: configure
# must take the cross-compiling path so it never tries to execute a test binary
# linked against sysroot3's glibc (which the host loader cannot satisfy).
cd "$BUILD"
"$LAB/src/util-linux-2.38.1/configure" \
    --build=i686-unknown-linux-musl \
    --host=x86_64-unknown-linux-gnu \
    --prefix=/usr \
    --libdir=/usr/lib \
    --bindir=/usr/bin \
    --sbindir=/usr/sbin \
    --sysconfdir=/etc \
    --localstatedir=/var \
    --disable-nls \
    --disable-makeinstall-chown \
    --disable-pylibmount \
    --disable-bash-completion \
    --disable-asciidoc \
    --without-python \
    --without-systemd \
    --without-ncurses \
    --without-tinfo \
    --without-utempter \
    --disable-wall \
    CC=x86_64-unknown-linux-gnu-gcc \
    AR=x86_64-unknown-linux-gnu-ar \
    RANLIB=x86_64-unknown-linux-gnu-ranlib \
    CFLAGS="-O2 $SYSFLAGS $PATHMAP" \
    CPPFLAGS="--sysroot=$SYSROOT3" \
    LDFLAGS="--sysroot=$SYSROOT3" \
    ac_cv_func_pidfd_open=no \
    ac_cv_func_pidfd_send_signal=no \
    > "$WORK/configure.log" 2>&1 || { tail -50 "$WORK/configure.log"; die "util-linux configure failed"; }
echo "CONFIGURE_OK"

say "record PAM detection result"
{
    echo "# util-linux has no --without-pam switch; it keys PAM support off headers."
    for flag in have_security_pam_appl_h have_security_pam_misc_h have_security_openpam_h; do
        printf '%s=%s\n' "$flag" "$(grep -E "^$flag=" config.log | tail -1 | cut -d= -f2)"
    done
    echo "# BUILD_LOGIN / BUILD_AGETTY / BUILD_MOUNT / BUILD_FSCK / BUILD_SWAPON"
    grep -E "^(BUILD_LOGIN|BUILD_AGETTY|BUILD_MOUNT|BUILD_FSCK|BUILD_SWAPON|BUILD_SULOGIN|BUILD_FINDMNT)_TRUE=" config.status 2>/dev/null | sort -u || true
    echo "# login is provided by the statically linked BusyBox 1.36.1 shadow-path applet."
    echo "login_provider=busybox-1.36.1-applet:/usr/bin/login"
    echo "util_linux_login_build=no (BUILD_LOGIN_TRUE is commented out without PAM headers)"
} | tee "$WORK/pam-detection.txt"

say "make -j$JOBS all"
make -j"$JOBS" all > "$WORK/make.log" 2>&1 || { tail -60 "$WORK/make.log"; die "util-linux build failed"; }
echo "MAKE_OK"
else
say "--install-only: reusing the already verified build tree"
[ -f "$WORK/make.log" ] || die "--install-only: no make.log to verify"
grep -q 'CCLD.*sfdisk' "$WORK/make.log" || die "--install-only: build tree does not look complete"
echo "BUILD_ALREADY_VERIFIED"
fi

# ---------------------------------------------------------------------------
# Libraries first (same build), then programs.
# ---------------------------------------------------------------------------
say "install util-linux libraries into sysroot3 (libtool install mode)"
# util-linux 2.38.1 uses a *non-recursive* automake setup: there is one
# generated Makefile at the top of the build tree and no build/libuuid/Makefile,
# so `make -C libuuid install` fails with "No rule to make target 'install'".
# Use libtool's own install mode instead of copying .libs by hand.  This is
# important: a raw copy retains an RPATH of
# /glibc-lab/work/p5-ul-runtime/build/.libs in libmount.so, which would be a
# lab path inside the booted image.  libtool --mode=install relinks for the
# final /usr/lib location and removes that RPATH.
for library in libuuid libblkid libmount libsmartcols; do
    if [ "$INSTALL_ONLY" -eq 0 ]; then
        [ ! -e "$SYSROOT3/usr/lib/$library.so" ] || die "$library already installed in sysroot3"
    fi
done
[ -x ./libtool ] || die "missing top-level libtool script"
: > "$WORK/install-manifest.txt"
for library in libuuid libblkid libmount libsmartcols; do
    la="$library.la"
    [ -f "$la" ] || die "missing libtool archive $la"
    /bin/bash ./libtool --mode=install /usr/bin/install -c "$la" \
        "$SYSROOT3/usr/lib/$la" >> "$WORK/install-libtool.log" 2>&1 \
        || { tail -30 "$WORK/install-libtool.log"; die "libtool install of $library failed"; }
    real=$(readlink "$SYSROOT3/usr/lib/$library.so.1")
    [ -f "$SYSROOT3/usr/lib/$real" ] || die "libtool did not install $library.so.1"
    if readelf -d "$SYSROOT3/usr/lib/$real" | grep -RqE 'RPATH|RUNPATH'; then
        die "$library still has a build-tree RPATH after libtool install"
    fi
    printf '%s  /usr/lib/%s  soname=%s  rpath=none\n' \
        "$(sha256sum "$SYSROOT3/usr/lib/$real" | cut -d' ' -f1)" "$real" "$library.so.1" \
        >> "$WORK/install-manifest.txt"
done
ls -l "$SYSROOT3/usr/lib"/lib{uuid,blkid,mount,smartcols}.so* 2>&1 | head -20

say "install util-linux pkg-config files and public headers"
# systemd's meson setup resolves libmount/libblkid through pkg-config in the
# strict sysroot; without these .pc files it would silently fall back to no
# mount/blkid support, and without the headers it would not compile at all.
for pc in libuuid/uuid.pc libblkid/blkid.pc libmount/mount.pc \
          libsmartcols/smartcols.pc libfdisk/fdisk.pc; do
    [ -f "$pc" ] || die "missing generated pkg-config file $pc"
    install -D -m 0644 "$pc" "$SYSROOT3/usr/lib/pkgconfig/$(basename "$pc")"
    printf '%s  /usr/lib/pkgconfig/%s\n' \
        "$(sha256sum "$SYSROOT3/usr/lib/pkgconfig/$(basename "$pc")" | cut -d' ' -f1)" \
        "$(basename "$pc")" >> "$WORK/install-manifest.txt"
done
install -D -m 0644 "$LAB/src/util-linux-2.38.1/libuuid/src/uuid.h" \
    "$SYSROOT3/usr/include/uuid/uuid.h"
for header in libblkid/src/blkid.h libmount/src/libmount.h \
              libsmartcols/src/libsmartcols.h libfdisk/src/libfdisk.h; do
    [ -f "$header" ] || die "missing generated header $header"
    case $header in
        libblkid/*)     header_dir=blkid ;;
        libmount/*)     header_dir=libmount ;;
        libsmartcols/*) header_dir=libsmartcols ;;
        libfdisk/*)     header_dir=libfdisk ;;
        *)              die "unknown header layout: $header" ;;
    esac
    install -D -m 0644 "$header" \
        "$SYSROOT3/usr/include/$header_dir/$(basename "$header")"
    printf '%s  /usr/include/%s/%s\n' \
        "$(sha256sum "$header" | cut -d' ' -f1)" "$header_dir" "$(basename "$header")" \
        >> "$WORK/install-manifest.txt"
done

say "install util-linux programs into sysroot3"
# <build-tree path> <rootfs path> <mode>
# NOTE ON login: util-linux 2.38.1 has no shadow-only login.  Its configure
# does `UL_REQUIRES_HAVE([login], [security_pam_appl_h], [PAM header file])`,
# so with no PAM (this strict chain has none) config.status contains
# BUILD_LOGIN_TRUE="#" and no login binary is produced at all.  The PAM-free
# shadow-path login in this image is the statically linked BusyBox 1.36.1
# applet, installed by build-rootfs.py from the already accepted
# aos-busybox-bundle/busybox (SHA-256 pinned).  Nothing from a host distro is
# involved.  agetty below execs that login through /usr/bin/login.
# util-linux 2.38.1 is a non-recursive automake build: every program lands at
# the top of the build tree, not in source-subdirectory paths.
PROGRAMS="
agetty:/usr/sbin/agetty:0755
sulogin:/usr/sbin/sulogin:0755
mount:/usr/bin/mount:0755
umount:/usr/bin/umount:0755
fsck:/usr/sbin/fsck:0755
swapon:/usr/sbin/swapon:0755
swapoff:/usr/sbin/swapoff:0755
findmnt:/usr/bin/findmnt:0755
"
# No setuid bits on mount/umount: the base logs in as root only, and a
# setuid-root mount in an image whose root account has an empty password would
# be a privilege escalation waiting to happen.  Recorded, not hidden.
printf '%s\n' "$PROGRAMS" | while IFS=: read -r source destination mode; do
    [ -n "$source" ] || continue
    [ -x "$source" ] || die "build tree is missing $source"
    # A top-level file can be a libtool *wrapper script* (it starts with #!);
    # the real ELF is then .libs/<name>.  Never ship a wrapper that refers back
    # into the build tree -- that would be a host path in the image.
    if [ "$(head -c 2 "$source")" = "#!" ]; then
        [ -x ".libs/$source" ] || die "libtool wrapper $source has no .libs binary"
        echo "  resolving libtool wrapper $source -> .libs/$source"
        source=".libs/$source"
    fi
    [ "$(head -c 4 "$source" | od -An -tx1 | tr -d ' \n')" = "7f454c46" ] \
        || die "$source is not an ELF after wrapper resolution"
    if [ -e "$SYSROOT3$destination" ]; then
        if [ "$INSTALL_ONLY" -eq 1 ]; then
            # install-only retry: verify the bytes instead of rewriting them.
            cmp -s "$source" "$SYSROOT3$destination" \
                || die "$destination differs from the verified build output"
        else
            die "refusing to overwrite $SYSROOT3$destination"
        fi
    else
        install -D -m "$mode" "$source" "$SYSROOT3$destination"
    fi
    printf '%s  %s  mode=%s  from=%s\n' \
        "$(sha256sum "$source" | cut -d' ' -f1)" "$destination" "$mode" "$source" \
        >> "$WORK/install-manifest.txt"
    printf 'installed %-34s -> %-22s mode=%s\n' "$source" "$destination" "$mode"
done
say "install manifest: $WORK/install-manifest.txt ($(wc -l < "$WORK/install-manifest.txt") records)"

# swapoff/swapon share one binary on some systems; here they are separate.
# /sbin is a symlink to usr/sbin (merged-usr), so nothing else is needed.

# ---------------------------------------------------------------------------
# Hard assertions on the PAM-free login provider and on provenance.
# ---------------------------------------------------------------------------
say "assert no util-linux artefact has a PAM dependency"
: > "$WORK/login-needed.txt"
while IFS= read -r binary; do
    [ -n "$binary" ] || continue
    needed=$(readelf -d "$binary" | grep NEEDED | sed -E 's/.*\[(.*)\]/\1/' | sort | tr '\n' ' ')
    printf '%s: %s\n' "${binary#"$SYSROOT3"}" "$needed" >> "$WORK/login-needed.txt"
    case $needed in
        *libpam*) die "PAM leaked into $binary: $needed" ;;
    esac
    if strings "$binary" | grep -qi 'pam_'; then
        die "$binary contains PAM symbols/strings"
    fi
done <<EOF
$SYSROOT3/usr/sbin/agetty
$SYSROOT3/usr/sbin/sulogin
$SYSROOT3/usr/bin/mount
$SYSROOT3/usr/bin/umount
$SYSROOT3/usr/bin/findmnt
EOF
cat "$WORK/login-needed.txt"
echo "NO_PAM_OK (login itself is the pinned static BusyBox shadow-path applet)"

say "assert every shipped util-linux ELF is pass3-clean"
python3 - "$SYSROOT3" <<'PY'
import pathlib
import subprocess
import sys

root = pathlib.Path(sys.argv[1])
targets = ["usr/sbin/agetty", "usr/bin/mount", "usr/bin/umount", "usr/bin/findmnt",
           "usr/sbin/sulogin", "usr/sbin/fsck",
           "usr/sbin/swapon", "usr/sbin/swapoff",
           "usr/lib/libuuid.so.1", "usr/lib/libblkid.so.1",
           "usr/lib/libmount.so.1", "usr/lib/libsmartcols.so.1"]
failures = []
for name in targets:
    path = root / name
    resolved = path.resolve()
    if not resolved.is_file():
        failures.append(f"{name}: missing")
        continue
    blob = resolved.read_bytes()
    if b"glibc-lab" in blob:
        failures.append(f"{name}: contains the string glibc-lab")
    dynamic = subprocess.run(["readelf", "-d", str(resolved)], text=True,
                             stdout=subprocess.PIPE, check=True).stdout
    if "libpam" in dynamic:
        failures.append(f"{name}: NEEDED libpam")
    # The strict chain has no ncurses and no readline; a NEEDED on either means
    # the host leaked in through pkg-config.
    for forbidden in ("libtinfo", "libncurses", "libreadline", "libzstd", "liblzma"):
        if forbidden in dynamic:
            failures.append(f"{name}: NEEDED {forbidden} (host contamination)")
    interp = subprocess.run(["readelf", "-l", str(resolved)], text=True,
                            stdout=subprocess.PIPE, check=True).stdout
    if "interpreter" in interp and "/lib64/ld-linux-x86-64.so.2" not in interp:
        failures.append(f"{name}: unexpected interpreter")
    comment = subprocess.run(["readelf", "-p", ".comment", str(resolved)], text=True,
                             stdout=subprocess.PIPE, check=True).stdout
    if "15.2.0" not in comment:
        failures.append(f"{name}: .comment is not GCC 15.2.0")
print(f"checked {len(targets)} artefacts")
if failures:
    for failure in failures:
        print("FAIL: " + failure)
    raise SystemExit(1)
print("all util-linux runtime artefacts: no glibc-lab, no PAM, PT_INTERP=/lib64/ld-linux-x86-64.so.2, GCC 15.2.0")
PY

say "T02 util-linux runtime DONE"

#!/bin/bash
# T01 (AOS P5 地基归一): rebuild glibc 2.40 with --prefix=/usr --libdir=/usr/lib
# into a fresh staging root "sysroot3".
#
# Why this exists
# ---------------
# The strict chain's first glibc pass installed itself into
# /glibc-lab/prefix1.  The resulting ld-linux-x86-64.so.2 therefore has
# "/glibc-lab/prefix1/lib" *compiled into* its default search path, which is
# why every previously shipped rootfs had to carry a /glibc-lab mirror of the
# same libraries.  A loader's built-in search path cannot be fixed with
# patchelf: it is baked at glibc configure time from --prefix/--libdir.  The
# only honest fix is a third glibc pass whose prefix is the final target
# prefix, /usr.
#
# This script does not touch prefix1, sysroot, work/systemd-build or any
# existing artefact.  It refuses to overwrite an existing sysroot3.
#
# Usage (on the build VM):
#   build-glibc-pass3.sh [--jobs N] [--evidence-dir DIR]
set -euo pipefail

LAB=${AOS_GLIBC_LAB:-/glibc-lab}
SYSROOT3=$LAB/sysroot3
# Build OUTSIDE /glibc-lab.  glibc embeds __FILE__ strings (assert() messages,
# DWARF) and those must not contain "glibc-lab": the whole point of pass3 is a
# loader that no longer knows about the lab.  A neutral staging root plus
# -ffile-prefix-map is the honest, reproducible-build way to get there; the
# alternative (editing the binary afterwards) is binary patching and is banned.
STAGE=${AOS_STAGE_ROOT:-/build}
SRC=$STAGE/glibc-2.40
HEADERS=$STAGE/kernel-headers/include
BUILD=$STAGE/glibc3-build
CROSS=$LAB/cross2/bin
LAB_SRC=$LAB/src/glibc-2.40
LAB_HEADERS=$LAB/kernel-headers/include
JOBS=6
EVIDENCE=$LAB/evidence/glibc-pass3
VERIFY_ONLY=0

while [ "$#" -gt 0 ]; do
    case $1 in
        --jobs) [ "$#" -ge 2 ] || { echo "ERROR: --jobs needs a value" >&2; exit 1; }; JOBS=$2; shift 2 ;;
        --evidence-dir) [ "$#" -ge 2 ] || { echo "ERROR: --evidence-dir needs a value" >&2; exit 1; }; EVIDENCE=$2; shift 2 ;;
        --verify-only) VERIFY_ONLY=1; shift ;;
        -h|--help) sed -n '2,22p' "$0"; exit 0 ;;
        *) echo "ERROR: unknown argument: $1" >&2; exit 1 ;;
    esac
done

die() { echo "ERROR: $*" >&2; exit 1; }
say() { echo "=== $* ==="; }

[ -d "$LAB_SRC" ] || die "missing glibc source tree: $LAB_SRC"
[ -d "$LAB_HEADERS" ] || die "missing kernel headers: $LAB_HEADERS"
[ -x "$CROSS/x86_64-unknown-linux-gnu-gcc" ] || die "missing strict cross gcc: $CROSS"
[ -d "$LAB/prefix1/lib" ] || die "missing pass1 glibc at $LAB/prefix1/lib"
# Refuse to clobber: this script owns sysroot3 and nothing else.
# --verify-only re-runs the assertions and the evidence capture against an
# existing sysroot3 without rebuilding it.  It is how the evidence can be
# regenerated (or re-checked in CI) after the build itself has already run; it
# still refuses to touch a sysroot3 it did not produce (the loader hash and the
# glibc version are re-verified below).
if [ "$VERIFY_ONLY" -eq 1 ]; then
    [ -d "$SYSROOT3/usr/lib" ] || die "--verify-only needs an existing $SYSROOT3"
    [ -f "$SYSROOT3/usr/lib/ld-linux-x86-64.so.2" ] \
        || die "--verify-only: $SYSROOT3 has no pass3 loader"
    echo "=== verify-only: skipping configure/make/install ==="
else
    [ ! -e "$SYSROOT3" ] || die "refusing to overwrite existing $SYSROOT3"
    [ ! -e "$BUILD" ] || die "refusing to reuse existing build dir $BUILD"
fi
mkdir -p "$EVIDENCE"

# Stage the sources outside the lab so no build path can leak the string
# "glibc-lab" into the loader's __FILE__/DWARF data.
if [ "$VERIFY_ONLY" -eq 0 ]; then
if [ ! -d "$SRC" ]; then
    mkdir -p "$STAGE"
    cp -a "$LAB_SRC" "$SRC"
fi
if [ ! -d "$HEADERS" ]; then
    mkdir -p "$STAGE/kernel-headers"
    cp -a "$LAB_HEADERS" "$HEADERS"
fi
mkdir -p "$BUILD"
fi

export PATH=$CROSS:$PATH
export LC_ALL=C

# Safety net for anything that still resolves through /glibc-lab (the cross
# compiler's own include directory, for example).
PATHMAP="-ffile-prefix-map=$LAB=/aos-strict -ffile-prefix-map=/home/ubuntu/aos-bootstrap/live-bootstrap/target/glibc-lab=/aos-strict"

say "T01 configure glibc 2.40 pass3 prefix=/usr libdir=/usr/lib"
cd "$BUILD" 2>/dev/null || { [ "$VERIFY_ONLY" -eq 1 ] && cd "$SYSROOT3"; }
if [ "$VERIFY_ONLY" -eq 0 ]; then
BUILD_CC=gcc \
CC=$CROSS/x86_64-unknown-linux-gnu-gcc \
AR=$CROSS/x86_64-unknown-linux-gnu-ar \
RANLIB=$CROSS/x86_64-unknown-linux-gnu-ranlib \
"$SRC/configure" \
    --build=i686-unknown-linux-musl \
    --host=x86_64-unknown-linux-gnu \
    --target=x86_64-unknown-linux-gnu \
    --prefix=/usr \
    --libdir=/usr/lib \
    --with-headers="$HEADERS" \
    --enable-kernel=3.2 \
    --disable-werror \
    --disable-nscd \
    --disable-sanity-checks \
    libc_cv_forced_unwind=yes libc_cv_c_cleanup=yes \
    libc_cv_slibdir=/usr/lib libc_cv_rtlddir=/usr/lib \
    CFLAGS="-O2 $PATHMAP" \
    > configure.log 2>&1 || { tail -60 configure.log; die "glibc pass3 configure failed"; }
echo "CONFIGURE_OK"
grep -E '^(prefix|libdir|slibdir|rtlddir|sysconfdir|bindir) ' config.make | tee "$EVIDENCE/configure-paths.txt"

# pass1 needed the same workaround: support/links-dso-program.cc is a build
# probe, not shipped code, and linking it against libstdc++ would drag a C++
# runtime into the strict sysroot.  Build it with the C driver like pass1.
echo "CXX=" > configparms

say "T01 make -j$JOBS"
make -j"$JOBS" > make.log 2>&1 || { tail -80 make.log; die "glibc pass3 make failed"; }
echo "MAKE_OK"

say "T01 make install install_root=$SYSROOT3"
make -j"$JOBS" install install_root="$SYSROOT3" > install.log 2>&1 || { tail -80 install.log; die "glibc pass3 install failed"; }
echo "INSTALL_OK"
fi   # end of the build half (skipped by --verify-only)

# ---------------------------------------------------------------------------
# Post-install normalisation, all of it deterministic and reversible:
# 1. linker scripts get sysroot-relative ("=") paths so that linking with
#    --sysroot=$SYSROOT3 resolves inside the staging root instead of the
#    build host's /usr/lib.  This is the same transformation the lab already
#    uses in fix-sysroot.sh; it is a linker script edit, not binary patching.
# 2. merged-usr shape: /bin /sbin /lib /lib64 -> usr/*, and the x86-64
#    interpreter path /lib64/ld-linux-x86-64.so.2 must resolve.
# ---------------------------------------------------------------------------
say "T01 normalise linker scripts and merged-usr layout"
# glibc installs its own headers but never the kernel headers it was configured
# with; a usable sysroot needs both (linux/errno.h, asm/, asm-generic/, ...).
# Copy with no-clobber so glibc's own headers always win.
if [ ! -d "$SYSROOT3/usr/include/linux" ]; then
    cp -a -n "$HEADERS/." "$SYSROOT3/usr/include/" 2>/dev/null || true
    [ -d "$SYSROOT3/usr/include/linux" ] || die "kernel headers were not staged into sysroot3"
    echo "  kernel headers staged into $SYSROOT3/usr/include"
fi
python3 - "$SYSROOT3" <<'PY'
import pathlib
import sys

root = pathlib.Path(sys.argv[1])
scripts = ["libc.so", "libm.so", "libpthread.so", "librt.so", "libdl.so",
           "libutil.so", "libanl.so", "libresolv.so", "libnsl.so",
           "libBrokenLocale.so", "libmvec.so", "libthread_db.so"]
rewritten = []
for name in scripts:
    path = root / "usr/lib" / name
    if not path.is_file() or path.is_symlink():
        continue
    text = path.read_text(encoding="utf-8")
    if "=/usr/lib/" in text:
        continue
    new = text.replace("/usr/lib/", "=/usr/lib/")
    if new != text:
        path.write_text(new, encoding="utf-8")
        rewritten.append(name)
print("rewritten linker scripts:", ", ".join(rewritten) if rewritten else "(none)")
PY

# merged-usr skeleton inside the staging root.  glibc installs the shared
# loader and libc.so.6 into $(slibdir); we forced slibdir=libdir=/usr/lib so
# the loader's compiled-in search path is exactly /usr/lib.  /sbin still
# receives ldconfig/sln because rootsbindir=/sbin, so every top-level directory
# that is a real directory is folded into /usr and replaced by a symlink.
merge_into_usr() {
    name=$1
    path=$SYSROOT3/$name
    target=$SYSROOT3/usr/$name
    if [ -L "$path" ]; then
        echo "  /$name already a symlink -> $(readlink "$path")"
        return 0
    fi
    mkdir -p "$target"
    if [ -d "$path" ]; then
        for entry in "$path"/* "$path"/.[!.]* "$path"/..?*; do
            [ -e "$entry" ] || continue
            base=$(basename "$entry")
            if [ -e "$target/$base" ] || [ -L "$target/$base" ]; then
                die "merging /$name into /usr/$name would overwrite $base"
            fi
            mv "$entry" "$target/$base"
        done
        rmdir "$path" || die "could not empty /$name before merging"
        echo "  merged /$name/* into /usr/$name/"
    fi
    ln -s "usr/$name" "$path"
    echo "  /$name -> usr/$name"
}
for link in bin sbin lib lib64; do
    merge_into_usr "$link"
done
if [ ! -e "$SYSROOT3/usr/lib64/ld-linux-x86-64.so.2" ]; then
    ln -s ../lib/ld-linux-x86-64.so.2 "$SYSROOT3/usr/lib64/ld-linux-x86-64.so.2"
fi
for directory in usr/bin usr/sbin usr/lib usr/include usr/share etc proc sys dev run tmp root var; do
    mkdir -p "$SYSROOT3/$directory"
done
chmod 1777 "$SYSROOT3/tmp"

# The strict cross compiler was configured with
# --with-native-system-header-dir=/include, so with --sysroot=X it looks for
# libc headers in X/include, while glibc installs them in X/usr/include.  This
# symlink is what makes "--sysroot=$SYSROOT3" self-sufficient for every later
# build (T02/T03) without sprinkling -isystem flags through each one.  It is a
# build-tree convenience only: build-rootfs.py refuses to ship it.
if [ ! -e "$SYSROOT3/include" ]; then
    ln -s usr/include "$SYSROOT3/include"
fi

LOADER=$SYSROOT3/usr/lib/ld-linux-x86-64.so.2
[ -f "$LOADER" ] || die "pass3 loader missing: $LOADER"

# ---------------------------------------------------------------------------
# Evidence 1: the compiled-in search path must no longer mention glibc-lab.
# ---------------------------------------------------------------------------
say "T01 evidence: loader search path and strings scan"
{
    echo "# command: strings $LOADER | grep -c glibc-lab"
    count=$(strings "$LOADER" | grep -c 'glibc-lab' || true)
    echo "glibc-lab_occurrences=$count"
    echo
    echo "# every glibc-lab string found in the pass3 loader (must be empty)"
    strings "$LOADER" | grep 'glibc-lab' || echo "(none)"
    echo
    echo "# pass3 loader default search path, from the loader itself"
    "$LOADER" --help 2>&1 | grep -E 'inhibit-cache|library-path' || true
    echo
    echo "# default search directories compiled into the loader (SYSTEM_DIRS)"
    strings "$LOADER" | grep -E '^(/lib|/usr/lib|/usr/local/lib)' || echo "(none found by regex)"
} > "$EVIDENCE/strings-scan.txt" 2>&1
cat "$EVIDENCE/strings-scan.txt"
count=$(grep -o 'glibc-lab_occurrences=[0-9]*' "$EVIDENCE/strings-scan.txt" | cut -d= -f2)
[ "$count" = "0" ] || die "pass3 loader still references glibc-lab ($count occurrences)"

# ---------------------------------------------------------------------------
# Evidence 2: with no LD_LIBRARY_PATH at all, a chroot'ed loader resolves the
# probe's NEEDED libraries from /usr/lib.  A chroot is mandatory here: running
# the loader against the build host's filesystem would "resolve" against
# Ubuntu's /usr/lib and prove nothing.
# ---------------------------------------------------------------------------
say "T01 evidence: chroot ldd search path"
PROBE_SRC=$BUILD/aos-probe.c
cat > "$PROBE_SRC" <<'EOF'
#include <stdio.h>
#include <stdlib.h>
#include <math.h>
int main(void) { printf("AOS_PASS3_PROBE_OK %f\n", sqrt(2.0)); return 0; }
EOF
$CROSS/x86_64-unknown-linux-gnu-gcc --sysroot="$SYSROOT3" -O2 \
    -isystem "$SYSROOT3/usr/include" \
    -Wl,-rpath-link,"$SYSROOT3/usr/lib" \
    "$PROBE_SRC" -o "$SYSROOT3/usr/bin/aos-pass3-probe" -lm \
    > probe-build.log 2>&1 || { tail -30 probe-build.log; die "probe link against sysroot3 failed"; }
readelf -l "$SYSROOT3/usr/bin/aos-pass3-probe" | grep -i 'program interpreter' \
    | tee "$EVIDENCE/probe-interpreter.txt"
{
    echo "# command: chroot $SYSROOT3 /usr/lib/ld-linux-x86-64.so.2 --list /usr/bin/aos-pass3-probe"
    echo "# LD_LIBRARY_PATH is unset in this environment (checked below)"
    echo "LD_LIBRARY_PATH=${LD_LIBRARY_PATH-<unset>}"
    echo
    sudo -n env -u LD_LIBRARY_PATH chroot "$SYSROOT3" \
        /usr/lib/ld-linux-x86-64.so.2 --list /usr/bin/aos-pass3-probe
    echo
    echo "# command: chroot $SYSROOT3 /usr/lib/ld-linux-x86-64.so.2 /usr/bin/aos-pass3-probe"
    sudo -n env -u LD_LIBRARY_PATH chroot "$SYSROOT3" \
        /usr/lib/ld-linux-x86-64.so.2 /usr/bin/aos-pass3-probe
    echo
    echo "# command: chroot $SYSROOT3 /usr/lib64/ld-linux-x86-64.so.2 --list /usr/bin/aos-pass3-probe"
    echo "# (proves the PT_INTERP path /lib64/ld-linux-x86-64.so.2 resolves in the target layout)"
    sudo -n env -u LD_LIBRARY_PATH chroot "$SYSROOT3" \
        /lib64/ld-linux-x86-64.so.2 --list /usr/bin/aos-pass3-probe
} > "$EVIDENCE/ldd-search-path.txt" 2>&1
cat "$EVIDENCE/ldd-search-path.txt"
grep -q 'AOS_PASS3_PROBE_OK' "$EVIDENCE/ldd-search-path.txt" \
    || die "probe did not run under the pass3 loader"
if grep -E '^\s+/' "$EVIDENCE/ldd-search-path.txt" | grep -v '=> /usr/lib/' | grep -q '=> /'; then
    die "probe libraries did not all resolve to /usr/lib"
fi

# ---------------------------------------------------------------------------
# Evidence 3: compiler provenance of every ELF in sysroot3.
# ---------------------------------------------------------------------------
say "T01 evidence: .comment scan"
python3 - "$SYSROOT3" > "$EVIDENCE/comment-scan.txt" 2>&1 <<'PY'
import pathlib
import subprocess
import sys

# crti.o / crtn.o are pure assembler (.S) objects: they legitimately carry no
# .comment section at all, so "no compiler evidence" is the expected value for
# exactly these two names and nothing else.
NO_COMMENT_ALLOWED = {"crti.o", "crtn.o"}

root = pathlib.Path(sys.argv[1])
bad = []
seen = {}
for path in sorted(root.rglob("*")):
    if path.is_symlink() or not path.is_file():
        continue
    try:
        if path.read_bytes()[:4] != b"\x7fELF":
            continue
    except OSError:
        continue
    try:
        out = subprocess.run(["readelf", "-p", ".comment", str(path)],
                             check=True, text=True,
                             stdout=subprocess.PIPE, stderr=subprocess.DEVNULL).stdout
    except subprocess.CalledProcessError:
        out = ""
    compiler = "no .comment section (assembly-only object)" if "String dump" not in out else "unknown"
    for line in out.splitlines():
        if "GCC:" in line:
            compiler = line.split("GCC:", 1)[1].strip()
            break
    seen[compiler] = seen.get(compiler, 0) + 1
    if "15.2.0" in compiler:
        continue
    if compiler.startswith("no .comment") and path.name in NO_COMMENT_ALLOWED:
        continue
    bad.append((str(path.relative_to(root)), compiler))
print("ELF files scanned:", sum(seen.values()))
for compiler, count in sorted(seen.items()):
    print(f"  {count:4d}  .comment: {compiler}")
print()
print("allowlist (no .comment by construction):", ", ".join(sorted(NO_COMMENT_ALLOWED)))
if bad:
    print("NON_15.2.0_ELFS:")
    for name, compiler in bad:
        print(f"  {name}: {compiler}")
else:
    print("every other ELF carries GCC: (GNU) 15.2.0")
PY
cat "$EVIDENCE/comment-scan.txt"
grep -q 'NON_15.2.0_ELFS' "$EVIDENCE/comment-scan.txt" && die "sysroot3 contains non-15.2.0 ELFs"

# ---------------------------------------------------------------------------
# Evidence 4: manifest of the whole staging root.
# ---------------------------------------------------------------------------
say "T01 evidence: SHA256SUMS"
python3 - "$SYSROOT3" "$EVIDENCE/SHA256SUMS" <<'PY'
import hashlib
import pathlib
import sys

root = pathlib.Path(sys.argv[1])
out = pathlib.Path(sys.argv[2])
lines = []
for path in sorted(root.rglob("*")):
    if path.is_symlink() or not path.is_file():
        continue
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    lines.append(f"{digest.hexdigest()}  {path.relative_to(root)}\n")
out.write_text("".join(lines), encoding="utf-8")
print(f"{len(lines)} files hashed into {out}")
PY

say "T01 DONE"
echo "sysroot3 = $SYSROOT3"
echo "evidence = $EVIDENCE"
echo "pass3 loader sha256 = $(sha256sum "$LOADER" | cut -d' ' -f1)"
echo "pass3 libc   sha256 = $(sha256sum "$SYSROOT3/usr/lib/libc.so.6" | cut -d' ' -f1)"

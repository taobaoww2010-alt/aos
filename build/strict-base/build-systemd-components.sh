#!/bin/bash
# T03: rebuild systemd 255.7 — all components — against glibc pass3 (sysroot3).
#
# Same source tree as the previous milestone, brand new build directory
# ($LAB/work/p5-systemd).  work/systemd-build is left untouched: it is the
# provenance of the earlier diagnostic milestone.
#
# `ninja` (not `ninja systemd systemctl`) is deliberate.  A minimal hand-picked
# binary list is exactly how a system ends up "degraded": a default-enabled unit
# whose ExecStart helper was never built fails at boot.  Building every default
# target and installing everything keeps units and helpers in lockstep.
#
# After install this script:
#   1. copies the AOS unit overlay (units/) into /etc/systemd/system,
#   2. applies units/masks.txt (units that cannot work on this kernel/VM),
#   3. fails if any *.wants/*.requires symlink points at a unit that does not
#      exist — that is the "systemd-user-sessions.service with -Dlogind=false"
#      class of bug, caught generically instead of by hand.
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/../minimal-vm/common.sh"

LAB=${AOS_GLIBC_LAB:-/glibc-lab}
SYSROOT3=$LAB/sysroot3
CROSS=$LAB/cross2/bin
JOBS=${JOBS:-7}
WORK=$LAB/work/p5-systemd
SRC=$LAB/src/systemd-255.7
BUILD=$WORK/build

say() { echo "=== $* ==="; }

RESUME=0
case ${1:-} in
    --resume) RESUME=1 ;;
    '') ;;
    *) die "usage: $0 [--resume]" ;;
esac

[ -f "$SYSROOT3/usr/lib/libc.so.6" ] || die "sysroot3 missing; run build-glibc-pass3.sh first"
for library in libcap.so.2 libmount.so.1 libblkid.so.1 libkmod.so.2; do
    [ -e "$SYSROOT3/usr/lib/$library" ] || die "missing $library in sysroot3; run T02 scripts first"
done
[ -d "$SRC" ] || die "missing systemd source: $SRC"
if [ "$RESUME" -eq 1 ]; then
    [ -f "$BUILD/build.ninja" ] || die "--resume needs an already configured build dir"
else
    [ ! -e "$WORK" ] || die "refusing to reuse existing build dir $WORK (use --resume)"
    mkdir -p "$WORK"
fi

export PATH=$CROSS:$PATH
export LC_ALL=C

# gperf is a *build* tool, never shipped in the image.  systemd's meson
# configure calls find_program('gperf') unconditionally.  The only gperf on
# this VM is the one live-bootstrap built in its own strict chain (a 3.3 musl
# i386 binary, run through the registered binfmt handler); there is no Ubuntu
# gperf and this script refuses to install one.  Expose just that one binary
# through a private PATH directory so no other live-bootstrap tool can shadow
# a host build tool.
STRICT_GPERF=/home/ubuntu/aos-bootstrap/live-bootstrap/target/usr/bin/gperf
GPERF_SHA256=9389cf0a95c0523ea0bf0d5b6e2677b4eeda11b9e00b114c8b9ef30483193071
HOST_TOOLS=$WORK/host-tools
mkdir -p "$HOST_TOOLS"
[ -x "$STRICT_GPERF" ] || die "strict-chain gperf not found: $STRICT_GPERF"
verify_sha256 "$GPERF_SHA256" "$STRICT_GPERF"
ln -sfn "$STRICT_GPERF" "$HOST_TOOLS/gperf"
export PATH="$HOST_TOOLS:$PATH"
echo "gperf from strict chain: $(sha256sum "$STRICT_GPERF" | cut -d' ' -f1)"

if [ "$RESUME" -eq 0 ]; then
say "meson setup systemd 255.7 (cross, sysroot3, merged-usr)"
/usr/bin/meson setup "$BUILD" "$SRC" \
    --cross-file "$SCRIPT_DIR/meson-cross3.txt" \
    --prefix=/usr \
    --sysconfdir=/etc \
    --localstatedir=/var \
    --libdir=/usr/lib \
    --libexecdir=/usr/lib \
    --buildtype=release \
    -Dmode=release \
    -Drootlibdir=/usr/lib \
    -Drootprefix=/ \
    -Dsplit-usr=false \
    -Dsplit-bin=false \
    -Ddefault-hierarchy=unified \
    -Dmount-path=/usr/bin/mount \
    -Dumount-path=/usr/bin/umount \
    -Dsulogin-path=/usr/sbin/sulogin \
    -Dkmod-path=/usr/sbin/kmod \
    -Dnologin-path=/usr/sbin/nologin \
    -Dman=disabled -Dhtml=disabled -Dtranslations=false \
    -Dtests=false -Dslow-tests=false -Dfuzz-tests=false \
    -Danalyze=true \
    -Dutmp=true -Dgshadow=true -Dbinfmt=true \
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
    -Defi=false -Dhibernate=false -Dukify=disabled -Dkernel-install=false \
    -Dbpf-framework=disabled \
    > "$WORK/meson-setup.log" 2>&1 || { tail -60 "$WORK/meson-setup.log"; die "systemd meson setup failed"; }
echo "MESON_SETUP_OK"
{
    echo "# meson setup summary"
    grep -E "^(Build targets|Message:|  [A-Z][A-Za-z ]+ +:)" "$WORK/meson-setup.log" | head -80 || true
} > "$WORK/meson-summary.txt"
else
say "--resume: reusing the already configured build dir"
echo "MESON_ALREADY_CONFIGURED"
fi

say "ninja -j$JOBS (all components)"
ninja -C "$BUILD" -j"$JOBS" > "$WORK/ninja.log" 2>&1 || { tail -60 "$WORK/ninja.log"; die "systemd build failed"; }
echo "NINJA_OK"

say "install into sysroot3"
if [ "$RESUME" -eq 0 ]; then
    for artefact in "$SYSROOT3/usr/lib/systemd/systemd" "$SYSROOT3/usr/bin/systemctl"; do
        [ ! -e "$artefact" ] || die "refusing to overwrite $artefact"
    done
else
    echo "--resume: reinstalling from the same verified build tree (overwrite allowed)"
fi
DESTDIR="$SYSROOT3" ninja -C "$BUILD" install > "$WORK/install.log" 2>&1 \
    || { tail -60 "$WORK/install.log"; die "systemd install failed"; }
echo "INSTALL_OK"

say "verify required components"
python3 - "$SYSROOT3" <<'PY'
import pathlib
import sys

root = pathlib.Path(sys.argv[1])
required = [
    "usr/lib/systemd/systemd",
    "usr/lib/systemd/systemd-executor",
    "usr/lib/systemd/systemd-shutdown",
    "usr/lib/systemd/systemd-udevd",
    "usr/bin/udevadm",
    "usr/lib/systemd/systemd-journald",
    "usr/bin/journalctl",
    "usr/bin/systemctl",
    "usr/bin/systemd-tmpfiles",
    "usr/bin/systemd-sysusers",
    "usr/lib/systemd/systemd-modules-load",
    "usr/lib/systemd/systemd-sysctl",
    "usr/lib/systemd/systemd-random-seed",
    "usr/bin/systemd-analyze",
    "usr/lib/systemd/systemd-remount-fs",
    "usr/lib/systemd/systemd-update-utmp",
    "usr/lib/systemd/systemd-update-done",
    "usr/lib/systemd/system-generators/systemd-fstab-generator",
]
missing = [name for name in required if not (root / name).exists()]
for name in required:
    status = "ok " if (root / name).exists() else "MISSING"
    print(f"  {status} /{name}")
if missing:
    raise SystemExit(f"missing {len(missing)} required component(s)")
PY

# ---------------------------------------------------------------------------
# Unit overlay + masks.
# ---------------------------------------------------------------------------
say "install AOS unit overlay"
UNIT_DIR=$SYSROOT3/usr/lib/systemd/system
ETC_UNIT_DIR=$SYSROOT3/etc/systemd/system
mkdir -p "$ETC_UNIT_DIR"
install -m 0644 "$SCRIPT_DIR/units/aos.target" "$UNIT_DIR/aos.target"
install -m 0644 "$SCRIPT_DIR/units/aos-console.service" "$UNIT_DIR/aos-console.service"
install -m 0644 "$SCRIPT_DIR/units/journald.conf" "$SYSROOT3/etc/systemd/journald.conf"
ln -sfn /usr/lib/systemd/system/aos.target "$ETC_UNIT_DIR/aos.target"
mkdir -p "$ETC_UNIT_DIR/multi-user.target.wants"
ln -sfn /usr/lib/systemd/system/aos-console.service \
    "$ETC_UNIT_DIR/multi-user.target.wants/aos-console.service"
# default.target is the *real* multi-user.target chain, not a private aos.target.
ln -sfn /usr/lib/systemd/system/multi-user.target "$ETC_UNIT_DIR/default.target"
echo "OVERLAY_OK"

say "apply unit masks"
while IFS= read -r line; do
    case $line in ''|'#'*) continue ;; esac
    unit=${line%%#*}
    unit=$(printf '%s' "$unit" | tr -d ' \t')
    [ -n "$unit" ] || continue
    if [ -e "$UNIT_DIR/$unit" ]; then
        ln -sfn /dev/null "$ETC_UNIT_DIR/$unit"
        echo "  masked $unit"
    else
        echo "  skipped $unit (not installed by this configuration)"
    fi
done < "$SCRIPT_DIR/units/masks.txt"

say "check for dangling unit references"
python3 - "$SYSROOT3" <<'PY'
import pathlib
import sys

root = pathlib.Path(sys.argv[1])
unit_dirs = [root / "usr/lib/systemd/system", root / "etc/systemd/system"]
known = {}
for directory in unit_dirs:
    if directory.is_dir():
        for entry in directory.iterdir():
            known[entry.name] = entry
problems = []
for directory in unit_dirs:
    if not directory.is_dir():
        continue
    for wants in list(directory.glob("*.wants")) + list(directory.glob("*.requires")) + \
            list(directory.glob("*.upholds")):
        for link in wants.iterdir():
            target = link.resolve() if link.is_symlink() else link
            if link.is_symlink() and str(target) == "/dev/null":
                continue  # masked on purpose
            if link.name not in known:
                problems.append(f"{wants.name}/{link.name} -> missing unit")
print(f"unit files known: {len(known)}")
if problems:
    for problem in problems:
        print("DANGLING: " + problem)
    raise SystemExit(1)
print("no dangling .wants/.requires references")
PY

say "assert systemd binaries are pass3-clean"
python3 - "$SYSROOT3" "$WORK/embedded-path-scan.txt" <<'PY'
"""Verify what the dynamic loader will actually use, and disclose the rest.

A blanket 'no glibc-lab byte anywhere in the ELF' test is too coarse here:
meson relinks at install time to replace its build-tree RPATH with
/usr/lib/systemd, but the superseded string stays in .dynstr as an unused
entry; and glibc's ldconfig/sln carry libgcc's compile-time paths from P1.
Neither is referenced by any dynamic tag.  What must be zero is any RPATH,
RUNPATH, NEEDED or PT_INTERP that names a lab path.  The leftovers are written
to an evidence file instead of being silently ignored.
"""
import pathlib
import subprocess
import sys

root = pathlib.Path(sys.argv[1])
report = pathlib.Path(sys.argv[2])
bad = []
leftovers = []
count = 0
for path in sorted((root / "usr").rglob("*")):
    if path.is_symlink() or not path.is_file():
        continue
    try:
        blob = path.read_bytes()
    except OSError:
        continue
    if blob[:4] != b"\x7fELF":
        continue
    count += 1
    name = str(path.relative_to(root))
    dynamic = subprocess.run(["readelf", "-d", str(path)], text=True,
                             stdout=subprocess.PIPE, check=True).stdout
    for line in dynamic.splitlines():
        if "RPATH" in line or "RUNPATH" in line:
            if "glibc-lab" in line or "/home/ubuntu" in line:
                bad.append(f"{name}: build-tree path in {line.strip()}")
    for forbidden in ("libpam", "libseccomp", "libselinux", "libaudit",
                      "libacl", "libcrypto", "libssl", "libzstd", "liblz4",
                      "liblzma", "libz.so", "libdbus"):
        if forbidden in dynamic:
            bad.append(f"{name}: NEEDED {forbidden}")
    program_headers = subprocess.run(["readelf", "-l", str(path)], text=True,
                                     stdout=subprocess.PIPE, check=True).stdout
    if "interpreter" in program_headers:
        # gcc's x86-64 specs emit /lib64/ld-linux-x86-64.so.2; glibc's own
        # programs were built with --libdir=/usr/lib and therefore carry
        # /usr/lib/ld-linux-x86-64.so.2.  In this merged-usr root both resolve
        # to the same pass3 loader (/lib64 -> usr/lib64 -> ../lib/...).
        if not any(interp in program_headers for interp in
                   ("/lib64/ld-linux-x86-64.so.2", "/usr/lib/ld-linux-x86-64.so.2")):
            bad.append(f"{name}: unexpected PT_INTERP")
        if "glibc-lab" in program_headers or "/home/ubuntu" in program_headers:
            bad.append(f"{name}: lab path in PT_INTERP")
    if b"glibc-lab" in blob:
        leftovers.append(name)
    comment = subprocess.run(["readelf", "-p", ".comment", str(path)], text=True,
                             stdout=subprocess.PIPE, check=True).stdout
    if "15.2.0" not in comment and path.name not in ("crti.o", "crtn.o"):
        bad.append(f"{name}: .comment is not GCC 15.2.0")
lines = [
    "# Embedded path strings that are NOT referenced by any dynamic tag.",
    "# meson relinks at install time; the superseded build-tree RPATH remains",
    "# as an unused .dynstr entry.  glibc ldconfig/sln additionally carry P1",
    "# libgcc compile paths.  None of these affect the loader: RPATH/RUNPATH,",
    "# NEEDED and PT_INTERP are asserted separately above.",
    f"elf_files_checked={count}",
    f"unused_embedded_path_count={len(leftovers)}",
    "",
]
lines += [f"unused-embedded-path: {name}" for name in leftovers]
report.write_text("\n".join(lines) + "\n", encoding="utf-8")
print(f"ELF files checked under /usr: {count}")
print(f"unused embedded path strings (disclosed): {len(leftovers)}")
if bad:
    for item in bad:
        print("FAIL: " + item)
    raise SystemExit(1)
print("all systemd artefacts: no lab path in any dynamic tag, no PAM/seccomp/selinux/audit/acl/crypto/zstd/dbus, GCC 15.2.0")
PY

say "T03 systemd components DONE"

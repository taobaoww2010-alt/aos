#!/bin/bash
# P6-T1: rebuild systemd 255.7 with networkd enabled, in a brand new build dir.
#
# The meson option matrix is copied byte-for-byte from the accepted P5 build
# except for the single required change -Dnetworkd=false -> -Dnetworkd=true.
# resolved stays false (no openssl/gnutls, no nss-resolve).  The P5 sysroot,
# P5 build dirs, P5 images and every previously accepted tree are read-only.
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/../minimal-vm/common.sh"

LAB=${AOS_GLIBC_LAB:-/glibc-lab}
SYSROOT3=$LAB/sysroot3
SYSROOT_P6=$LAB/sysroot-p6
CROSS=$LAB/cross2/bin
WORK=$LAB/work/p6-systemd
SRC=$LAB/src/systemd-255.7
TARBALL=$LAB/src/systemd-255.7.tar.gz
BUILD=$WORK/build
JOBS=${JOBS:-7}
DATE=$(date -u +%F)
EVIDENCE=$SCRIPT_DIR/evidence/$DATE/t1-systemd

SYSTEMD_SHA256=38e74f77bc47b1f75c8df5e3cac5038d2b481c1bdff2ec1376b8fcfad1e6e1c2
STRICT_GPERF=/home/ubuntu/aos-bootstrap/live-bootstrap/target/usr/bin/gperf
GPERF_SHA256=9389cf0a95c0523ea0bf0d5b6e2677b4eeda11b9e00b114c8b9ef30483193071

say() { echo "=== $* ==="; }

RESUME=0
case ${1:-} in
    --resume) RESUME=1 ;;
    '') ;;
    *) die "usage: $0 [--resume]" ;;
esac

for path in "$SYSROOT3/usr/lib/libc.so.6" "$SRC/meson.build" "$TARBALL"; do
    [ -e "$path" ] || die "missing prerequisite: $path"
done
verify_sha256 "$SYSTEMD_SHA256" "$TARBALL"
verify_sha256 "$GPERF_SHA256" "$STRICT_GPERF"
[ -x "$STRICT_GPERF" ] || die "strict-chain gperf is not executable"

if [ "$RESUME" -eq 0 ]; then
    [ ! -e "$SYSROOT_P6" ] || die "refusing to reuse existing sysroot $SYSROOT_P6 (use --resume)"
    [ ! -e "$WORK" ] || die "refusing to reuse existing build dir $WORK (use --resume)"
    say "copying sysroot3 to the isolated P6 sysroot"
    cp -a "$SYSROOT3" "$SYSROOT_P6"
    mkdir -p "$WORK"
else
    [ -d "$SYSROOT_P6" ] || die "--resume needs an existing $SYSROOT_P6"
    [ -f "$BUILD/build.ninja" ] || die "--resume needs an already configured $BUILD"
fi
mkdir -p "$EVIDENCE"

export PATH="$CROSS:$PATH"
export LC_ALL=C
HOST_TOOLS=$WORK/host-tools
mkdir -p "$HOST_TOOLS"
ln -sfn "$STRICT_GPERF" "$HOST_TOOLS/gperf"
export PATH="$HOST_TOOLS:$PATH"

say "meson setup (P5 matrix with networkd=true, resolve=false)"
MESON_ARGS=(
    --cross-file "$SCRIPT_DIR/meson-cross-p6.txt"
    --prefix=/usr --sysconfdir=/etc --localstatedir=/var
    --libdir=/usr/lib --libexecdir=/usr/lib
    --buildtype=release -Dmode=release
    -Drootlibdir=/usr/lib -Drootprefix=/ -Dsplit-usr=false -Dsplit-bin=false
    -Ddefault-hierarchy=unified
    -Dmount-path=/usr/bin/mount -Dumount-path=/usr/bin/umount
    -Dsulogin-path=/usr/sbin/sulogin -Dkmod-path=/usr/sbin/kmod
    -Dnologin-path=/usr/sbin/nologin
    -Dman=disabled -Dhtml=disabled -Dtranslations=false
    -Dtests=false -Dslow-tests=false -Dfuzz-tests=false -Danalyze=true
    -Dutmp=true -Dgshadow=true -Dbinfmt=true
    -Drandomseed=true -Dsysusers=true -Dtmpfiles=true
    -Dkmod=enabled -Dblkid=enabled
    -Dseccomp=disabled -Dselinux=disabled -Dapparmor=disabled -Dsmack=false
    -Dpolkit=disabled -Dima=false -Daudit=disabled -Dacl=disabled
    -Dpam=disabled -Dpwquality=disabled
    -Dmicrohttpd=disabled -Didn=false -Dlibidn2=disabled
    -Dqrencode=disabled -Dgcrypt=disabled -Dgnutls=disabled -Dopenssl=disabled
    -Dcryptolib=auto -Dp11kit=disabled -Dlibfido2=disabled -Dtpm2=disabled
    -Dlibcryptsetup=disabled -Dlibcurl=disabled -Delfutils=disabled
    -Dpcre2=disabled -Dglib=disabled -Ddbus=disabled -Dxenctrl=disabled
    -Dzlib=disabled -Dbzip2=disabled -Dxz=disabled -Dlz4=disabled -Dzstd=disabled
    -Ddefault-compression=auto
    -Dlogind=false -Dmachined=false -Dportabled=false -Dhomed=disabled
    -Dhostnamed=false -Dlocaled=false -Dtimedated=false
    -Dtimesyncd=false -Dnetworkd=true -Dresolve=false
    -Dremote=disabled -Dfirstboot=false -Dimportd=disabled
    -Dhwdb=false -Drfkill=false -Dcoredump=false -Dpstore=false
    -Doomd=false -Dbacklight=false -Dvconsole=false
    -Dsysupdate=disabled -Drepart=disabled -Dvmspawn=disabled
    -Dstoragetm=false -Dsysext=false -Duserdb=false
    -Dnss-systemd=false -Dnss-myhostname=false -Dnss-mymachines=disabled
    -Dnss-resolve=disabled
    -Defi=false -Dhibernate=false -Dukify=disabled -Dkernel-install=false
    -Dbpf-framework=disabled
)
printf '%s\n' "${MESON_ARGS[@]}" > "$EVIDENCE/meson-args.txt"
if [ "$RESUME" -eq 0 ]; then
    /usr/bin/meson setup "$BUILD" "$SRC" "${MESON_ARGS[@]}" \
        > "$WORK/meson-setup.log" 2>&1 \
        || { tail -60 "$WORK/meson-setup.log"; die "P6 systemd meson setup failed"; }
    echo "MESON_SETUP_OK"
else
    echo "MESON_ALREADY_CONFIGURED"
fi

say "ninja -j$JOBS (all components, same policy as P5)"
ninja -C "$BUILD" -j"$JOBS" > "$WORK/ninja.log" 2>&1 \
    || { tail -60 "$WORK/ninja.log"; die "P6 systemd build failed"; }
echo "NINJA_OK"

say "install into the isolated P6 sysroot"
DESTDIR="$SYSROOT_P6" ninja -C "$BUILD" install > "$WORK/install.log" 2>&1 \
    || { tail -60 "$WORK/install.log"; die "P6 systemd install failed"; }
echo "INSTALL_OK"

say "re-apply the P5 AOS unit overlay and masks (read-only source)"
P5_UNITS=$SCRIPT_DIR/../strict-base/units
UNIT_DIR=$SYSROOT_P6/usr/lib/systemd/system
ETC_UNIT_DIR=$SYSROOT_P6/etc/systemd/system
mkdir -p "$ETC_UNIT_DIR"
install -m 0644 "$P5_UNITS/aos.target" "$UNIT_DIR/aos.target"
install -m 0644 "$P5_UNITS/aos-console.service" "$UNIT_DIR/aos-console.service"
install -m 0644 "$P5_UNITS/journald.conf" "$SYSROOT_P6/etc/systemd/journald.conf"
ln -sfn /usr/lib/systemd/system/aos.target "$ETC_UNIT_DIR/aos.target"
mkdir -p "$ETC_UNIT_DIR/multi-user.target.wants"
ln -sfn /usr/lib/systemd/system/aos-console.service \
    "$ETC_UNIT_DIR/multi-user.target.wants/aos-console.service"
ln -sfn /usr/lib/systemd/system/multi-user.target "$ETC_UNIT_DIR/default.target"
while IFS= read -r line; do
    case $line in ''|'#'*) continue ;; esac
    unit=${line%%#*}
    unit=$(printf '%s' "$unit" | tr -d ' \t')
    [ -n "$unit" ] || continue
    if [ -e "$UNIT_DIR/$unit" ]; then
        ln -sfn /dev/null "$ETC_UNIT_DIR/$unit"
        echo "  masked $unit"
    else
        echo "  skipped $unit"
    fi
done < "$P5_UNITS/masks.txt"
echo "OVERLAY_OK"

say "verify networkd artefacts and record provenance"
python3 - "$SYSROOT_P6" "$EVIDENCE" "$SYSTEMD_SHA256" "$GPERF_SHA256" <<'PY'
import datetime as dt
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

root = Path(sys.argv[1])
evidence = Path(sys.argv[2])
systemd_sha = sys.argv[3]
gperf_sha = sys.argv[4]

required = [
    "usr/lib/systemd/systemd-networkd",
    "usr/bin/networkctl",
    "usr/lib/systemd/systemd-networkd-wait-online",
    "usr/lib/systemd/system/systemd-networkd.service",
    "usr/lib/systemd/system/systemd-networkd.socket",
    "usr/lib/systemd/system/network-online.target",
    "usr/lib/systemd/system/systemd-networkd-wait-online.service",
]
missing = [name for name in required if not (root / name).exists()]
for name in required:
    print(f"  {'ok ' if (root / name).exists() else 'MISSING'} /{name}")
if missing:
    raise SystemExit(f"missing {len(missing)} required networkd artefact(s)")


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def readelf(path: Path, *args: str) -> str:
    return subprocess.run(["readelf", *args, str(path)], check=True, text=True,
                          stdout=subprocess.PIPE).stdout


records = []
problems = []
for relative in required[:3]:
    path = root / relative
    if path.is_symlink() or not path.is_file():
        continue
    dynamic = readelf(path, "-d")
    headers = readelf(path, "-l")
    comment = readelf(path, "-p", ".comment")
    runpath = re.findall(r"\((?:RPATH|RUNPATH)\).*?\[(.*?)\]", dynamic)
    interp = re.findall(r"Requesting program interpreter: (.*?)\]", headers)
    needed = re.findall(r"\(NEEDED\).*?\[(.*?)\]", dynamic)
    if "glibc-lab" in dynamic + headers or "/home/ubuntu" in dynamic + headers:
        problems.append(f"{relative}: lab path in dynamic tags")
    if any("glibc-lab" in item or "/home/ubuntu" in item for item in runpath):
        problems.append(f"{relative}: lab path in RPATH/RUNPATH")
    if interp and interp[0] not in ("/lib64/ld-linux-x86-64.so.2",
                                    "/usr/lib/ld-linux-x86-64.so.2"):
        problems.append(f"{relative}: unexpected PT_INTERP {interp[0]}")
    if "15.2.0" not in comment:
        problems.append(f"{relative}: .comment is not GCC 15.2.0")
    records.append({
        "path": "/" + relative,
        "sha256": sha256(path),
        "interpreter": interp[0] if interp else None,
        "runpath": runpath,
        "needed": needed,
        "compiler": next((line.strip() for line in comment.splitlines()
                          if "GCC:" in line), "unknown"),
    })
    print(f"  CHECK {relative}: sha256={records[-1]['sha256'][:16]}... "
          f"interp={records[-1]['interpreter']} runpath={runpath}")

if problems:
    for problem in problems:
        print("FAIL: " + problem, file=sys.stderr)
    raise SystemExit(1)

provenance = {
    "format": "AOS_P6_SYSTEMD_NETWORKD_FORMAT=1",
    "created_utc": dt.datetime.now(dt.timezone.utc).isoformat(),
    "phase": "P6 网络闭环 / T1 systemd-networkd",
    "source": "systemd-255.7.tar.gz",
    "source_sha256": systemd_sha,
    "build_dir": str(root.parent / "work/p6-systemd/build"),
    "sysroot": str(root),
    "meson_args_file": "meson-args.txt",
    "single_option_change_from_p5": "-Dnetworkd=false -> -Dnetworkd=true",
    "resolved": "disabled (unchanged from P5)",
    "bpf": "DEFERRED / UNVERIFIED: -Dbpf-framework=disabled, unchanged from P5",
    "build_tools": {"gperf": gperf_sha, "gperf_provider": "strict-chain live-bootstrap"},
    "artefacts": records,
    "host_binaries_in_image": "none",
}
(evidence / "provenance.json").write_text(
    json.dumps(provenance, indent=2) + "\n", encoding="utf-8")
lines = []
for path in sorted(evidence.rglob("*")):
    if path.is_file() and path.name != "SHA256SUMS" and path.suffix != ".sock":
        lines.append(f"{sha256(path)}  {path.relative_to(evidence)}\n")
(evidence / "SHA256SUMS").write_text("".join(lines), encoding="utf-8")
print(f"T1 provenance covers {len(records)} ELF artefacts; evidence files {len(lines)}")
PY

for log in meson-setup.log ninja.log install.log; do
    cp "$WORK/$log" "$EVIDENCE/$log"
done
# Refresh the manifest now that the copied logs are included.
python3 - "$EVIDENCE" <<'PY'
import hashlib
import pathlib
import sys
evidence = pathlib.Path(sys.argv[1])
lines = []
for path in sorted(evidence.rglob("*")):
    if path.is_file() and path.name != "SHA256SUMS":
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        lines.append(f"{digest}  {path.relative_to(evidence)}\n")
(evidence / "SHA256SUMS").write_text("".join(lines), encoding="utf-8")
print(f"EVIDENCE_MANIFEST_OK {len(lines)}")
PY

say "P6-T1 DONE"

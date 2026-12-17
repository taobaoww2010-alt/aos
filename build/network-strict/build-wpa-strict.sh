#!/bin/bash
# P6-T2: build libnl 3.2.25 and wpa_supplicant 2.12.2 from pinned upstream
# tarballs with the P5 strict-chain m4/bison/flex and the GCC 15.2.0 cross
# toolchain.  No Ubuntu deb, no GCC 11.4 transition binary, no host parser.
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/../minimal-vm/common.sh"

LAB=${AOS_GLIBC_LAB:-/glibc-lab}
SYSROOT=$LAB/sysroot-p6
CROSS=$LAB/cross2/bin
SRC=$LAB/src
TOOLS3=$LAB/tools3/usr/bin
WORK=$LAB/work/p6-wpa
HOST_TOOLS=$WORK/host-tools
JOBS=${JOBS:-7}
DATE=$(date -u +%F)
EVIDENCE=$SCRIPT_DIR/evidence/$DATE/t2-wpa

NL_VERSION=3.2.25
NL_SHA256=8beb7590674957b931de6b7f81c530b85dc7c1ad8fbda015398bc1e8d1ce8ec5
NL_URL=https://www.infradead.org/~tgr/libnl/files/libnl-$NL_VERSION.tar.gz
WPA_VERSION=2.12.2
WPA_SHA256=69355cba5418b1beefbb0ab1dee8516ad863b19abab942b22535b6cd113012c5
WPA_URL=https://w1.fi/releases/wpa_supplicant-$WPA_VERSION.tar.gz

M4_SHA256=428cbb443b658af5345030fecd8a8c064846767cfb906f454b4a9dd81e4af588
BISON_SHA256=641b5f21f362eae884af6d88194fb708c807170ef11a565087ea3e371e84f024
FLEX_SHA256=a4c64e01a5479c2ad8011194bc382d597bf99cb2f5ae2c018ac1a58f704fb943
LOADER=$SYSROOT/lib64/ld-linux-x86-64.so.2
LIBPATH=$SYSROOT/usr/lib

say() { echo "=== $* ==="; }

VERIFY_ONLY=0
case ${1:-} in
    --verify-only) VERIFY_ONLY=1 ;;
    '') ;;
    *) die "usage: $0 [--verify-only]" ;;
esac

[ -f "$SYSROOT/usr/lib/libc.so.6" ] || die "P6 sysroot missing; run build-systemd-networkd.sh first"
[ -x "$LOADER" ] || die "missing pass3 loader in the P6 sysroot"
for name in m4 bison flex; do
    [ -x "$TOOLS3/$name" ] || die "missing strict-chain $name at $TOOLS3/$name"
done
mkdir -p "$EVIDENCE"

if [ "$VERIFY_ONLY" -eq 0 ]; then
    [ ! -e "$WORK" ] || die "refusing to reuse existing build dir $WORK (use --verify-only)"
    mkdir -p "$WORK" "$HOST_TOOLS"

    say "prepare strict-chain build-tool wrappers (build time only)"
    verify_sha256 "$M4_SHA256" "$TOOLS3/m4"
    verify_sha256 "$BISON_SHA256" "$TOOLS3/bison"
    verify_sha256 "$FLEX_SHA256" "$TOOLS3/flex"
    for name in m4 bison flex; do
        cat > "$HOST_TOOLS/$name" <<EOF
#!/bin/sh
exec "$LOADER" --library-path "$LIBPATH" "$TOOLS3/$name" "\$@"
EOF
        chmod 0755 "$HOST_TOOLS/$name"
    done
    cat > "$HOST_TOOLS/yacc" <<EOF
#!/bin/sh
exec "$LOADER" --library-path "$LIBPATH" "$TOOLS3/bison" -y "\$@"
EOF
    cat > "$HOST_TOOLS/lex" <<EOF
#!/bin/sh
exec "$LOADER" --library-path "$LIBPATH" "$TOOLS3/flex" "\$@"
EOF
    chmod 0755 "$HOST_TOOLS/yacc" "$HOST_TOOLS/lex"
    cat > "$HOST_TOOLS/aos-gcc" <<EOF
#!/bin/sh
exec "$CROSS/x86_64-unknown-linux-gnu-gcc" \
    -B"$CROSS/" --sysroot="$SYSROOT" -I"$SYSROOT/usr/include" \
    -std=gnu17 -O2 -DNLA_S8=NLA_U8 -Dnla_get_s8=nla_get_u8 \
    -Dnla_put_s8=nla_put_u8 -ffile-prefix-map=/glibc-lab=/aos-strict \
    -Wl,-rpath-link,"$SYSROOT/usr/lib" "\$@"
EOF
    chmod 0755 "$HOST_TOOLS/aos-gcc"
    for name in m4 bison flex yacc lex; do
        printf '%s: ' "$name"
        "$HOST_TOOLS/$name" --version 2>&1 | head -1
    done

    # GCC's collect2 looks for an unprefixed `ld`; the cross binutils tree
    # supplies that symlink, so it must be on PATH as well.
    export PATH="$HOST_TOOLS:$CROSS:$PATH"
    unset PKG_CONFIG_PATH || true
    export PKG_CONFIG_LIBDIR="$SYSROOT/usr/lib/pkgconfig:$SYSROOT/usr/share/pkgconfig"
    # libnl's .pc uses prefix=/usr; pkg-config must prefix the sysroot so the
    # resulting -I path is the real P6 sysroot, not the build host's /usr.
    export PKG_CONFIG_SYSROOT_DIR="$SYSROOT"

    say "fetch pinned upstream tarballs"
    for spec in "$NL_URL libnl-$NL_VERSION.tar.gz $NL_SHA256" \
                "$WPA_URL wpa_supplicant-$WPA_VERSION.tar.gz $WPA_SHA256"; do
        set -- $spec
        url=$1; name=$2; want=$3
        if [ ! -f "$SRC/$name" ]; then
            curl -fsSL --retry 5 --retry-delay 2 "$url" -o "$SRC/$name"
        fi
        verify_sha256 "$want" "$SRC/$name"
    done
    [ -d "$SRC/libnl-$NL_VERSION" ] || tar xzf "$SRC/libnl-$NL_VERSION.tar.gz" -C "$SRC"
    [ -d "$SRC/wpa_supplicant-$WPA_VERSION" ] \
        || tar xzf "$SRC/wpa_supplicant-$WPA_VERSION.tar.gz" -C "$SRC"
    echo "TARBALL_SHA_OK"

    say "build libnl $NL_VERSION (source unchanged; NLA_S8 is a compile-time alias)"
    (
        cd "$SRC/libnl-$NL_VERSION"
        [ -f configure ] || ./autogen.sh
        ./configure \
            --host=x86_64-unknown-linux-gnu --build=x86_64-unknown-linux-gnu \
            --prefix=/usr --libdir=/usr/lib --includedir=/usr/include \
            --enable-shared --disable-static \
            CC="$HOST_TOOLS/aos-gcc" \
            AR="$CROSS/x86_64-unknown-linux-gnu-ar" \
            RANLIB="$CROSS/x86_64-unknown-linux-gnu-ranlib" \
            CFLAGS="-O2 -std=gnu17 -DNLA_S8=NLA_U8 -ffile-prefix-map=/glibc-lab=/aos-strict" \
            LDFLAGS="-Wl,-rpath-link,$SYSROOT/usr/lib" \
            ac_cv_func_malloc_0_nonnull=yes ac_cv_func_realloc_0_nonnull=yes \
            > "$WORK/libnl-configure.log" 2>&1 \
            || { tail -60 "$WORK/libnl-configure.log"; die "libnl configure failed"; }
        make -j"$JOBS" > "$WORK/libnl-make.log" 2>&1 \
            || { tail -60 "$WORK/libnl-make.log"; die "libnl build failed"; }
        make install DESTDIR="$SYSROOT" > "$WORK/libnl-install.log" 2>&1 \
            || { tail -60 "$WORK/libnl-install.log"; die "libnl install failed"; }
    )
    echo "LIBNL_OK"

    say "build wpa_supplicant $WPA_VERSION (CONFIG_TLS=internal, WPA_CLI_EDIT=y)"
    (
        cd "$SRC/wpa_supplicant-$WPA_VERSION/wpa_supplicant"
        # A minimal configuration is used deliberately instead of defconfig:
        # defconfig enables SAE/DPP/EAP methods whose bignum/EC calls are not
        # implemented by the internal LibTomMath backend.  P6 needs the
        # nl80211 data path and wpa_cli, not an enterprise authenticator.
        cat > .config <<'EOF'
CONFIG_DRIVER_NL80211=y
CONFIG_LIBNL32=y
CONFIG_CTRL_IFACE=y
CONFIG_CTRL_IFACE_UNIX=y
CONFIG_TLS=internal
CONFIG_INTERNAL_LIBTOMMATH=y
CONFIG_WPA_CLI_EDIT=y
CONFIG_IEEE80211N=y
CONFIG_NO_GITVER=y
# wpa's drivers.mak obtains the libnl include path from pkg-config; with
# PKG_CONFIG_SYSROOT_DIR set to the P6 sysroot this resolves to the strict
# headers.  LIBS is cloned to LIBS_c/LIBS_p by wpa_supplicant/Makefile.
LIBS += -lnl-genl-3 -lnl-3
EOF
        make -j"$JOBS" CC="$HOST_TOOLS/aos-gcc" \
            AR="$CROSS/x86_64-unknown-linux-gnu-ar" \
            RANLIB="$CROSS/x86_64-unknown-linux-gnu-ranlib" \
            PKG_CONFIG=/usr/bin/pkg-config \
            > "$WORK/wpa-make.log" 2>&1 \
            || { tail -80 "$WORK/wpa-make.log"; die "wpa_supplicant build failed"; }
        install -Dm755 wpa_supplicant "$SYSROOT/usr/sbin/wpa_supplicant"
        install -Dm755 wpa_cli "$SYSROOT/usr/bin/wpa_cli"
    )
    echo "WPA_OK"
else
    echo "VERIFY_ONLY: reusing installed artefacts in $SYSROOT"
fi

say "verify artefacts and write provenance"
python3 - "$SYSROOT" "$EVIDENCE" "$NL_SHA256" "$WPA_SHA256" \
    "$M4_SHA256" "$BISON_SHA256" "$FLEX_SHA256" <<'PY'
import datetime as dt
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

root = Path(sys.argv[1])
evidence = Path(sys.argv[2])
nl_sha, wpa_sha, m4_sha, bison_sha, flex_sha = sys.argv[3:8]

artefacts = [
    "usr/sbin/wpa_supplicant",
    "usr/bin/wpa_cli",
    "usr/lib/libnl-3.so.200",
    "usr/lib/libnl-genl-3.so.200",
]
missing = [name for name in artefacts if not (root / name).exists()]
for name in artefacts:
    print(f"  {'ok ' if (root / name).exists() else 'MISSING'} /{name}")
if missing:
    raise SystemExit(f"missing {len(missing)} wpa/libnl artefact(s)")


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
for relative in artefacts:
    path = root / relative
    if path.is_symlink():
        target = path.resolve()
        if not target.exists():
            problems.append(f"{relative}: dangling symlink")
        continue
    dynamic = readelf(path, "-d")
    headers = readelf(path, "-l")
    comment = readelf(path, "-p", ".comment")
    needed = re.findall(r"\(NEEDED\).*?\[(.*?)\]", dynamic)
    runpath = re.findall(r"\((?:RPATH|RUNPATH)\).*?\[(.*?)\]", dynamic)
    interp = re.findall(r"Requesting program interpreter: (.*?)\]", headers)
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

wpa = next((record for record in records
            if record["path"] == "/usr/sbin/wpa_supplicant"), None)
if wpa is None:
    problems.append("wpa_supplicant ELF provenance is missing")
else:
    nl_needed = [name for name in wpa["needed"] if name.startswith("libnl-")]
    if not nl_needed:
        problems.append("wpa_supplicant has no DT_NEEDED libnl entry")
    for name in nl_needed:
        if not (root / "usr/lib" / name).exists():
            problems.append(f"NEEDED {name} does not resolve under /usr/lib")

if problems:
    for problem in problems:
        print("FAIL: " + problem, file=sys.stderr)
    raise SystemExit(1)

provenance = {
    "format": "AOS_P6_WPA_FORMAT=1",
    "created_utc": dt.datetime.now(dt.timezone.utc).isoformat(),
    "phase": "P6 网络闭环 / T2 wpa_supplicant",
    "sources": {
        "libnl-3.2.25.tar.gz": nl_sha,
        "wpa_supplicant-2.12.2.tar.gz": wpa_sha,
    },
    "source_modified": False,
    "libnl_nla_s8_alias": ("-DNLA_S8=NLA_U8 -Dnla_get_s8=nla_get_u8 "
                           "-Dnla_put_s8=nla_put_u8 (compile-time only; source files untouched)"),
    "wpa_options": [
        "CONFIG_DRIVER_NL80211=y", "CONFIG_LIBNL32=y", "CONFIG_TLS=internal",
        "CONFIG_INTERNAL_LIBTOMMATH=y", "CONFIG_WPA_CLI_EDIT=y",
        "no D-Bus control interface",
        "minimal config, not defconfig: SAE/DPP/enterprise EAP and Linux MACsec are disabled because internal LibTomMath/libnl 3.2.25 do not provide their required primitives",
    ],
    "build_tools": {
        "m4": m4_sha, "bison": bison_sha, "flex": flex_sha,
        "provider": "P5 strict-chain tool build at /glibc-lab/tools3/usr/bin",
        "invocation": "wrappers exec the pass3 loader with --library-path; host PATH does not supply m4/bison/flex",
    },
    "compiler": "GCC 15.2.0 cross toolchain from the strict chain",
    "sysroot": str(root),
    "artefacts": records,
    "host_binaries_in_image": "none",
}
(evidence / "provenance.json").write_text(
    json.dumps(provenance, indent=2) + "\n", encoding="utf-8")
print(f"T2 provenance covers {len(records)} ELF artefacts")

lines = []
for path in sorted(evidence.rglob("*")):
    if path.is_file() and path.name != "SHA256SUMS":
        lines.append(f"{sha256(path)}  {path.relative_to(evidence)}\n")
(evidence / "SHA256SUMS").write_text("".join(lines), encoding="utf-8")
print(f"EVIDENCE_MANIFEST_OK {len(lines)}")
PY

for log in libnl-configure.log libnl-make.log libnl-install.log wpa-make.log; do
    [ ! -f "$WORK/$log" ] || cp "$WORK/$log" "$EVIDENCE/$log"
done
python3 - "$EVIDENCE" <<'PY'
import hashlib
import pathlib
import sys
evidence = pathlib.Path(sys.argv[1])
lines = []
for path in sorted(evidence.rglob("*")):
    if path.is_file() and path.name != "SHA256SUMS":
        lines.append(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  "
                     f"{path.relative_to(evidence)}\n")
(evidence / "SHA256SUMS").write_text("".join(lines), encoding="utf-8")
print(f"EVIDENCE_MANIFEST_OK {len(lines)}")
PY

say "P6-T2 DONE"

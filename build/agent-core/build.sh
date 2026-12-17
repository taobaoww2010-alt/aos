#!/bin/bash
# AOS P7 build orchestration.
#
#   ./build.sh host            build + verify the host mock target (macOS/Linux)
#   ./build.sh strict          build + verify the x86_64 strict-chain target
#                              (run on ubuntu@aos-build:2222, GCC 15.2.0)
#
# Both paths compile the SAME aos_core.c; only the port and toolchain differ.
# No host binary is ever copied into the strict sysroot or the image.
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
TARGET=${1:-host}
WORK="$SCRIPT_DIR/work/$TARGET"
EVIDENCE="$SCRIPT_DIR/evidence/$(date -u +%F)/$TARGET"

mkdir -p "$WORK" "$EVIDENCE"

log() { echo "=== $* ==="; }

# Machine-checkable nm -u whitelist.  The strict ELF object must contain only
# the eight allowlisted libc symbols.  The host Mach-O object additionally
# carries clang's documented platform runtime stubs (chkstk/stack_chk/bzero),
# which are recorded separately and never accepted for the strict target.
check_nm() {
    local object="$1" kind="$2" nm_bin="$3" report="$4"
    python3 - "$object" "$kind" "$nm_bin" "$report" <<'PY'
import subprocess
import sys

obj, kind, nm_bin, report = sys.argv[1:5]
allowed = {
    "memcpy", "memmove", "memset", "memcmp",
    "strlen", "strcmp", "strncmp", "vsnprintf",
}
mach_o_extra = {
    "chkstk_darwin", "stack_chk_fail", "stack_chk_guard",
    "bzero", "memcpy_chk",
}
raw = subprocess.run([nm_bin, "-u", obj], text=True,
                     stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
symbols = []
for line in raw.stdout.splitlines():
    part = line.strip()
    if not part:
        continue
    if part.endswith(":"):
        continue
    name = part.split()[-1]
    # Mach-O prefixes C symbols with one or more underscores.
    name = name.lstrip("_")
    symbols.append(name)
symbols = sorted(set(symbols))
unexpected = [s for s in symbols if s not in allowed]
notes = []
if kind == "host":
    platform = [s for s in unexpected if s in mach_o_extra]
    unexpected = [s for s in unexpected if s not in mach_o_extra]
    notes.append("host Mach-O platform runtime stubs recorded: " +
                 (",".join(platform) if platform else "none"))
lines = [
    f"object={obj}",
    f"target={kind}",
    "allowlist=" + ",".join(sorted(allowed)),
    "undefined=" + ",".join(symbols),
] + notes + ["unexpected=" + (",".join(unexpected) if unexpected else "none"),
             "NM_WHITELIST_" + ("PASS" if not unexpected else "FAIL")]
open(report, "w").write("\n".join(lines) + "\n")
print("\n".join(lines))
sys.exit(0 if not unexpected else 1)
PY
}

build_host() {
    log "host mock target"
    local CC_BIN=${CC:-clang}
    local CFLAGS="-std=gnu17 -O2 -Wall -Wextra -fno-stack-protector"
    "$CC_BIN" $CFLAGS -c "$SCRIPT_DIR/aos_core.c" -o "$WORK/aos_core.o"
    "$CC_BIN" $CFLAGS -c "$SCRIPT_DIR/port_mock.c" -o "$WORK/port_mock.o"
    "$CC_BIN" $CFLAGS -c "$SCRIPT_DIR/aos-tools.c" -o "$WORK/aos-tools.o"
    "$CC_BIN" "$WORK/aos_core.o" "$WORK/port_mock.o" -o "$WORK/aos-core-mock" -lpthread
    "$CC_BIN" "$WORK/aos-tools.o" -o "$WORK/aos-tools"
    check_nm "$WORK/aos_core.o" host "nm" "$EVIDENCE/nm-aos-core.txt"

    log "host conformance (rel clock)"
    rm -rf "$WORK/state-rel"
    python3 "$SCRIPT_DIR/conformance.py" \
        --daemon "$WORK/aos-core-mock" \
        --socket "/tmp/aos-p7-host-rel.sock" \
        --state-dir "$WORK/state-rel" \
        --vectors "$SCRIPT_DIR/tests/vectors/proto_v1.txt" \
        --wall-mode rel | tee "$EVIDENCE/host-rel.log"
    "$WORK/aos-tools" ledger-verify "$WORK/state-rel" | tee "$EVIDENCE/host-rel-ledger.log"

    log "host conformance (abs clock)"
    rm -rf "$WORK/state-abs"
    python3 "$SCRIPT_DIR/conformance.py" \
        --daemon "$WORK/aos-core-mock" \
        --socket "/tmp/aos-p7-host-abs.sock" \
        --state-dir "$WORK/state-abs" \
        --vectors "$SCRIPT_DIR/tests/vectors/proto_v1.txt" \
        --wall-mode abs | tee "$EVIDENCE/host-abs.log"
    "$WORK/aos-tools" ledger-verify "$WORK/state-abs" | tee "$EVIDENCE/host-abs-ledger.log"

    log "host self-export/import migration"
    "$WORK/aos-tools" export "$WORK/state-rel" "$WORK/migration.bundle" | tee "$EVIDENCE/host-export.log"
    rm -rf "$WORK/imported"
    "$WORK/aos-tools" import "$WORK/migration.bundle" "$WORK/imported" | tee "$EVIDENCE/host-import.log"
    echo "HOST_TARGET_PASS"
}

build_strict() {
    log "x86_64 strict-chain target (GCC 15.2.0)"
    local LAB=${AOS_GLIBC_LAB:-/glibc-lab}
    local CC_BIN="$LAB/cross2/bin/x86_64-unknown-linux-gnu-gcc"
    local NM_BIN="$LAB/cross2/bin/x86_64-unknown-linux-gnu-nm"
    local SYSROOT="$LAB/sysroot-p6"
    # GCC calls the unprefixed `ld` from collect2; make the strict binutils
    # directory authoritative so no host linker can leak into the link.
    export PATH="$LAB/cross2/bin:$PATH"
    local CFLAGS="-std=gnu17 -O2 -fno-stack-protector -D_FORTIFY_SOURCE=0 -ffile-prefix-map=$LAB=/aos-strict -B$LAB/cross2/bin/"
    local LDFLAGS="--sysroot=$SYSROOT -Wl,-rpath-link,$SYSROOT/usr/lib"
    for p in "$CC_BIN" "$NM_BIN" "$SYSROOT/usr/include/stdio.h"; do
        [ -e "$p" ] || { echo "missing strict prerequisite: $p" >&2; return 1; }
    done

    "$CC_BIN" $CFLAGS --sysroot="$SYSROOT" -I"$SYSROOT/usr/include" \
        -c "$SCRIPT_DIR/aos_core.c" -o "$WORK/aos_core.o"
    "$CC_BIN" $CFLAGS --sysroot="$SYSROOT" -I"$SYSROOT/usr/include" \
        -c "$SCRIPT_DIR/port_linux.c" -o "$WORK/port_linux.o"
    "$CC_BIN" $CFLAGS --sysroot="$SYSROOT" -I"$SYSROOT/usr/include" \
        -c "$SCRIPT_DIR/aos-tools.c" -o "$WORK/aos-tools.o"
    "$CC_BIN" $CFLAGS $LDFLAGS "$WORK/aos_core.o" "$WORK/port_linux.o" \
        -o "$WORK/aos-core"
    "$CC_BIN" $CFLAGS $LDFLAGS "$WORK/aos-tools.o" -o "$WORK/aos-tools"

    check_nm "$WORK/aos_core.o" strict "$NM_BIN" "$EVIDENCE/nm-aos-core.txt"

    log "strict artifact properties"
    local readelf="$LAB/cross2/bin/x86_64-unknown-linux-gnu-readelf"
    "$readelf" -p .comment "$WORK/aos-core" | tee "$EVIDENCE/comment.txt"
    "$readelf" -l "$WORK/aos-core" | grep -i interpreter | tee "$EVIDENCE/interp.txt"
    "$readelf" -d "$WORK/aos-core" | grep -iE "RPATH|RUNPATH|NEEDED" | tee "$EVIDENCE/dynamic.txt" || true

    log "x86_64 conformance (abs clock, via strict loader)"
    local LOADER="$SYSROOT/usr/lib/ld-linux-x86-64.so.2"
    [ -e "$LOADER" ] || LOADER="$SYSROOT/lib64/ld-linux-x86-64.so.2"
    cat > "$WORK/aos-core-runner" <<EOF
#!/bin/sh
exec "$LOADER" --library-path "$SYSROOT/usr/lib:$SYSROOT/lib" "$WORK/aos-core" "\$@"
EOF
    chmod +x "$WORK/aos-core-runner"
    rm -rf "$WORK/state"
    python3 "$SCRIPT_DIR/conformance.py" \
        --daemon "$WORK/aos-core-runner" \
        --socket "/tmp/aos-p7-strict.sock" \
        --state-dir "$WORK/state" \
        --vectors "$SCRIPT_DIR/tests/vectors/proto_v1.txt" \
        --wall-mode abs | tee "$EVIDENCE/strict-abs.log"
    "$WORK/aos-tools" ledger-verify "$WORK/state" | tee "$EVIDENCE/strict-ledger.log" || \
        "$LOADER" --library-path "$SYSROOT/usr/lib:$SYSROOT/lib" \
        "$WORK/aos-tools" ledger-verify "$WORK/state" | tee "$EVIDENCE/strict-ledger.log"

    log "x86_64 self-export/import migration"
    "$LOADER" --library-path "$SYSROOT/usr/lib:$SYSROOT/lib" \
        "$WORK/aos-tools" export "$WORK/state" "$WORK/migration.bundle" | tee "$EVIDENCE/strict-export.log"
    rm -rf "$WORK/imported"
    "$LOADER" --library-path "$SYSROOT/usr/lib:$SYSROOT/lib" \
        "$WORK/aos-tools" import "$WORK/migration.bundle" "$WORK/imported" | tee "$EVIDENCE/strict-import.log"
    echo "STRICT_TARGET_PASS"
}

case "$TARGET" in
    host)   build_host ;;
    strict) build_strict ;;
    *) echo "usage: $0 host|strict" >&2; exit 2 ;;
esac

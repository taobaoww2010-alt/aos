#!/usr/bin/env bash
# 在构建机用 cross2 严格链工具链编译 aos-distill（GCC 15.2.0 + sysroot-p6，纯 libc）。
# 用法：bash build/agent-core/build-distill.sh [OUT_DIR] [SRC_DIR]
set -euo pipefail
LAB=/glibc-lab
SYSROOT=$LAB/sysroot-p6
OUT=${1:-/tmp/aos-distill-out}
SRC=${2:-$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)}
CC=$LAB/cross2/bin/x86_64-unknown-linux-gnu-gcc
READELF=$LAB/cross2/bin/x86_64-unknown-linux-gnu-readelf
die(){ echo "DISTILL_BUILD_FAIL: $*" >&2; exit 1; }
ok(){ echo "DISTILL_BUILD_OK: $*"; }
for f in "$CC" "$READELF" "$SRC/aos-distill.c"; do [ -f "$f" ] || die "缺前置: $f"; done
rm -rf "$OUT"; mkdir -p "$OUT"
export PATH="$LAB/cross2/bin:$PATH"
CFLAGS="-std=gnu17 -O2 -fno-stack-protector -D_FORTIFY_SOURCE=0 -ffile-prefix-map=$LAB=/aos-strict -B$LAB/cross2/bin/ -Wno-format-truncation"
LDFLAGS="--sysroot=$SYSROOT -Wl,-rpath-link,$SYSROOT/usr/lib"
"$CC" $CFLAGS --sysroot="$SYSROOT" -I"$SYSROOT/usr/include" -c "$SRC/aos-distill.c" -o "$OUT/aos-distill.o"
"$CC" $CFLAGS $LDFLAGS "$OUT/aos-distill.o" -o "$OUT/aos-distill"
"$READELF" -p .comment "$OUT/aos-distill" | grep -q "15.2.0" || die ".comment 非 GCC 15.2.0"
file "$OUT/aos-distill" | grep -q 'ELF 64-bit' || die "非 ELF64"
ok "aos-distill 编译完成 OUT=$OUT SHA=$(sha256sum "$OUT/aos-distill" | cut -c1-16)"

#!/usr/bin/env bash
# 在构建机用 cross2 严格链工具链编译 aos-plan（GCC 15.2.0 + sysroot-p6，纯 libc）。
# 用法：bash build/agent-core/build-plan.sh [OUT_DIR] [SRC_DIR]
set -euo pipefail
LAB=/glibc-lab
SYSROOT=$LAB/sysroot-p6
OUT=${1:-/tmp/aos-plan-out}
SRC=${2:-$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)}
CC=$LAB/cross2/bin/x86_64-unknown-linux-gnu-gcc
READELF=$LAB/cross2/bin/x86_64-unknown-linux-gnu-readelf
die(){ echo "PLAN_BUILD_FAIL: $*" >&2; exit 1; }
ok(){ echo "PLAN_BUILD_OK: $*"; }
for f in "$CC" "$READELF" "$SRC/aos-plan.c"; do [ -f "$f" ] || die "缺前置: $f"; done
rm -rf "$OUT"; mkdir -p "$OUT"
export PATH="$LAB/cross2/bin:$PATH"
CFLAGS="-std=gnu17 -O2 -fno-stack-protector -D_FORTIFY_SOURCE=0 -ffile-prefix-map=$LAB=/aos-strict -B$LAB/cross2/bin/ -Wno-format-truncation -Wall -Wextra"
LDFLAGS="--sysroot=$SYSROOT -Wl,-rpath-link,$SYSROOT/usr/lib"
"$CC" $CFLAGS --sysroot="$SYSROOT" -I"$SYSROOT/usr/include" -c "$SRC/aos-plan.c" -o "$OUT/aos-plan.o"
"$CC" $CFLAGS $LDFLAGS "$OUT/aos-plan.o" -o "$OUT/aos-plan"
"$READELF" -p .comment "$OUT/aos-plan" | grep -q "15.2.0" || die ".comment 非 GCC 15.2.0"
file "$OUT/aos-plan" | grep -q 'ELF 64-bit' || die "非 ELF64"
NEED=$("$READELF" -d "$OUT/aos-plan" | grep NEEDED || true)
if [ -n "$NEED" ] && ! echo "$NEED" | grep -q 'libc.so.6'; then die "NEEDED 非 libc: $NEED"; fi
ok "aos-plan 编译完成 OUT=$OUT SHA=$(sha256sum "$OUT/aos-plan" | cut -c1-16)"

#!/usr/bin/env bash
# 在构建机用 cross2 严格链工具链编译 aos-recipe（GCC 15.2.0 + sysroot-p6，纯 libc）。
# 用法：bash build/agent-core/build-recipe.sh [OUT_DIR] [SRC_DIR]
set -euo pipefail
LAB=/glibc-lab
SYSROOT=$LAB/sysroot-p6
OUT=${1:-/tmp/aos-recipe-out}
SRC=${2:-$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)}
CC=$LAB/cross2/bin/x86_64-unknown-linux-gnu-gcc
READELF=$LAB/cross2/bin/x86_64-unknown-linux-gnu-readelf
die(){ echo "RECIPE_BUILD_FAIL: $*" >&2; exit 1; }
ok(){ echo "RECIPE_BUILD_OK: $*"; }
for f in "$CC" "$READELF" "$SRC/aos-recipe.c"; do [ -f "$f" ] || die "缺前置: $f"; done
rm -rf "$OUT"; mkdir -p "$OUT"
export PATH="$LAB/cross2/bin:$PATH"
CFLAGS="-std=gnu17 -O2 -Wall -Wextra -fno-stack-protector -D_FORTIFY_SOURCE=0 -ffile-prefix-map=$LAB=/aos-strict -B$LAB/cross2/bin/ -Wno-format-truncation"
LDFLAGS="--sysroot=$SYSROOT -Wl,-rpath-link,$SYSROOT/usr/lib"
"$CC" $CFLAGS --sysroot="$SYSROOT" -I"$SYSROOT/usr/include" -c "$SRC/aos-recipe.c" -o "$OUT/aos-recipe.o"
"$CC" $CFLAGS $LDFLAGS "$OUT/aos-recipe.o" -o "$OUT/aos-recipe"
"$READELF" -p .comment "$OUT/aos-recipe" | grep -q "15.2.0" || die ".comment 非 GCC 15.2.0"
file "$OUT/aos-recipe" | grep -q 'ELF 64-bit' || die "非 ELF64"
ok "aos-recipe 编译完成 OUT=$OUT SHA=$(sha256sum "$OUT/aos-recipe" | cut -c1-16)"

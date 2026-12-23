#!/usr/bin/env bash
# 在构建机用 cross2 严格链工具链编译 aos-caps（GCC 15.2.0 + sysroot-p6，纯 libc）。
# 用法：bash build/agent-core/build-caps.sh [OUT_DIR] [SRC_DIR]
set -euo pipefail
LAB=/glibc-lab
SYSROOT=$LAB/sysroot-p6
OUT=${1:-/tmp/aos-caps-out}
SRC=${2:-$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)}
CC=$LAB/cross2/bin/x86_64-unknown-linux-gnu-gcc
READELF=$LAB/cross2/bin/x86_64-unknown-linux-gnu-readelf
NM=$LAB/cross2/bin/x86_64-unknown-linux-gnu-nm
die(){ echo "CAPS_BUILD_FAIL: $*" >&2; exit 1; }
ok(){ echo "CAPS_BUILD_OK: $*"; }
for f in "$CC" "$READELF" "$NM" "$SRC/aos-caps.c"; do [ -f "$f" ] || die "缺前置: $f"; done
rm -rf "$OUT"; mkdir -p "$OUT"
export PATH="$LAB/cross2/bin:$PATH"
CFLAGS="-std=gnu17 -O2 -Wall -Wextra -fno-stack-protector -D_FORTIFY_SOURCE=0 -ffile-prefix-map=$LAB=/aos-strict -B$LAB/cross2/bin/ -Wno-format-truncation"
LDFLAGS="--sysroot=$SYSROOT -Wl,-rpath-link,$SYSROOT/usr/lib"
"$CC" $CFLAGS --sysroot="$SYSROOT" -I"$SYSROOT/usr/include" -c "$SRC/aos-caps.c" -o "$OUT/aos-caps.o"
"$CC" $CFLAGS $LDFLAGS "$OUT/aos-caps.o" -o "$OUT/aos-caps"
"$READELF" -p .comment "$OUT/aos-caps" | grep -q "15.2.0" || die ".comment 非 GCC 15.2.0"
file "$OUT/aos-caps" | grep -q 'ELF 64-bit' || die "非 ELF64"
NEEDED=$("$READELF" -d "$OUT/aos-caps" | sed -n 's/.*Shared library: \[\(.*\)\].*/\1/p' | sort -u)
[ "$NEEDED" = "libc.so.6" ] || die "NEEDED 非仅 libc.so.6: $NEEDED"
# 顺带校验 aos_core.c 的可移植符号约束（白名单扩展不得破坏 ABI 1）
if [ -f "$SRC/aos_core.c" ]; then
  "$CC" -std=gnu17 -O2 -fno-stack-protector -D_FORTIFY_SOURCE=0 \
    -ffile-prefix-map="$LAB=/aos-strict" -B"$LAB/cross2/bin/" \
    --sysroot="$SYSROOT" -I"$SYSROOT/usr/include" \
    -c "$SRC/aos_core.c" -o "$OUT/aos_core.o"
  BAD=$("$NM" -u "$OUT/aos_core.o" | awk '{print $2}' | grep -vE '^(memcpy|memmove|memset|memcmp|strlen|strcmp|strncmp|vsnprintf)$' || true)
  [ -z "$BAD" ] || die "aos_core.o 引入非白名单符号: $BAD"
  ok "aos_core.o 符号白名单通过"
fi
ok "aos-caps 编译完成 OUT=$OUT SIZE=$(stat -c%s "$OUT/aos-caps") SHA=$(sha256sum "$OUT/aos-caps" | cut -d' ' -f1)"

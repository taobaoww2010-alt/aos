#!/usr/bin/env bash
# 在构建机用 cross2 严格链工具链编译 aos-net（包 H2：联网取数/网页阅读 + HTTPS/TLS；GCC 15.2.0 + sysroot-p6，
# libc + 严格链自编 OpenSSL 3.5.10 静态件 libssl.a/libcrypto.a；链接前按 tls-pin.txt 校验 sha256）。
# 用法：bash build/agent-core/build-net.sh [OUT_DIR] [SRC_DIR]
set -euo pipefail
LAB=/glibc-lab
SYSROOT=$LAB/sysroot-p6
OUT=${1:-/tmp/aos-net-out}
SRC=${2:-$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)}
CC=$LAB/cross2/bin/x86_64-unknown-linux-gnu-gcc
READELF=$LAB/cross2/bin/x86_64-unknown-linux-gnu-readelf
STRIP=$LAB/cross2/bin/x86_64-unknown-linux-gnu-strip
PIN_FILE="$SRC/tls-pin.txt"
die(){ echo "NET_BUILD_FAIL: $*" >&2; exit 1; }
ok(){ echo "NET_BUILD_OK: $*"; }
pin_get(){ sed -n "s/^$1=//p" "$PIN_FILE" | head -1; }
for f in "$CC" "$READELF" "$STRIP" "$SRC/aos-net.c" "$PIN_FILE"; do [ -f "$f" ] || die "缺前置: $f"; done
# ---- 包 H2：OpenSSL 3.5.10 静态件 pin 校验（不符即 die；不引入任何其它 OpenSSL） ----
OPENSSL_VER=$(pin_get openssl_version)
OPENSSL_SRC_SHA=$(pin_get openssl_src_sha256)
CRYPTO_SHA=$(pin_get libcrypto.a_sha256)
SSL_SHA=$(pin_get libssl.a_sha256)
PREFIX=$(pin_get prefix)
PROVENANCE=$(pin_get provenance)
[ -n "$OPENSSL_VER" ] && [ -n "$OPENSSL_SRC_SHA" ] && [ -n "$CRYPTO_SHA" ] && [ -n "$SSL_SHA" ] && \
  [ -n "$PREFIX" ] && [ -n "$PROVENANCE" ] || die "tls-pin.txt 缺键"
LIBCRYPTO="$PREFIX/lib64/libcrypto.a"
LIBSSL="$PREFIX/lib64/libssl.a"
for f in "$LIBCRYPTO" "$LIBSSL" "$PROVENANCE" "$PREFIX/include/openssl/ssl.h"; do
  [ -f "$f" ] || die "缺 OpenSSL 前缀件: $f"
done
grep -q "openssl=${OPENSSL_VER} sha256=${OPENSSL_SRC_SHA}" "$PROVENANCE" || die "PROVENANCE 与 pin 不符（openssl=${OPENSSL_VER}）"
GOT_CRYPTO=$(sha256sum "$LIBCRYPTO" | cut -d' ' -f1)
[ "$GOT_CRYPTO" = "$CRYPTO_SHA" ] || die "libcrypto.a sha256 与 pin 不符: got $GOT_CRYPTO want $CRYPTO_SHA"
GOT_SSL=$(sha256sum "$LIBSSL" | cut -d' ' -f1)
[ "$GOT_SSL" = "$SSL_SHA" ] || die "libssl.a sha256 与 pin 不符: got $GOT_SSL want $SSL_SHA"
rm -rf "$OUT"; mkdir -p "$OUT"
export PATH="$LAB/cross2/bin:$PATH"
CFLAGS="-std=gnu17 -O2 -Wall -Wextra -fno-stack-protector -D_FORTIFY_SOURCE=0 -ffile-prefix-map=$LAB=/aos-strict -B$LAB/cross2/bin/ -Wno-format-truncation -ffunction-sections -fdata-sections"
LDFLAGS="--sysroot=$SYSROOT -Wl,-rpath-link,$SYSROOT/usr/lib -Wl,--gc-sections"
"$CC" $CFLAGS --sysroot="$SYSROOT" -I"$SYSROOT/usr/include" -I"$PREFIX/include" -c "$SRC/aos-net.c" -o "$OUT/aos-net.o"
"$CC" $CFLAGS $LDFLAGS "$OUT/aos-net.o" "$LIBSSL" "$LIBCRYPTO" -o "$OUT/aos-net"
"$STRIP" --strip-all "$OUT/aos-net"
"$READELF" -p .comment "$OUT/aos-net" | grep -q "15.2.0" || die ".comment 非 GCC 15.2.0"
file "$OUT/aos-net" | grep -q 'ELF 64-bit' || die "非 ELF64"
NEEDED=$("$READELF" -d "$OUT/aos-net" | sed -n 's/.*Shared library: \[\(.*\)\].*/\1/p' | sort -u)
[ "$NEEDED" = "libc.so.6" ] || die "NEEDED 非仅 libc.so.6: $NEEDED"
ok "aos-net 编译完成 OUT=$OUT SIZE=$(stat -c%s "$OUT/aos-net") SHA=$(sha256sum "$OUT/aos-net" | cut -d' ' -f1) openssl=$OPENSSL_VER libcrypto=$CRYPTO_SHA libssl=$SSL_SHA"

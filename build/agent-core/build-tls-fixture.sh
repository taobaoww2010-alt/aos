#!/usr/bin/env bash
# 在构建机用 cross2 严格链工具链编译 aos-tls-fixture（包 H2 门禁 TLS 最小服务端；**不进 rootfs tar**）。
# GCC 15.2.0 + sysroot-p6；libc + 严格链自编 OpenSSL 3.5.10 静态件（同一 tls-pin.txt 校验）；strip。
# 用法：bash build/agent-core/build-tls-fixture.sh [OUT_DIR] [SRC_DIR]
set -euo pipefail
LAB=/glibc-lab
SYSROOT=$LAB/sysroot-p6
OUT=${1:-/tmp/aos-tls-fixture-out}
SRC=${2:-$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)}
CC=$LAB/cross2/bin/x86_64-unknown-linux-gnu-gcc
READELF=$LAB/cross2/bin/x86_64-unknown-linux-gnu-readelf
STRIP=$LAB/cross2/bin/x86_64-unknown-linux-gnu-strip
PIN_FILE="$SRC/tls-pin.txt"
die(){ echo "TLS_FIXTURE_BUILD_FAIL: $*" >&2; exit 1; }
ok(){ echo "TLS_FIXTURE_BUILD_OK: $*"; }
pin_get(){ sed -n "s/^$1=//p" "$PIN_FILE" | head -1; }
for f in "$CC" "$READELF" "$STRIP" "$SRC/aos-tls-fixture.c" "$PIN_FILE"; do [ -f "$f" ] || die "缺前置: $f"; done
# ---- 与 build-net.sh 同一 OpenSSL pin 校验（不符即 die） ----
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
"$CC" $CFLAGS --sysroot="$SYSROOT" -I"$SYSROOT/usr/include" -I"$PREFIX/include" -c "$SRC/aos-tls-fixture.c" -o "$OUT/aos-tls-fixture.o"
"$CC" $CFLAGS $LDFLAGS "$OUT/aos-tls-fixture.o" "$LIBSSL" "$LIBCRYPTO" -o "$OUT/aos-tls-fixture"
"$STRIP" --strip-all "$OUT/aos-tls-fixture"
"$READELF" -p .comment "$OUT/aos-tls-fixture" | grep -q "15.2.0" || die ".comment 非 GCC 15.2.0"
file "$OUT/aos-tls-fixture" | grep -q 'ELF 64-bit' || die "非 ELF64"
NEEDED=$("$READELF" -d "$OUT/aos-tls-fixture" | sed -n 's/.*Shared library: \[\(.*\)\].*/\1/p' | sort -u)
[ "$NEEDED" = "libc.so.6" ] || die "NEEDED 非仅 libc.so.6: $NEEDED"
ok "aos-tls-fixture 编译完成 OUT=$OUT SIZE=$(stat -c%s "$OUT/aos-tls-fixture") SHA=$(sha256sum "$OUT/aos-tls-fixture" | cut -d' ' -f1) openssl=$OPENSSL_VER libcrypto=$CRYPTO_SHA libssl=$SSL_SHA"

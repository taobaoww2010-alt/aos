#!/bin/bash
# 严格链自编 dropbear SSH 服务端（无 OpenSSL/PAM/zlib 依赖，bundled libtomcrypt）。
# 用 P6 严格链 sysroot + GCC 15.2.0 cross 工具链编译，产物落 /tmp/dropbear-build/dropbear，
# 由 build/real-machine/inject-tui-network.sh 注入严格链 rootfs。
#
# 用法：在构建机执行 bash build-dropbear-strict.sh
set -euo pipefail

LAB=${AOS_GLIBC_LAB:-/glibc-lab}
SYSROOT=$LAB/sysroot-p6
CROSS=$LAB/cross2/bin
SRC=$LAB/src
WORK=/tmp/dropbear-build
JOBS=${JOBS:-4}

DROPBEAR_VERSION=2026.95
DROPBEAR_SHA256=931b8ed5e8f5493951af656bf0e52164e7cc49a073f8942fabb580472680ad36
DROPBEAR_URL=https://matt.ucc.asn.au/dropbear/releases/dropbear-$DROPBEAR_VERSION.tar.bz2
# 官方 SHA256SUM.asc（2026-12-09 签名文件）中的 dropbear-2026.95.tar.bz2 行

die(){ echo "DROPBEAR_BUILD_FAIL: $*" >&2; exit 1; }
ok(){ echo "DROPBEAR_BUILD_OK: $*"; }

[ -f "$SYSROOT/usr/lib/libc.so.6" ] || die "缺 P6 sysroot $SYSROOT"
[ -x "$CROSS/x86_64-unknown-linux-gnu-gcc" ] || die "缺 cross GCC $CROSS"
mkdir -p "$WORK" "$SRC"

echo "=== 1/4 获取源码并校验官方 SHA256 ==="
TARBALL=$SRC/dropbear-$DROPBEAR_VERSION.tar.bz2
if [ ! -f "$TARBALL" ]; then
  curl -fsSL --retry 5 --retry-delay 2 "$DROPBEAR_URL" -o "$TARBALL"
fi
GOT=$(sha256sum "$TARBALL" | cut -d' ' -f1)
[ "$GOT" = "$DROPBEAR_SHA256" ] || die "dropbear tarball SHA 不符: $GOT"
ok "源码 SHA256 一致（$DROPBEAR_VERSION）"

SRCDIR=/tmp/dropbear-src/dropbear-$DROPBEAR_VERSION
if [ ! -d "$SRCDIR" ]; then
  mkdir -p /tmp/dropbear-src
  tar xjf "$TARBALL" -C /tmp/dropbear-src
fi

echo "=== 2/4 生成严格链 CC 包装器 ==="
cat > "$WORK/aos-gcc" <<EOF
#!/bin/sh
exec "$CROSS/x86_64-unknown-linux-gnu-gcc" -B"$CROSS/" --sysroot="$SYSROOT" \\
    -I"$SYSROOT/usr/include" -ffile-prefix-map=/tmp/dropbear-src=/aos-strict \\
    -Wl,-rpath-link,"$SYSROOT/usr/lib" "\$@"
EOF
chmod 0755 "$WORK/aos-gcc"
export PATH="$CROSS:$PATH"

echo "=== 3/4 configure + make ==="
(
  cd "$SRCDIR"
  ./configure \
    --host=x86_64-unknown-linux-gnu --build=x86_64-unknown-linux-gnu \
    --prefix=/usr --bindir=/usr/bin --sbindir=/usr/sbin \
    --disable-zlib --disable-pam --disable-lastlog \
    --disable-utmp --disable-utmpx --disable-wtmp --disable-wtmpx \
    --disable-loginfunc --disable-syslog \
    CC="$WORK/aos-gcc" \
    AR="$CROSS/x86_64-unknown-linux-gnu-ar" \
    RANLIB="$CROSS/x86_64-unknown-linux-gnu-ranlib" \
    > "$WORK/configure.log" 2>&1 || { tail -60 "$WORK/configure.log"; die "configure 失败"; }
  make -j"$JOBS" > "$WORK/make.log" 2>&1 || { tail -80 "$WORK/make.log"; die "make 失败"; }
)
cp "$SRCDIR/dropbear" "$WORK/dropbear"
cp "$SRCDIR/dropbearkey" "$WORK/dropbearkey"

echo "=== 4/4 校验产物 ==="
file "$WORK/dropbear" | grep -q "ELF 64-bit" || die "dropbear 非 ELF64"
readelf -p .comment "$WORK/dropbear" | grep -q "15.2.0" || die "dropbear .comment 非 GCC 15.2.0"
NEEDED=$(readelf -d "$WORK/dropbear" | grep NEEDED | sed 's/.*\[\(.*\)\]/\1/' | tr '\n' ' ')
for lib in $NEEDED; do
  case "$lib" in
    libc.so.6|libcrypt.so.2) ;;
    *) die "dropbear 依赖了非预期库: $lib" ;;
  esac
done
"$SYSROOT/lib64/ld-linux-x86-64.so.2" --library-path "$SYSROOT/usr/lib" \
  "$WORK/dropbear" -h 2>&1 | head -1 | grep -q "Dropbear server v$DROPBEAR_VERSION" \
  || die "dropbear 在严格链 loader 下无法运行"
echo "  NEEDED: $NEEDED"
echo "  SHA256: $(sha256sum "$WORK/dropbear" | cut -d' ' -f1)"
ok "dropbear $DROPBEAR_VERSION 严格链编译完成（/tmp/dropbear-build/dropbear）"

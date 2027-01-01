#!/usr/bin/env bash
# build-libgcc-shared.sh — 用严格链 GCC 15.2.0 源码 + 严格 sysroot(prefix1) 补建 shared libgcc
# 背景：cross2 gcc15.2.0 为 --disable-shared 构建（仅静态 libgcc.a/libgcc_eh.a）；
# 动态链接的 Rust 桌面 aos-desktop（std 无条件 -lgcc_s）需要 libgcc_s.so.1，
# -static-libgcc / panic=abort / 预链静态 libgcc_eh 均无法去除该 NEEDED（已实测）。
# 本脚本以同一 gcc 源码 + 同一严格 sysroot 补建 shared libgcc；禁用 libstdc++ 等其它目标库。
set -euo pipefail
SRC=/glibc-lab/src/gcc-15.2.0
BUILD=/glibc-lab/build-gcc-shared
PREFIX=/glibc-lab/cross2-shared
OUT=${OUT:-/tmp/libgcc-shared-out}
[ -d "$SRC" ] || { echo "LIBGCC_FAIL: 缺源码 $SRC"; exit 1; }
mkdir -p "$BUILD" "$OUT"
cd "$BUILD"
if [ ! -f config.status ]; then
  "$SRC/configure" \
    --build=x86_64-pc-linux-gnu --host=x86_64-pc-linux-gnu \
    --target=x86_64-unknown-linux-gnu \
    --prefix="$PREFIX" \
    --with-sysroot=/glibc-lab/prefix1 \
    --with-build-time-tools=/glibc-lab/cross2/bin \
    --with-native-system-header-dir=/include \
    --enable-languages=c \
    --enable-shared --disable-bootstrap \
    --disable-multilib --disable-werror --disable-nls \
    --disable-libssp --disable-libquadmath --disable-libgomp \
    > "$OUT/configure.log" 2>&1
fi
export PATH=/glibc-lab/cross2/bin:$PATH
make -j"$(nproc)" all-gcc all-target-libgcc > "$OUT/make.log" 2>&1
SO=$(find . -name "libgcc_s.so.1" | head -1)
[ -n "$SO" ] || { echo "LIBGCC_FAIL: 未产出 libgcc_s.so.1（见 $OUT/make.log 尾部）"; tail -30 "$OUT/make.log"; exit 1; }
cp -f "$SO" "$OUT/libgcc_s.so.1"
file "$OUT/libgcc_s.so.1" | tee "$OUT/file.txt"
readelf -d "$OUT/libgcc_s.so.1" | grep -E "NEEDED|SONAME" | tee "$OUT/needed.txt" || true
strings "$OUT/libgcc_s.so.1" | grep -m1 "GCC:" || true
sha256sum "$OUT/libgcc_s.so.1"
stat -c %s "$OUT/libgcc_s.so.1"
echo "LIBGCC_SHARED_OK"

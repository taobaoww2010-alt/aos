#!/usr/bin/env bash
# 在构建机从源码自建严格链 riscv32-unknown-elf 交叉工具链（包 C · ESP32 最小身体）
#   binutils 2.44 + GCC 15.2.0（内嵌 gmp/mpfr/mpc/zlib）+ picolibc 1.8.6
# binutils 2.44 从 TUNA 取源码包（2.41 不支持 GCC 15 生成的 zca 前缀 ISA 属性）；
# GCC 源码用 /glibc-lab/src/gcc-15.2.0，picolibc 从 codeload 取；不安装任何预编译交叉工具链。
# 目标：-march=rv32imc -mabi=ilp32（ESP32-C3 同架构）
# 用法：bash build-riscv32-toolchain.sh [PREFIX] [WORK]
set -euo pipefail
LAB=/glibc-lab
SRC=$LAB/src
PREFIX=${1:-/tmp/aos-riscv32-toolchain}
WORK=${2:-/tmp/aos-riscv32-build}
TARBALLS=$WORK/src
LOG=$WORK/logs
PICOLIBC_VER=1.8.6
BINUTILS_VER=2.44
mkdir -p "$WORK" "$TARBALLS" "$LOG"
exec > >(tee "$LOG/toolchain.log") 2>&1
echo "=== riscv32 toolchain build start $(date -u +%Y-%m-%dT%H:%M:%SZ)"
echo "PREFIX=$PREFIX WORK=$WORK"

# --- swap 兜底（GCC cc1 内存峰值） ---
if ! sudo -n swapon --show 2>/dev/null | grep -q .; then
  if [ ! -f /tmp/aos-riscv32.swap ]; then
    sudo -n fallocate -l 4G /tmp/aos-riscv32.swap
    sudo -n chmod 600 /tmp/aos-riscv32.swap
    sudo -n mkswap /tmp/aos-riscv32.swap >/dev/null
  fi
  sudo -n swapon /tmp/aos-riscv32.swap || true
fi
free -m | sed -n 2p

# --- 源码包（codeload 可直达；SHA256 记录进日志） ---
fetch() { # url out
  local url=$1 out=$2
  if [ ! -s "$out" ]; then
    echo "fetch $url"
    curl -fsSL --retry 3 -o "$out" "$url"
  fi
  sha256sum "$out"
}
fetch "https://codeload.github.com/picolibc/picolibc/tar.gz/refs/tags/${PICOLIBC_VER}" "$TARBALLS/picolibc-${PICOLIBC_VER}.tar.gz"
if [ ! -d "$TARBALLS/picolibc-${PICOLIBC_VER}" ]; then
  tar -C "$TARBALLS" -xzf "$TARBALLS/picolibc-${PICOLIBC_VER}.tar.gz"
fi
fetch "https://mirrors.tuna.tsinghua.edu.cn/gnu/binutils/binutils-${BINUTILS_VER}.tar.xz" "$TARBALLS/binutils-${BINUTILS_VER}.tar.xz"
if [ ! -d "$TARBALLS/binutils-${BINUTILS_VER}" ]; then
  tar -C "$TARBALLS" -xJf "$TARBALLS/binutils-${BINUTILS_VER}.tar.xz"
fi
[ -f "$TARBALLS/binutils-${BINUTILS_VER}/configure" ] || { echo "TOOLCHAIN_FAIL: 缺 binutils-${BINUTILS_VER}"; exit 1; }
[ -f "$SRC/gcc-15.2.0/configure" ] || { echo "TOOLCHAIN_FAIL: 缺 gcc-15.2.0"; exit 1; }
rm -rf "$PREFIX"; mkdir -p "$PREFIX"
export PATH="$PREFIX/bin:$PATH"

# --- 1) binutils 2.41 ---
if [ ! -x "$PREFIX/bin/riscv32-unknown-elf-as" ]; then
  echo "=== [1/3] binutils ${BINUTILS_VER} $(date -u +%H:%M:%S)"
  rm -rf "$WORK/binutils"; mkdir -p "$WORK/binutils"; cd "$WORK/binutils"
  "$TARBALLS/binutils-${BINUTILS_VER}/configure" \
    --target=riscv32-unknown-elf --prefix="$PREFIX" \
    --with-arch=rv32imc --with-abi=ilp32 \
    --disable-nls --disable-werror --disable-shared --disable-gprofng \
    --disable-gdb --disable-gdbserver --disable-sim --with-system-zlib=no \
    >"$LOG/binutils-configure.log" 2>&1
  make -j8 >"$LOG/binutils-make.log" 2>&1
  make install >"$LOG/binutils-install.log" 2>&1
  echo "=== binutils done $(date -u +%H:%M:%S)"
fi

# --- 2) GCC 15.2.0 stage1（C only + libgcc；--with-newlib --without-headers） ---
if [ ! -x "$PREFIX/bin/riscv32-unknown-elf-gcc" ] || [ ! -f "$PREFIX/lib/gcc/riscv32-unknown-elf/15.2.0/libgcc.a" ]; then
  echo "=== [2/3] gcc 15.2.0 stage1 $(date -u +%H:%M:%S)"
  rm -rf "$WORK/gcc"; mkdir -p "$WORK/gcc"; cd "$WORK/gcc"
  "$SRC/gcc-15.2.0/configure" \
    --target=riscv32-unknown-elf --prefix="$PREFIX" \
    --with-arch=rv32imc --with-abi=ilp32 \
    --enable-languages=c --without-headers --with-newlib \
    --disable-threads --disable-shared --disable-libssp --disable-libgomp \
    --disable-libquadmath --disable-libatomic --disable-libitm \
    --disable-libstdcxx --disable-libvtv --disable-libssp \
    --disable-nls --disable-werror --disable-multilib \
    --with-system-zlib=no \
    >"$LOG/gcc-configure.log" 2>&1
  make -j6 all-gcc >"$LOG/gcc-make-gcc.log" 2>&1
  make -j6 all-target-libgcc >"$LOG/gcc-make-libgcc.log" 2>&1
  make install-gcc >"$LOG/gcc-install-gcc.log" 2>&1
  make install-target-libgcc >"$LOG/gcc-install-libgcc.log" 2>&1
  echo "=== gcc stage1 done $(date -u +%H:%M:%S)"
fi
"$PREFIX/bin/riscv32-unknown-elf-gcc" --version | head -1

# --- 3) picolibc 1.8.6（meson + ninja） ---
if [ ! -f "$PREFIX/lib/libc.a" ]; then
  echo "=== [3/3] picolibc ${PICOLIBC_VER} $(date -u +%H:%M:%S)"
  MESON=/glibc-lab/src/meson-1.3.2/meson.py
  NINJA=$(command -v ninja || echo /glibc-lab/src/ninja-1.11.1/ninja)
  PY=python3
  [ -f "$MESON" ] || { echo "TOOLCHAIN_FAIL: 缺 meson"; exit 1; }
  cat > "$WORK/picolibc-cross.txt" <<CROSS
[binaries]
c = '$PREFIX/bin/riscv32-unknown-elf-gcc'
ar = '$PREFIX/bin/riscv32-unknown-elf-ar'
as = '$PREFIX/bin/riscv32-unknown-elf-as'
ranlib = '$PREFIX/bin/riscv32-unknown-elf-ranlib'
strip = '$PREFIX/bin/riscv32-unknown-elf-strip'
objcopy = '$PREFIX/bin/riscv32-unknown-elf-objcopy'
objdump = '$PREFIX/bin/riscv32-unknown-elf-objdump'
size = '$PREFIX/bin/riscv32-unknown-elf-size'
[built-in options]
c_args = ['-march=rv32imc_zicsr', '-mabi=ilp32']
[host_machine]
system = 'none'
cpu_family = 'riscv32'
cpu = 'riscv32'
endian = 'little'
CROSS
  rm -rf "$WORK/picolibc-build"
  "$PY" "$MESON" setup "$WORK/picolibc-build" "$TARBALLS/picolibc-${PICOLIBC_VER}" \
    --cross-file "$WORK/picolibc-cross.txt" --prefix "$PREFIX" --buildtype release \
    -Dmultilib=false -Dtests=false >"$LOG/picolibc-configure.log" 2>&1
  "$NINJA" -C "$WORK/picolibc-build" -j8 >"$LOG/picolibc-make.log" 2>&1
  "$NINJA" -C "$WORK/picolibc-build" install >"$LOG/picolibc-install.log" 2>&1
  echo "=== picolibc done $(date -u +%H:%M:%S)"
fi

echo "=== versions"
"$PREFIX/bin/riscv32-unknown-elf-gcc" -dumpversion
"$PREFIX/bin/riscv32-unknown-elf-ld" --version | head -1
ls -la "$PREFIX/lib/libc.a" "$PREFIX/lib/gcc/riscv32-unknown-elf/15.2.0/picolibc.specs" 2>/dev/null || true
sha256sum "$PREFIX/bin/riscv32-unknown-elf-gcc" "$PREFIX/bin/riscv32-unknown-elf-ld" | cut -c1-32,65-
echo "=== toolchain size: $(du -sh "$PREFIX" | cut -f1)"
echo "RISCV32_TOOLCHAIN_OK prefix=$PREFIX $(date -u +%Y-%m-%dT%H:%M:%SZ)"

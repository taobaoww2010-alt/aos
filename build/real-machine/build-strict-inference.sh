#!/usr/bin/env bash
# 严格链交叉编译单二进制 aos-strict-inference：
#   GCC 15.2.0 + sysroot-p6 + pinned llama.cpp 静态库 + vendor(cpp-httplib/nlohmann/hash)
#   产出：单 ELF64 二进制 + SHA256SUMS + 二进制属性门卫（.comment=15.2.0 / NEEDED 白名单）
#
# 全部在构建机执行，零真机写盘；失败即 fail-closed，绝不伪造编译成功。
#
# 用法（构建机 aos-builder）：
#   ./build/real-machine/build-strict-inference.sh
#   JOBS=4 LLAMA_SRC=/glibc-lab/work/strict-inference/llama.cpp \
#     OUT_DIR=/tmp/aos-strict-inference-out ./build/real-machine/build-strict-inference.sh
#   BUILD_MODE=native ...   # 仅用于模型质量门实测，非严格链产物
set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
STRICT_DIR="$SCRIPT_DIR/strict-inference"
# 允许调用方用 AOS_ARCH_FLAGS 覆盖（仅 BUILD_MODE=native 诊断用；strict 默认 pins.env 的 v3）
AOS_ARCH_FLAGS_OVERRIDE=${AOS_ARCH_FLAGS:-}
# shellcheck source=strict-inference/pins.env
source "$STRICT_DIR/pins.env"
if [ -n "$AOS_ARCH_FLAGS_OVERRIDE" ]; then
  AOS_ARCH_FLAGS=$AOS_ARCH_FLAGS_OVERRIDE
fi

LLAMA_SRC=${LLAMA_SRC:-/glibc-lab/work/strict-inference/llama.cpp}
WORK_DIR=${WORK_DIR:-/glibc-lab/work/strict-inference}
OUT_DIR=${OUT_DIR:-/tmp/aos-strict-inference-out}
BUILD_DIR=${BUILD_DIR:-$WORK_DIR/build-strict}
BUILD_MODE=${BUILD_MODE:-strict}
JOBS=${JOBS:-4}

die(){ echo "BUILD_STRICT_FAIL: $*" >&2; exit 1; }
ok(){ echo "BUILD_STRICT_OK: $*"; }

[ "$BUILD_MODE" = "strict" ] || [ "$BUILD_MODE" = "native" ] \
  || die "BUILD_MODE 仅支持 strict|native，当前=$BUILD_MODE"
[ -f "$STRICT_DIR/aos-strict-inference.cpp" ] || die "缺源码 $STRICT_DIR/aos-strict-inference.cpp"
[ -f "$STRICT_DIR/aos_strict_protocol.hpp" ] || die "缺头文件 $STRICT_DIR/aos_strict_protocol.hpp"
[ -f "$STRICT_DIR/CMakeLists.txt" ] || die "缺目标定义 $STRICT_DIR/CMakeLists.txt"
[ -f "$STRICT_DIR/llama-aos.patch" ] || die "缺补丁 $STRICT_DIR/llama-aos.patch"
[ -f "$STRICT_DIR/model-manifest.schema.json" ] || die "缺 schema $STRICT_DIR/model-manifest.schema.json"

for tool in cmake patch readelf file sha256sum git python3; do
  command -v "$tool" >/dev/null 2>&1 || die "缺工具 $tool"
done

if [ "$BUILD_MODE" = "strict" ]; then
  export PATH="$CROSS_BIN:$PATH"
  [ -x "$CROSS_BIN/${CROSS_PREFIX}gcc-15.2.0" ] || die "缺严格链 GCC 15.2.0: $CROSS_BIN"
  [ -x "$CROSS_BIN/${CROSS_PREFIX}g++" ] || die "缺严格链 g++: $CROSS_BIN"
  [ -d "$SYSROOT/usr/lib" ] || die "缺 sysroot: $SYSROOT"
  "$CROSS_BIN/${CROSS_PREFIX}gcc" -dumpversion | grep -q "^15\.2\.0" \
    || die "工具链版本非 15.2.0：$("$CROSS_BIN/${CROSS_PREFIX}gcc" -dumpversion)"
fi

echo "=== 1/5 锁定 pinned llama.cpp ($LLAMA_COMMIT) ==="
mkdir -p "$WORK_DIR" "$OUT_DIR"
if [ ! -d "$LLAMA_SRC/.git" ]; then
  git clone --filter=blob:none --no-checkout "$LLAMA_REPO" "$LLAMA_SRC" \
    || die "clone $LLAMA_REPO 失败"
fi
(
  cd "$LLAMA_SRC"
  if [ "$(git rev-parse HEAD 2>/dev/null || true)" != "$LLAMA_COMMIT" ]; then
    git fetch --depth 1 origin "$LLAMA_COMMIT" || die "git fetch $LLAMA_COMMIT 失败"
    git checkout -f "$LLAMA_COMMIT" || die "git checkout $LLAMA_COMMIT 失败"
  fi
  [ "$(git rev-parse HEAD)" = "$LLAMA_COMMIT" ] || die "llama.cpp HEAD 未锁定到 pinned commit"
)
ok "llama.cpp HEAD=$LLAMA_COMMIT"

echo "=== 2/5 应用确定性补丁并注入严格链源码 ==="
# 清掉上一轮注入的 CMakeLists 副本，使 patch 的 new-file hunk 在重复执行时也干净
rm -f "$LLAMA_SRC/tools/aos-strict-inference/CMakeLists.txt"
if ! grep -q "LLAMA_AOS_STRICT" "$LLAMA_SRC/CMakeLists.txt"; then
  ( cd "$LLAMA_SRC" && patch -p1 --forward < "$STRICT_DIR/llama-aos.patch" ) \
    || die "llama-aos.patch 应用失败"
fi
grep -q "LLAMA_AOS_STRICT" "$LLAMA_SRC/CMakeLists.txt" || die "补丁未挂入顶层 CMakeLists"
grep -q "LLAMA_AOS_STRICT" "$LLAMA_SRC/vendor/CMakeLists.txt" || die "补丁未挂入 vendor/CMakeLists"
# 补丁创建目标目录骨架，随后以配方文件覆盖，保证配方与目标树逐字节一致
mkdir -p "$LLAMA_SRC/tools/aos-strict-inference"
install -m 0644 "$STRICT_DIR/CMakeLists.txt" "$LLAMA_SRC/tools/aos-strict-inference/CMakeLists.txt"
install -m 0644 "$STRICT_DIR/aos_strict_protocol.hpp" "$LLAMA_SRC/tools/aos-strict-inference/aos_strict_protocol.hpp"
install -m 0644 "$STRICT_DIR/aos-strict-inference.cpp" "$LLAMA_SRC/tools/aos-strict-inference/aos-strict-inference.cpp"
cmp -s "$STRICT_DIR/CMakeLists.txt" "$LLAMA_SRC/tools/aos-strict-inference/CMakeLists.txt" \
  || die "CMakeLists.txt 与配方不一致"
ok "llama-aos.patch 已就位（幂等）"

echo "=== 3/5 配置 CMake ==="
rm -rf "$BUILD_DIR"
mkdir -p "$BUILD_DIR"
TOOLCHAIN_FILE="$BUILD_DIR/aos-cross.cmake"
if [ "$BUILD_MODE" = "strict" ]; then
  cat > "$TOOLCHAIN_FILE" <<EOF
set(CMAKE_SYSTEM_NAME Linux)
set(CMAKE_SYSTEM_PROCESSOR x86_64)
set(CMAKE_C_COMPILER   "$CROSS_BIN/${CROSS_PREFIX}gcc")
set(CMAKE_CXX_COMPILER "$CROSS_BIN/${CROSS_PREFIX}g++")
set(CMAKE_AR           "$CROSS_BIN/${CROSS_PREFIX}ar")
set(CMAKE_RANLIB       "$CROSS_BIN/${CROSS_PREFIX}ranlib")
set(CMAKE_STRIP        "$CROSS_BIN/${CROSS_PREFIX}strip")
set(CMAKE_SYSROOT      "$SYSROOT")
set(CMAKE_FIND_ROOT_PATH "$SYSROOT")
set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_PACKAGE ONLY)
set(CMAKE_TRY_COMPILE_TARGET_TYPE STATIC_LIBRARY)
EOF
  EXTRA_CMAKE=(-DCMAKE_TOOLCHAIN_FILE="$TOOLCHAIN_FILE")
  C_FLAGS="$AOS_ARCH_FLAGS -static-libgcc"
  CXX_FLAGS="$AOS_ARCH_FLAGS -static-libstdc++ -static-libgcc"
  EXE_LINK_FLAGS="-static-libstdc++ -static-libgcc"
else
  # 仅构建机质量门诊断：禁用 ggml-cpu 的 AVX2/FMA 目标码，使 QEMU 虚拟 CPU 也能实跑
  EXTRA_CMAKE=(-DGGML_AVX=OFF -DGGML_AVX2=OFF -DGGML_FMA=OFF -DGGML_BMI2=OFF
               -DGGML_SSE42=OFF -DGGML_F16C=OFF)
  C_FLAGS="$AOS_ARCH_FLAGS"
  CXX_FLAGS="$AOS_ARCH_FLAGS"
  EXE_LINK_FLAGS=""
fi

read -r -a CMAKE_FLAG_ARRAY <<< "$CMAKE_FLAGS"
cmake -S "$LLAMA_SRC" -B "$BUILD_DIR" -G Ninja \
  "${EXTRA_CMAKE[@]}" \
  "${CMAKE_FLAG_ARRAY[@]}" \
  -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_C_FLAGS="$C_FLAGS" \
  -DCMAKE_CXX_FLAGS="$CXX_FLAGS" \
  -DCMAKE_EXE_LINKER_FLAGS="$EXE_LINK_FLAGS" \
  -DAOS_ARCH_FLAGS="$AOS_ARCH_FLAGS" \
  -DLLAMA_AOS_STRICT=ON \
  > "$OUT_DIR/cmake-configure.log" 2>&1 || {
    tail -60 "$OUT_DIR/cmake-configure.log" >&2
    die "cmake configure 失败，详见 $OUT_DIR/cmake-configure.log"
  }
ok "cmake configure 完成"

echo "=== 4/5 编译单二进制 ==="
cmake --build "$BUILD_DIR" --target aos-strict-inference -j "$JOBS" \
  > "$OUT_DIR/cmake-build.log" 2>&1 || {
    tail -80 "$OUT_DIR/cmake-build.log" >&2
    die "cmake build 失败，详见 $OUT_DIR/cmake-build.log"
  }
BIN="$BUILD_DIR/bin/aos-strict-inference"
[ -x "$BIN" ] || die "产物不存在: $BIN"

if [ "$BUILD_MODE" = "strict" ]; then
  OUT_BIN="$OUT_DIR/aos-strict-inference"
  install -m 0755 "$BIN" "$OUT_BIN"
  # 严格链二进制体积预算 ≤10 MiB：交叉 strip 去掉调试符号，不动 .comment
  "$CROSS_BIN/${CROSS_PREFIX}strip" --strip-all "$OUT_BIN"
  echo "$OUT_BIN"
else
  OUT_BIN="$OUT_DIR/aos-strict-inference-native"
  cp -f "$BIN" "$OUT_BIN"
  echo "BUILD_STRICT_WARN: BUILD_MODE=native 仅用于模型质量门实测，非严格链产物" >&2
fi

echo "=== 5/5 产物属性门卫 + SHA256SUMS ==="
file "$OUT_BIN"
file "$OUT_BIN" | grep -q "ELF 64-bit" || die "产物非 ELF64"
readelf -p .comment "$OUT_BIN" | tee "$OUT_DIR/binary-comment.txt"
if [ "$BUILD_MODE" = "strict" ]; then
  readelf -p .comment "$OUT_BIN" | grep -q "15.2.0" || die ".comment 不含 GCC 15.2.0"
  NEEDED=$(readelf -d "$OUT_BIN" | grep "(NEEDED)" | sed -E 's/.*\[([^]]+)\].*/\1/' | sort -u)
  echo "NEEDED:"; printf '%s\n' "$NEEDED"
  printf '%s\n' "$NEEDED" > "$OUT_DIR/binary-needed.txt"
  while IFS= read -r lib; do
    [ -n "$lib" ] || continue
    case "$lib" in
      libc.so.6|libm.so.6|libpthread.so.0|libdl.so.2|librt.so.1|ld-linux-x86-64.so.2) ;;
      *) die "NEEDED 含非白名单动态库: $lib" ;;
    esac
  done <<< "$NEEDED"
  if printf '%s\n' "$NEEDED" | grep -qE 'libstdc\+\+\.so\.6|libgcc_s\.so\.1|libssl|libcurl'; then
    die "NEEDED 含被禁动态库"
  fi
  ok ".comment=15.2.0 且 NEEDED 仅 glibc 系列"
fi

SHA=$(sha256sum "$OUT_BIN" | awk '{print $1}')
printf '%s\n' "$SHA" > "$OUT_DIR/binary-sha256.txt"
(
  cd "$SCRIPT_DIR"
  sha256sum \
    build-strict-inference.sh \
    fetch-strict-model.sh \
    strict-inference/pins.env \
    strict-inference/model-registry.json \
    strict-inference/llama-aos.patch \
    strict-inference/CMakeLists.txt \
    strict-inference/aos_strict_protocol.hpp \
    strict-inference/aos-strict-inference.cpp \
    strict-inference/aos-inference.service \
    strict-inference/model-manifest.schema.json \
    "$(realpath "$OUT_BIN")"
) > "$OUT_DIR/SHA256SUMS"
( cd "$SCRIPT_DIR" && sha256sum -c "$OUT_DIR/SHA256SUMS" )
ok "BUILD_MODE=$BUILD_MODE 完成 binary=$OUT_BIN sha256=$SHA"

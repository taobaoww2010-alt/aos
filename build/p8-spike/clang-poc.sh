#!/bin/bash
# P8 spike-A（D1=B）：验证"严格链 GCC 15.2.0 能否编出带 BPF 后端的 clang"。
#
# 目的与边界（务必先读）：
#   这是 D1=B 的低成本可行性 PoC（2-4 人天），**不是**最终严格链产物。
#   它回答一个问题：GCC 15.2.0 + libstdc++ 作为宿主 C++ 工具链，能否编译出
#   支持 `clang -target bpf` 的 clang？过了 → D1=B 技术风险清零，再投入 CMake/
#   Python 链中链做正式自举；过不了 → 止损回 D1=A，如实上报。
#   PoC 产物落在 $WORK，不进 sysroot3，不冒充严格链交付物。
#
# 一手依据：LLVM Getting Started 官方要求宿主 C++ 编译器最低 GCC 7.4
#   （https://llvm.org/docs/GettingStarted.html），GCC 15.2.0 远超门槛；
#   CMake bootstrap 只需 C+C++ 编译器+make，不需预装 cmake
#   （https://github.com/Kitware/CMake/blob/master/bootstrap）；
#   systemd v255 meson.build 要 clang>=10 且支持 `clang -target bpf`。
#   LLVM 23.1.8 llvm/CMakeLists.txt 一手：cmake_minimum_required 3.20.0，
#   LLVM_REQUIRED_CXX_STANDARD 17（LLVM 24 起 CMake 门槛才升到 3.31）。
#
# 源码 pin（S1 一手查证，见 p8-s1-pin-llvm-cmake-2026-12-17.md）：
#   llvm-project-23.1.8.src.tar.xz  3c29e3e3f31b01df916fabbbf3590bb1901e6e88f96daa1891f9722a33916433
#     （LLVM 官方 GitHub release attestation 的 subject.sha256，另有 .sig GPG）
#   cmake-3.31.12.tar.gz            5f3fd5a54dfa65602bdbed64f981a72673cc19f2d304cc2955cf0dfa0cfd8272
#     （CMake 官方 cmake-3.31.12-SHA-256.txt）
#   两个 tarball 均逐字节校验，哈希不符即 fail-closed。
#
# 在 Linux 构建机执行：
#   AOS_GLIBC_LAB=/glibc-lab ./build/p8-spike/clang-poc.sh
#   ./build/p8-spike/clang-poc.sh --smoke-only   # 只验已产出的 clang
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/../minimal-vm/common.sh"

LAB=${AOS_GLIBC_LAB:-/glibc-lab}
WORK=$LAB/work/p8-spike-clang
DISTFILES=${AOS_DISTFILES:-$HOME/aos-bootstrap/live-bootstrap/distfiles}
JOBS=${JOBS:-7}
LLVM_VER=${AOS_LLVM_VER:-23.1.8}
CMAKE_VER=${AOS_CMAKE_VER:-3.31.12}
# 版本与哈希成对绑定：覆盖版本时必须同时覆盖对应 SHA256，否则校验必失败。
LLVM_SHA256=${AOS_LLVM_SHA256:-3c29e3e3f31b01df916fabbbf3590bb1901e6e88f96daa1891f9722a33916433}
CMAKE_SHA256=${AOS_CMAKE_SHA256:-5f3fd5a54dfa65602bdbed64f981a72673cc19f2d304cc2955cf0dfa0cfd8272}

say() { echo "=== $* ==="; }
ok()  { echo "  ok    $*"; }

SMOKE_ONLY=0
case ${1:-} in
    --smoke-only) SMOKE_ONLY=1 ;;
    '') ;;
    *) die "usage: $0 [--smoke-only]" ;;
esac

CLANG_BIN=$WORK/llvm-project/build/bin/clang
CMAKE_BIN=$WORK/cmake-$CMAKE_VER/build/bin/cmake

if [ "$SMOKE_ONLY" -eq 1 ]; then
    [ -x "$CLANG_BIN" ] || die "--smoke-only 需要已产出的 clang: $CLANG_BIN"
else
    # --- 前置检查（fail-closed，不用宿主预编译件冒充）---
    say "0/4 前置：宿主 C/C++ 编译器与 C++ 标准库"
    HOST_CC=${AOS_HOST_CC:-x86_64-unknown-linux-gnu-gcc}
    HOST_CXX=${AOS_HOST_CXX:-x86_64-unknown-linux-gnu-g++}
    command -v "$HOST_CC"  >/dev/null 2>&1 || HOST_CC=gcc
    command -v "$HOST_CXX" >/dev/null 2>&1 || HOST_CXX=g++
    command -v "$HOST_CC"  >/dev/null 2>&1 || die "缺 C 编译器（LLVM 与 CMake bootstrap 都需要）"
    command -v "$HOST_CXX" >/dev/null 2>&1 || die "缺 C++ 编译器（LLVM 硬性要求宿主 C++ 工具链）"
    # C++17 探测：不满足则 LLVM/CMake 都编不了，直接 fail-closed。
    # CXXFLAGS 可注入 --sysroot/-I 指向严格链 libstdc++；默认探测走宿主标准库，
    # PoC 阶段仅验证"编译器能力"，正式自举时另由 CXXFLAGS 锁定严格链标准库。
    PROBE_DIR=$(mktemp -d)
    printf '#if __cplusplus < 201703L\n#error no C++17\n#endif\nint main(){}\n' > "$PROBE_DIR/probe.cpp"
    "$HOST_CXX" ${AOS_CXXFLAGS:-} -std=c++17 -c "$PROBE_DIR/probe.cpp" -o "$PROBE_DIR/probe.o" \
        || die "宿主 C++ 编译器不支持 C++17（LLVM 与 CMake 都要求）"
    rm -rf "$PROBE_DIR"
    ok "宿主 C=$HOST_CC  C++=$HOST_CXX 通过 C++17 探测（须为严格链 GCC 15.2 或明确记录的等价物）"

    # 源码 pin 已由 S1 一手查证（见脚本头注释）；要求显式路径 + 逐字节校验，不自动下载。
    LLVM_TARBALL=${AOS_LLVM_TARBALL:-$DISTFILES/llvm-project-$LLVM_VER.src.tar.xz}
    CMAKE_TARBALL=${AOS_CMAKE_TARBALL:-$DISTFILES/cmake-$CMAKE_VER.tar.gz}
    [ -f "$LLVM_TARBALL" ]  || die "缺 LLVM 源码: ${LLVM_TARBALL}（摄入后跑 preflight）"
    [ -f "$CMAKE_TARBALL" ] || die "缺 CMake 源码: ${CMAKE_TARBALL}（LLVM 构建的前置）"
    verify_sha256 "$LLVM_SHA256"  "$LLVM_TARBALL"   || die "LLVM 源码哈希不符，拒绝构建（不是钉的版本）"
    verify_sha256 "$CMAKE_SHA256" "$CMAKE_TARBALL"  || die "CMake 源码哈希不符，拒绝构建（不是钉的版本）"
    ok "LLVM/CMake 源码 SHA256 与 S1 pin 逐字节一致"

    [ ! -e "$WORK" ] || die "拒绝复用已有的 ${WORK}（PoC 每次从干净树开始）"
    mkdir -p "$WORK"

    # --- 1/4 bootstrap CMake（不需预装 cmake）---
    say "1/4 bootstrap CMake ${CMAKE_VER}（CC/CXX=严格链 GCC，生成器 Unix Makefiles）"
    tar -C "$WORK" -xf "$CMAKE_TARBALL"
    cd "$WORK/cmake-$CMAKE_VER"
    CC="$HOST_CC" CXX="$HOST_CXX" ./bootstrap \
        --parallel="$JOBS" --generator="Unix Makefiles" \
        > "$WORK/cmake-bootstrap.log" 2>&1 \
        || { tail -40 "$WORK/cmake-bootstrap.log"; die "CMake bootstrap 失败"; }
    make -j"$JOBS" > "$WORK/cmake-make.log" 2>&1 \
        || { tail -40 "$WORK/cmake-make.log"; die "CMake 编译失败"; }
    [ -x "$CMAKE_BIN" ] || die "bootstrap 后未找到 cmake: $CMAKE_BIN"
    "$CMAKE_BIN" --version | head -1
    echo "CMAKE_POC_OK"

    # --- 2/4 配置 LLVM：只编 clang + BPF target + Release ---
    say "2/4 配置 LLVM ${LLVM_VER}（仅 clang + BPF target + Release，压体积）"
    tar -C "$WORK" -xf "$LLVM_TARBALL"
    mkdir -p "$WORK/llvm-project/build" && cd "$WORK/llvm-project/build"
    "$CMAKE_BIN" -G "Unix Makefiles" \
        -S "$WORK/llvm-project/llvm" \
        -DCMAKE_BUILD_TYPE=Release \
        -DCMAKE_C_COMPILER="$HOST_CC" \
        -DCMAKE_CXX_COMPILER="$HOST_CXX" \
        -DLLVM_ENABLE_PROJECTS=clang \
        -DLLVM_TARGETS_TO_BUILD=BPF \
        -DLLVM_INCLUDE_TESTS=OFF \
        -DLLVM_INCLUDE_EXAMPLES=OFF \
        -DLLVM_INCLUDE_BENCHMARKS=OFF \
        -DLLVM_BUILD_STATIC=OFF \
        > "$WORK/llvm-configure.log" 2>&1 \
        || { tail -50 "$WORK/llvm-configure.log"; die "LLVM configure 失败"; }

    # --- 3/4 编译 clang ---
    say "3/4 编译 clang（$JOBS 并行，Release）"
    make -j"$JOBS" clang > "$WORK/llvm-make.log" 2>&1 \
        || { tail -60 "$WORK/llvm-make.log"; die "clang 编译失败——记录日志上报，D1=B 成本上修"; }
    [ -x "$CLANG_BIN" ] || die "未找到产物 clang: $CLANG_BIN"

    # --- 4/4 验收：clang -target bpf 后端可用 ---
    say "4/4 验收 BPF 后端"
    "$CLANG_BIN" --version | head -1
fi

# --smoke-only 与正常流程共用验收段
"$CLANG_BIN" -target bpf --print-supported-cpus > "$WORK/clang-bpf-probe.log" 2>&1 \
    || { cat "$WORK/clang-bpf-probe.log"; die "clang 不支持 -target bpf，PoC 失败"; }
printf 'int f(void){return 0;}\n' > "$WORK/probe.c"
"$CLANG_BIN" -target bpf -O2 -c "$WORK/probe.c" -o "$WORK/probe.bpf.o" \
    || die "clang -target bpf 无法编译最小 BPF 程序"
[ -s "$WORK/probe.bpf.o" ] || die "BPF 目标文件为空"

say "结论"
echo "CLANG_BPF_POC_PASS"
echo "  clang: $CLANG_BIN"
echo "  BPF 后端探测: $(head -1 "$WORK/clang-bpf-probe.log")"
echo "  说明：这是 PoC 产物（在 ${WORK}），未进 sysroot3；正式自举仍需 Python+CMake 严格链中链。"

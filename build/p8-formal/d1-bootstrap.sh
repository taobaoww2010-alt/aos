#!/bin/bash
# P8 D1 正式链：从 pinned 源码自编 zlib / OpenSSL / CMake / LLVM+clang+llvm-strip。
#
# 与 build/p8-spike/clang-poc.sh 的区别：PoC 的 CMake 用 -DCMAKE_USE_OPENSSL=OFF
# 关掉 TLS 能力只为验证 clang 可行性；这里必须把 OpenSSL 3.5.10 编进严格链，
# CMake 带 TLS，最终 clang/llvm-strip 安装到独立 prefix 并做纯度验收。
# 产物未经验收前不进 sysroot3，不冒充严格链交付物。
#
# 阶段：deps | cmake | llvm | verify | all
#   deps   zlib 1.4 + OpenSSL 3.5.10（静态库，cross2 GCC 15.2）
#   cmake  带 OPENSSL_ROOT_DIR 的 CMake 3.31.12
#   llvm   LLVM 23.1.8 + clang + llvm-strip（BPF target），安装到 prefix
#   verify 产物版本 / BPF 后端 / .comment 纯度 / loader 绑定
#
# 一手依据：
#   OpenSSL INSTALL.md（3.5.10）：交叉编译必须手动 ./Configure <target>，
#     --cross-compile-prefix=<PREFIX>，--openssldir 是目标系统路径；
#     不要混用 gcc 与系统编译器编译不同部分（unresolved symbols）。
#   LLVM 23.1.8 llvm/CMakeLists.txt：CMake≥3.20，CXX17。
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/../minimal-vm/common.sh"

LAB=${AOS_GLIBC_LAB:-/glibc-lab}
PREFIX=${AOS_D1_PREFIX:-$LAB/p8-formal/prefix}
WORK=${AOS_D1_WORK:-$LAB/work/p8-formal}
DISTFILES=${AOS_DISTFILES:-$HOME/aos-bootstrap/live-bootstrap/distfiles}
JOBS=${JOBS:-3}

CC=${AOS_D1_CC:-x86_64-unknown-linux-gnu-gcc}
CXX=${AOS_D1_CXX:-x86_64-unknown-linux-gnu-g++}
PYTHON=${AOS_D1_PYTHON:-$LAB/tools3/build-python-3.11/bin/python3.11}
STRICT_LD=$LAB/sysroot3/usr/lib/ld-linux-x86-64.so.2
STRICT_LDFLAGS="-Wl,--dynamic-linker,${STRICT_LD} -Wl,-rpath,${LAB}/sysroot3/usr/lib -Wl,-rpath,${LAB}/cross2/x86_64-unknown-linux-gnu/lib64"
export PATH="$PREFIX/bin:$LAB/cross2/bin:$LAB/tools3/usr/bin:$PATH"

ZLIB_VER=1.4
OPENSSL_VER=3.5.10
CMAKE_VER=3.31.12
LLVM_VER=23.1.8
ZLIB_SHA=02dd159783677a749c04adbdd02b55b8a2bcc7e054f51b76b549199a916ad584
OPENSSL_SHA=809c73022dfbda5dc7c6c6908cb838d59cbbace61c02f4e6b5cbf0b3c456ca03
CMAKE_SHA=5f3fd5a54dfa65602bdbed64f981a72673cc19f2d304cc2955cf0dfa0cfd8272
LLVM_SHA=3c29e3e3f31b01df916fabbbf3590bb1901e6e88f96daa1891f9722a33916433

say() { echo "=== $* ==="; }
ok() { echo "  ok    $*"; }

# OpenSSL linux-x86_64 默认把库装进 lib64，zlib 进 lib；两者都是同一个 prefix。
find_lib() {
    for dir in "$PREFIX/lib" "$PREFIX/lib64"; do
        if [ -f "$dir/$1" ]; then printf '%s\n' "$dir/$1"; return 0; fi
    done
    return 1
}

STAGE=${1:-all}
case $STAGE in deps|cmake|llvm|verify|all) ;; *) die "usage: $0 [deps|cmake|llvm|verify|all]" ;; esac

preflight() {
    say "前置：严格链工具、Python 与源码 pin"
    command -v "$CC" >/dev/null 2>&1 || die "缺严格链 C 编译器 $CC"
    command -v "$CXX" >/dev/null 2>&1 || die "缺严格链 C++ 编译器 $CXX"
    [ -x "$STRICT_LD" ] || die "缺 pass3 loader: $STRICT_LD"
    [ -x "$PYTHON" ] || die "缺严格链 build Python: $PYTHON"
    "$PYTHON" --version
    for spec in \
        "zlib-$ZLIB_VER.tar.gz:$ZLIB_SHA" \
        "openssl-$OPENSSL_VER.tar.gz:$OPENSSL_SHA" \
        "cmake-$CMAKE_VER.tar.gz:$CMAKE_SHA" \
        "llvm-project-$LLVM_VER.src.tar.xz:$LLVM_SHA"; do
        name=${spec%%:*}
        sha=${spec#*:}
        path=$DISTFILES/$name
        [ -f "$path" ] || die "缺源码: $path"
        verify_sha256 "$sha" "$path" || die "源码哈希不符: $name"
        ok "$name SHA256 pin 一致"
    done
    mkdir -p "$WORK" "$PREFIX"
    # 所有阶段共享同一组严格链链接参数，避免不同阶段混用宿主 loader。
    CFLAGS_BASE="-O2 ${STRICT_LDFLAGS}"
    CXXFLAGS_BASE="-O2 ${STRICT_LDFLAGS}"
}

stage_deps() {
    say "1/4 zlib $ZLIB_VER（静态，cross2 GCC 15.2）"
    if [ -f "$PREFIX/lib/libz.a" ]; then
        ok "已有 libz.a，跳过（阶段可断点续跑）"
    else
    [ ! -e "$WORK/zlib-$ZLIB_VER" ] || die "拒绝复用已有目录 $WORK/zlib-$ZLIB_VER"
    tar -C "$WORK" -xf "$DISTFILES/zlib-$ZLIB_VER.tar.gz"
    cd "$WORK/zlib-$ZLIB_VER"
    CC="$CC" CFLAGS="$CFLAGS_BASE" ./configure --prefix="$PREFIX" --static \
        > "$WORK/zlib-configure.log" 2>&1 \
        || { tail -30 "$WORK/zlib-configure.log"; die "zlib configure 失败"; }
    make -j"$JOBS" > "$WORK/zlib-make.log" 2>&1 \
        || { tail -30 "$WORK/zlib-make.log"; die "zlib 编译失败"; }
    make install > "$WORK/zlib-install.log" 2>&1 \
        || { tail -30 "$WORK/zlib-install.log"; die "zlib 安装失败"; }
    [ -f "$PREFIX/lib/libz.a" ] || die "未产出 libz.a"
    ok "libz.a 已安装到 $PREFIX/lib"
    fi

    say "2/4 OpenSSL $OPENSSL_VER（静态 libssl/libcrypto，交叉配置 linux-x86_64）"
    if find_lib libcrypto.a >/dev/null && find_lib libssl.a >/dev/null; then
        ok "已有 libcrypto.a/libssl.a，跳过"
    else
    # 上一次失败会留下半成品源码树；只允许清理这个精确路径。
    [ ! -e "$WORK/openssl-$OPENSSL_VER" ] || rm -rf "$WORK/openssl-$OPENSSL_VER"
    tar -C "$WORK" -xf "$DISTFILES/openssl-$OPENSSL_VER.tar.gz"
    cd "$WORK/openssl-$OPENSSL_VER"
    # INSTALL.md：交叉编译必须手动 Configure；--openssldir 是目标路径；
    # CC/CXX 只给基础名，工具前缀由 --cross-compile-prefix 加（否则会叠成双前缀）；
    # 全程用同一个 cross2 前缀，禁止混用宿主 gcc 造成 unresolved symbols。
    CC=gcc CXX=g++ \
    CFLAGS="$CFLAGS_BASE -I$PREFIX/include" \
    LDFLAGS="$STRICT_LDFLAGS -L$PREFIX/lib -L$PREFIX/lib64" \
        ./Configure linux-x86_64 \
            --cross-compile-prefix=x86_64-unknown-linux-gnu- \
            --prefix="$PREFIX" --openssldir="$PREFIX/ssl" \
            no-shared no-tests no-docs \
            > "$WORK/openssl-configure.log" 2>&1 \
        || { tail -50 "$WORK/openssl-configure.log"; die "OpenSSL Configure 失败"; }
    make -j"$JOBS" > "$WORK/openssl-make.log" 2>&1 \
        || { tail -60 "$WORK/openssl-make.log"; die "OpenSSL 编译失败"; }
    make install_sw > "$WORK/openssl-install.log" 2>&1 \
        || { tail -40 "$WORK/openssl-install.log"; die "OpenSSL 安装失败"; }
    fi
    for lib in libcrypto.a libssl.a; do
        libpath=$(find_lib "$lib") || die "未产出 $lib"
        comment=$(readelf -p .comment "$libpath" 2>/dev/null || true)
        case $comment in *15.2.0*) ;; *) die "$lib 的 .comment 无 GCC 15.2.0（可能混入宿主编译器）" ;; esac
    done
    # 运行期 loader 必须能加载严格链 openssl 版本命令（证明链接参数生效）。
    "$PREFIX/bin/openssl" version
    ok "libcrypto.a/libssl.a .comment 为 GCC 15.2.0"
    echo "D1_DEPS_OK"
}

stage_cmake() {
    find_lib libcrypto.a >/dev/null && find_lib libssl.a >/dev/null \
        || die "先跑 deps 阶段"
    say "3/4 CMake $CMAKE_VER（带严格链 OpenSSL，替换 PoC 的 CMAKE_USE_OPENSSL=OFF）"
    if [ -x "$PREFIX/bin/cmake" ]; then
        if grep -q 'Found OpenSSL' "$WORK/cmake-bootstrap.log" \
           && grep -q '3\.5\.10' "$WORK/cmake-bootstrap.log"; then
            "$PREFIX/bin/cmake" --version | head -1
            ok "已安装 cmake 且 bootstrap 证据含严格链 OpenSSL 3.5.10，跳过重编"
            echo "D1_CMAKE_OK"
            return 0
        fi
        die "已安装 cmake 但 bootstrap 日志无严格链 OpenSSL 证据——拒绝默认放行"
    fi
    [ ! -e "$WORK/cmake-$CMAKE_VER" ] || die "拒绝复用已有目录 $WORK/cmake-$CMAKE_VER"
    tar -C "$WORK" -xf "$DISTFILES/cmake-$CMAKE_VER.tar.gz"
    cd "$WORK/cmake-$CMAKE_VER"
    export CFLAGS="$CFLAGS_BASE -I$PREFIX/include -L$PREFIX/lib -L$PREFIX/lib64"
    export CXXFLAGS="$CXXFLAGS_BASE -I$PREFIX/include -L$PREFIX/lib -L$PREFIX/lib64"
    # 交叉编译器场景下 bootstrap 会把宿主 -I/usr/include 注入 flags.make，
    # 与 prefix1 glibc 2.40 头混用导致 L_tmpnam 未定义；必须在 make 前清掉。
    CC="$CC" CXX="$CXX" ./bootstrap \
        --parallel="$JOBS" --generator="Unix Makefiles" \
        --prefix="$PREFIX" \
        -- -DCMAKE_USE_OPENSSL=ON -DOPENSSL_ROOT_DIR="$PREFIX" \
           -DBUILD_TESTING=OFF -DCMAKE_BUILD_TYPE=Release \
        > "$WORK/cmake-bootstrap.log" 2>&1 \
        || { tail -60 "$WORK/cmake-bootstrap.log"; die "CMake bootstrap 失败"; }
    find "$WORK/cmake-$CMAKE_VER" -type f -name flags.make \
        -exec sed -i 's| -I/usr/include||g' {} +
    make -j"$JOBS" > "$WORK/cmake-make.log" 2>&1 \
        || { tail -60 "$WORK/cmake-make.log"; die "CMake 编译失败"; }
    make install > "$WORK/cmake-install.log" 2>&1 \
        || { tail -40 "$WORK/cmake-install.log"; die "CMake 安装失败"; }
    [ -x "$PREFIX/bin/cmake" ] || die "未安装 cmake"
    "$PREFIX/bin/cmake" --version | head -1
    # PoC 是显式关掉 TLS；这里必须反向断言 bootstrap 真的找到了严格链 OpenSSL。
    if ! grep -q 'Found OpenSSL' "$WORK/cmake-bootstrap.log" \
       || ! grep -q '3\.5\.10' "$WORK/cmake-bootstrap.log"; then
        die "bootstrap 未探测到严格链 OpenSSL 3.5.10——不能用 TLS-off 的 PoC 开关蒙混"
    fi
    ok "bootstrap 已链接严格链 OpenSSL 3.5.10（非 PoC 的 CMAKE_USE_OPENSSL=OFF）"
    echo "D1_CMAKE_OK"
}

stage_llvm() {
    [ -x "$PREFIX/bin/cmake" ] || die "先跑 cmake 阶段"
    say "4/4 LLVM $LLVM_VER + clang + llvm-strip（BPF target，安装到 prefix）"
    LLVM_SRC=$WORK/llvm-project-$LLVM_VER.src
    if [ -f "$LLVM_SRC/build/CMakeCache.txt" ]; then
        ok "已有 configure 过的 LLVM build 树，重新对齐隐式 include 后续编"
        cd "$LLVM_SRC/build"
        "$PREFIX/bin/cmake" \
            -DCMAKE_C_IMPLICIT_INCLUDE_DIRECTORIES="$LAB/prefix1/include" \
            -DCMAKE_CXX_IMPLICIT_INCLUDE_DIRECTORIES="$LAB/prefix1/include" \
            . > "$WORK/llvm-reconfigure.log" 2>&1 \
            || { tail -50 "$WORK/llvm-reconfigure.log"; die "LLVM 重新 configure 失败"; }
    else
        [ ! -e "$LLVM_SRC" ] || die "拒绝复用已有的非 configure 源码目录 $LLVM_SRC"
        tar -C "$WORK" -xf "$DISTFILES/llvm-project-$LLVM_VER.src.tar.xz"
        [ -d "$LLVM_SRC/llvm" ] || die "LLVM 源码目录不符合预期"
        mkdir -p "$LLVM_SRC/build"
        cd "$LLVM_SRC/build"
        export CFLAGS="$CFLAGS_BASE -I$PREFIX/include -L$PREFIX/lib -L$PREFIX/lib64"
        export CXXFLAGS="$CXXFLAGS_BASE -I$PREFIX/include -L$PREFIX/lib -L$PREFIX/lib64"
        # 严格链 build Python 只用于 LLVM 构建期生成脚本，不进交付物。
        "$PREFIX/bin/cmake" -G "Unix Makefiles" \
            -S "$LLVM_SRC/llvm" -B "$LLVM_SRC/build" \
            -DCMAKE_BUILD_TYPE=Release \
            -DCMAKE_C_COMPILER="$CC" -DCMAKE_CXX_COMPILER="$CXX" \
            -DCMAKE_INSTALL_PREFIX="$PREFIX" \
            -DPython3_EXECUTABLE="$PYTHON" \
            -DLLVM_ENABLE_PROJECTS=clang \
            -DLLVM_TARGETS_TO_BUILD=BPF \
            -DLLVM_INCLUDE_TESTS=OFF -DLLVM_INCLUDE_EXAMPLES=OFF \
            -DLLVM_INCLUDE_BENCHMARKS=OFF -DLLVM_BUILD_STATIC=OFF \
            -DCMAKE_C_IMPLICIT_INCLUDE_DIRECTORIES="$LAB/prefix1/include" \
            -DCMAKE_CXX_IMPLICIT_INCLUDE_DIRECTORIES="$LAB/prefix1/include" \
            > "$WORK/llvm-configure.log" 2>&1 \
            || { tail -60 "$WORK/llvm-configure.log"; die "LLVM configure 失败"; }
    fi
    # 与 CMake bootstrap 同类问题：configure 会把宿主 -I/usr/include 注入
    # flags.make，宿主 glibc 2.35 头与 prefix1 glibc 2.40 头混用导致
    # L_tmpnam 未定义。必须在 make 之前清掉，且每次续跑都重新清。
    find "$LLVM_SRC/build" -type f -name flags.make \
        -exec sed -i -e 's| -I/usr/include||g' \
                     -e 's| -isystem /usr/include||g' \
                     -e 's| -isystem/usr/include||g' {} +
    ok "已移除 LLVM build 中注入的宿主 -I/-isystem /usr/include"
    cd "$LLVM_SRC/build"
    export CFLAGS="$CFLAGS_BASE -I$PREFIX/include -L$PREFIX/lib -L$PREFIX/lib64"
    export CXXFLAGS="$CXXFLAGS_BASE -I$PREFIX/include -L$PREFIX/lib -L$PREFIX/lib64"
    make -j"$JOBS" clang llvm-strip > "$WORK/llvm-make.log" 2>&1 \
        || { tail -80 "$WORK/llvm-make.log"; die "clang/llvm-strip 编译失败"; }
    cmake --install . --component clang > "$WORK/llvm-install-clang.log" 2>&1 \
        || { tail -40 "$WORK/llvm-install-clang.log"; die "clang 安装失败"; }
    # llvm-strip 是 llvm-objcopy 的符号链接；必须同时装 llvm-objcopy 组件，
    # 否则得到一个断链。见 llvm/tools/llvm-objcopy/CMakeLists.txt: add_llvm_tool_symlink(llvm-strip llvm-objcopy)。
    cmake --install . --component llvm-objcopy > "$WORK/llvm-install-objcopy.log" 2>&1 \
        || { tail -40 "$WORK/llvm-install-objcopy.log"; die "llvm-objcopy 安装失败"; }
    cmake --install . --component llvm-strip > "$WORK/llvm-install-strip.log" 2>&1 \
        || { tail -40 "$WORK/llvm-install-strip.log"; die "llvm-strip 安装失败（尝试手工复制前先上报）"; }
    [ -x "$PREFIX/bin/llvm-objcopy" ] || die "llvm-objcopy 二进制缺失，llvm-strip 会是断链"
    # 内置头（stddef.h/stdarg.h 等）在 clang-resource-headers 组件（clang/lib/Headers/CMakeLists.txt 一手）；
    # clang-headers 装的是 libclang 开发头，不是内置头。缺了它 systemd 编 BPF 程序会找不到内置头。
    cmake --install . --component clang-resource-headers > "$WORK/llvm-install-resource-headers.log" 2>&1 \
        || { tail -40 "$WORK/llvm-install-resource-headers.log"; die "clang 内置头安装失败"; }
    echo "D1_LLVM_OK"
}

stage_verify() {
    say "验收：版本 / BPF 后端 / 纯度 / loader"
    for tool in clang llvm-strip cmake openssl; do
        [ -x "$PREFIX/bin/$tool" ] || die "缺交付工具: $PREFIX/bin/$tool"
        comment=$(readelf -p .comment "$PREFIX/bin/$tool" 2>/dev/null || true)
        case $comment in *15.2.0*) ;; *) die "$tool 的 .comment 无 GCC 15.2.0（可能混入宿主编译器）" ;; esac
        case $comment in *11.4.0*) die "$tool 被宿主 gcc 11.4.0 污染" ;; esac
    done
    "$PREFIX/bin/clang" --version
    "$PREFIX/bin/llvm-strip" --version | head -1
    "$PREFIX/bin/cmake" --version | head -1
    "$PREFIX/bin/openssl" version
    # 内置头必须随 clang 交付：systemd BPF 程序 include <stddef.h> 等。
    resource_dir=$("$PREFIX/bin/clang" -target bpf -print-resource-dir 2>/dev/null || true)
    [ -n "$resource_dir" ] && [ -d "$resource_dir/include" ] \
        || die "clang resource dir 缺失——只装了 clang 而未装 clang-headers"
    [ -f "$resource_dir/include/stddef.h" ] || die "内置头 stddef.h 缺失，BPF 程序无法编译"
    ok "clang 内置头就位: $resource_dir/include"
    printf '#include <stddef.h>\nint f(void){return sizeof(void*) > 0;}\n' > "$WORK/d1-probe.c"
    "$PREFIX/bin/clang" -target bpf -O2 -c "$WORK/d1-probe.c" -o "$WORK/d1-probe.bpf.o" \
        || die "clang -target bpf 无法编译含内置头的 BPF 程序"
    [ -s "$WORK/d1-probe.bpf.o" ] || die "BPF 目标文件为空"
    cat > "$PREFIX/PROVENANCE.txt" <<EOF
AOS_D1_FORMAL_PREFIX=1
created_utc=$(date -u +%Y-%m-%dT%H:%M:%SZ)
compiler=$CC / $CXX (GCC 15.2.0 strict bootstrap chain)
build_python=$PYTHON (build-time only, not shipped)
zlib=$ZLIB_VER sha256=$ZLIB_SHA
openssl=$OPENSSL_VER sha256=$OPENSSL_SHA
cmake=$CMAKE_VER sha256=$CMAKE_SHA (CMAKE_USE_OPENSSL=ON)
llvm=$LLVM_VER sha256=$LLVM_SHA (clang + llvm-strip, BPF target)
strict_loader=$STRICT_LD
boundary=prefix only; not installed into sysroot3 until reviewed
EOF
    # CMake 帮助文档含空格文件名（如 "Visual Studio 12 2013.rst"），必须用 NUL 分隔，
    # 否则 xargs 会把一个文件名拆成多个参数，清单生成失败。
    (cd "$PREFIX" && find . -type f ! -name SHA256SUMS -print0 | LC_ALL=C sort -z \
        | xargs -0 sha256sum > SHA256SUMS)
    (cd "$PREFIX" && sha256sum -c SHA256SUMS >/dev/null) || die "prefix 清单校验失败"
    echo "D1_FORMAL_PASS"
}

preflight
case $STAGE in
    deps) stage_deps ;;
    cmake) stage_cmake ;;
    llvm) stage_llvm ;;
    verify) stage_verify ;;
    all) stage_deps; stage_cmake; stage_llvm; stage_verify ;;
esac

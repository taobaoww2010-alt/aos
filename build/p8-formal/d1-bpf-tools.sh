#!/bin/bash
# P8 D1 后续：从源码自编 libelf(elfutils) + libbpf + bpftool。
# 这是 systemd `bpf-framework` 的另一半依赖（clang 已由 d1-bootstrap.sh 产出）。
#
# 一手依据：Linux v6.18 tools/bpf/bpftool/Makefile 自动从 $(srctree)/tools/lib/bpf
# 构建 libbpf；libbpf 依赖 libelf + zlib；bpftool 还依赖 libcrypto(-lcrypto)。
# 全部链接参数绑定 pass3 loader，禁止用宿主预编译库。
#
# 阶段：libelf | bpftool | verify | all
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/../minimal-vm/common.sh"

LAB=${AOS_GLIBC_LAB:-/glibc-lab}
PREFIX=${AOS_D1_PREFIX:-$LAB/p8-formal/prefix}
WORK=${AOS_D1_WORK:-$LAB/work/p8-formal}
KERNEL_SRC=${AOS_KERNEL_SRC:-/home/ubuntu/kernel-build/src/linux-6.18.67}
DISTFILES=${AOS_DISTFILES:-$HOME/aos-bootstrap/live-bootstrap/distfiles}
JOBS=${JOBS:-3}

CC=${AOS_D1_CC:-x86_64-unknown-linux-gnu-gcc}
CXX=${AOS_D1_CXX:-x86_64-unknown-linux-gnu-g++}
STRICT_LD=$LAB/sysroot3/usr/lib/ld-linux-x86-64.so.2
STRICT_LDFLAGS="-Wl,--dynamic-linker,${STRICT_LD} -Wl,-rpath,${LAB}/sysroot3/usr/lib -Wl,-rpath,${LAB}/cross2/x86_64-unknown-linux-gnu/lib64"
export PATH="$PREFIX/bin:$LAB/cross2/bin:$LAB/tools3/usr/bin:$PATH"

ELFUTILS_VER=0.197
ELFUTILS_SHA=1fdf525f22dcf796d99a99ba3ea00a1f7b1ae5421bc62e8443a708920b99b904

say() { echo "=== $* ==="; }
ok() { echo "  ok    $*"; }

STAGE=${1:-all}
case $STAGE in libelf|bpftool|verify|all) ;; *) die "usage: $0 [libelf|bpftool|verify|all]" ;; esac

preflight() {
    say "前置：严格链工具、内核源码树与 pin"
    command -v "$CC" >/dev/null 2>&1 || die "缺严格链 C 编译器"
    [ -x "$STRICT_LD" ] || die "缺 pass3 loader"
    [ -f "$KERNEL_SRC/tools/bpf/bpftool/Makefile" ] || die "缺 bpftool 源码: $KERNEL_SRC"
    [ -f "$KERNEL_SRC/tools/lib/bpf/Makefile" ] || die "缺 libbpf 源码: $KERNEL_SRC"
    tarball=$DISTFILES/elfutils-$ELFUTILS_VER.tar.bz2
    [ -f "$tarball" ] || die "缺 elfutils 源码: $tarball"
    verify_sha256 "$ELFUTILS_SHA" "$tarball" || die "elfutils pin 不符"
    ok "elfutils $ELFUTILS_VER pin 一致"
    # libz / libcrypto 必须来自 D1 deps，不能用宿主件。
    for lib in libz.a libcrypto.a; do
        found=0
        for dir in "$PREFIX/lib" "$PREFIX/lib64"; do
            [ -f "$dir/$lib" ] && found=1
        done
        [ "$found" -eq 1 ] || die "缺严格链 $lib，先跑 d1-bootstrap.sh deps"
    done
    ok "严格链 libz/libcrypto 在位"
    CFLAGS_BASE="-O2 ${STRICT_LDFLAGS}"
}

stage_libelf() {
    say "1/3 elfutils $ELFUTILS_VER（libelf，zlib 支持，cross2 GCC 15.2）"
    if [ -f "$PREFIX/lib/libelf.a" ] || [ -f "$PREFIX/lib64/libelf.a" ]; then
        ok "已有 libelf.a，跳过"
        return 0
    fi
    [ ! -e "$WORK/elfutils-$ELFUTILS_VER" ] || rm -rf "$WORK/elfutils-$ELFUTILS_VER"
    tar -C "$WORK" -xf "$DISTFILES/elfutils-$ELFUTILS_VER.tar.bz2"
    cd "$WORK/elfutils-$ELFUTILS_VER"
    # flex/bison/m4 来自在链 /glibc-lab/tools3/usr/bin；不依赖宿主。
    CC="$CC" CXX="$CXX" \
    CFLAGS="$CFLAGS_BASE -I$PREFIX/include" \
    CXXFLAGS="$CFLAGS_BASE -I$PREFIX/include" \
    LDFLAGS="$STRICT_LDFLAGS -L$PREFIX/lib -L$PREFIX/lib64" \
        ./configure --prefix="$PREFIX" --disable-nls --with-zlib \
        > "$WORK/elfutils-configure.log" 2>&1 \
        || { tail -50 "$WORK/elfutils-configure.log"; die "elfutils configure 失败"; }
    make -j"$JOBS" > "$WORK/elfutils-make.log" 2>&1 \
        || { tail -60 "$WORK/elfutils-make.log"; die "elfutils 编译失败"; }
    make install > "$WORK/elfutils-install.log" 2>&1 \
        || { tail -40 "$WORK/elfutils-install.log"; die "elfutils 安装失败"; }
    found=0
    for dir in "$PREFIX/lib" "$PREFIX/lib64"; do
        [ -f "$dir/libelf.a" ] && found=1
    done
    [ "$found" -eq 1 ] || die "未产出 libelf.a"
    ok "libelf.a 已安装"
    echo "D1_LIBELF_OK"
}

stage_bpftool() {
    [ -x "$PREFIX/bin/clang" ] || die "缺严格链 clang，先跑 d1-bootstrap.sh llvm"
    say "2/3 libbpf + bpftool（内核树 tools/bpf/bpftool 自带 libbpf）"
    OUTPUT=$WORK/bpftool-output
    mkdir -p "$OUTPUT"
    # 内核 Makefile 用 EXTRA_CFLAGS/EXTRA_LDFLAGS 追加；单目录构建不需要完整内核配置。
    make -C "$KERNEL_SRC/tools/bpf/bpftool" \
        OUTPUT="$OUTPUT/" \
        CC="$CC" HOSTCC="$CC" \
        EXTRA_CFLAGS="$CFLAGS_BASE -I$PREFIX/include" \
        EXTRA_LDFLAGS="$STRICT_LDFLAGS -L$PREFIX/lib -L$PREFIX/lib64" \
        -j"$JOBS" > "$WORK/bpftool-make.log" 2>&1 \
        || { tail -80 "$WORK/bpftool-make.log"; die "bpftool 编译失败"; }
    [ -x "$OUTPUT/bpftool" ] || die "未产出 bpftool: $OUTPUT/bpftool"
    install -m 0755 "$OUTPUT/bpftool" "$PREFIX/bin/bpftool"
    # systemd 的 libbpf pkg-config 需要头文件；从 bpftool 构建的 libbpf 输出安装。
    if [ -d "$OUTPUT/libbpf/include/bpf" ]; then
        mkdir -p "$PREFIX/include"
        cp -R "$OUTPUT/libbpf/include/bpf" "$PREFIX/include/"
    else
        echo "WARN: bpftool 输出无 libbpf 头文件目录，libbpf dev 集成待补"
    fi
    ok "bpftool 已安装到 $PREFIX/bin/bpftool"
    echo "D1_BPFTOOL_OK"
}

stage_verify() {
    say "3/3 验收：bpftool 版本与 .comment 纯度"
    [ -x "$PREFIX/bin/bpftool" ] || die "缺 bpftool"
    comment=$(readelf -p .comment "$PREFIX/bin/bpftool" 2>/dev/null || true)
    case $comment in *15.2.0*) ;; *) die "bpftool 的 .comment 无 GCC 15.2.0" ;; esac
    case $comment in *11.4.0*) die "bpftool 被宿主 gcc 11.4.0 污染" ;; esac
    "$PREFIX/bin/bpftool" version
    "$PREFIX/bin/bpftool" btf --help >/dev/null 2>&1 || die "bpftool 无 btf 子命令"
    echo "D1_BPF_TOOLS_PASS"
}

preflight
case $STAGE in
    libelf) stage_libelf ;;
    bpftool) stage_bpftool ;;
    verify) stage_verify ;;
    all) stage_libelf; stage_bpftool; stage_verify ;;
esac

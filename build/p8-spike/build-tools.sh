#!/bin/bash
# spike-B (P8/D3, 3 天时间盒): 验证"严格链能否自编出最小 CPython + NASM + iasl"。
# 这是 D1(LLVM/elf2efi)/D2(systemd-boot)/D3(EDK2 BaseTools) 共享的 Python 链前置。
# 在 Linux 构建机执行；本机 macOS 无 cross2/sysroot3，不能运行（build/p8-spike/README.md）。
#
#                         ===== 一手查证的设计决策 =====
#
# 源码 pin（p8-s1-pin-sources-2026-12-17.md，均为官方一手值，构建机首次摄入再次
# verify_sha256；三件都是 upstream 来源，默认 distfiles 目录里不一定有，需预先放入
# 或用 AOS_DISTFILES 指向已下载目录，缺一即 die，绝不去网上"顺手"抓）：
#   Python-3.11.18.tar.xz      9120e0a653868f6e3698d36cdd99e5a58903ec9469e448f21d98f7b16d8fa290
#       URL https://www.python.org/ftp/python/3.11.18/Python-3.11.18.tar.xz
#   nasm-2.16.03.tar.xz        1412a1c760bbd05db026b6c0d1657affd6631cd0a63cddb6f73cc6d4aa616148
#       URL https://www.nasm.us/pub/nasm/releasebuilds/2.16.03/nasm-2.16.03.tar.xz
#   acpica-unix-20260930.tar.gz aa18901b92e30749be0edc3081c8d550c61fce4fa37546fc6a65d367a4ae71a5
#       URL https://github.com/open-acpica/acpica/releases/download/20260930/acpica-unix-20260930.tar.gz
#
# ---- 技术难点 1：CPython 交叉编译的"第一个 Python"从哪来？--------------------
# 一手证据（本地实抓 CPython 3.11.18 configure.ac + docs.python.org/3.11/using/configure.html）：
#   * configure.ac:168-170 交叉编译时若不给 --with-build-python 直接
#     AC_MSG_ERROR([Cross compiling requires --with-build-python]) —— 这是硬门槛，
#     不存在"无 build python 的 CPython 交叉编译"。
#   * configure.ac:158-165 build python 的 major.minor 必须 == $PACKAGE_VERSION(=3.11)；
#     它只被赋给 PYTHON_FOR_REGEN / PYTHON_FOR_FREEZE / PYTHON_FOR_BUILD。
#   * Makefile.pre.in:717,726,751 build python 实际只跑三件事：
#       platform(sysconfig.get_platform) / pybuilddir.txt(--generate-posix-vars) /
#       setup.py(build_ext 探测 sysroot3 里的头文件与库)。产物是"文本配置 + Makefile"。
#   * tarball 自带预生成的 Parser/parser.c 与 Python/clinic/*.c.h（已用 tar -tf 证实），
#     这两类 regen 标准 make 不跑（不在 build_all 依赖里）。但 Python/frozen_modules/
#     目录在 sdist 里**只有 README.txt、没有任何预生成 .h**（已用 tar -tf 证实）：
#     Makefile.pre.in:1082-1115 的冻结模块 .h 必须由 $(FREEZE_MODULE[ _BOOTSTRAP])
#     在构建期生成。交叉编译下 configure.ac:182-187 令
#       FREEZE_MODULE_BOOTSTRAP = $(PYTHON_FOR_FREEZE) Programs/_freeze_module.py
#       PYTHON_FOR_FREEZE = $with_build_python  (即 build python)
#     所以 build python 会把源码树自带的 Lib/*.py 编译成 marshal 字节码写入 frozen .h，
#     再由 cross2 gcc 编译进最终 ELF。这是 CPython 交叉编译**无法绕开**的一步。
#   * live-bootstrap 的 bootstrap 路径（fosslinux/live-bootstrap steps/python-3.11.1/pass1.sh）
#     依赖一个"更早 stage 编出的 python"跑 `python -B Tools/...` regen，且它是
#     --build=$TARGET --host=$TARGET 的同构构建。严格链(pass3 glibc + m4/bison/flex)
#     里没有任何更早的 python stage，故该 bootstrap 路径**不可复用**。
#
# 边界（spike 阶段，明确写死，不默默降级）：
#   (a) 宿主 python3.11 仅作 build-time 生成器（--with-build-python / PYTHON_FOR_FREEZE），
#       执行三类生成：platform / pybuilddir.txt（文本）、setup.py 探测、以及上面的
#       frozen .h（marshal 字节码）。冻结模块的**输入**全部是 pinned tarball 自带的
#       Lib/*.py，输出是 cross2 gcc 的编译输入；宿主 python 自身的解释器字节、
#       libpython、宿主 .pyc/stdlib 一律不出现在 $TOOLS3 或 sysroot3 的产物里。
#   (b) 最终 python3.11 ELF 本身由 cross2 gcc 从 C 源码编译、用 sysroot3 的 libc 链接，
#       安装到 $TOOLS3，经 pass3 loader 运行。所以交付物里没有一行宿主 CPU/ABI 的字节。
#   (c) 唯一经 build python 手写入产物的字节是 frozen 模块的 marshal code object——
#       这是 CPython 3.11 交叉编译的固有设计，live-bootstrap 同样靠"更早的 python"
#       生成它们。要消除这一条，唯一办法是让 build python 本身也是严格链产物：
#       先用本脚本造出 python3.11（A 阶段），再用它作 AOS_BUILD_PYTHON 重建一次（B 阶段）。
#       spike 时间盒内默认单阶段并如实标注残留；两阶段重建是明确的后续去重路径。
#   (d) fail-closed：宿主 build python 必须存在且 major.minor == 3.11，否则 die；
#       产物必须带 GCC 15.2.0 .comment（证明 ELF 是严格链编译器输出，不是宿主件）。
#   设 AOS_BUILD_PYTHON 指向严格链自己引导出的 python3.11 即可走 (c) 的 B 阶段。
#
# ---- 技术难点 2：iasl 的 parser -------------------------------
# 一手证据（ACPICA 20260930 generate/unix/Makefile.config + iasl/Makefile）：
#   YACC=bison / LEX=flex / MACROPROC=m4；主 ASL 解析器 aslcompilerparse.c 由
#   aslparser.y 经 m4 预处理 + bison 在构建期生成，lexer 由 flex 生成。tarball 只
#   随附 dtcompilerparser/dtparser/prparser 三个 .tab.c，不足以绕过 bison/flex。
#   本脚本强制把它们指向 $STRICT_WRAP（默认 $LAB/tools3/wrap）下已在链的 wrapper，
#   宿主 bison/flex/m4 一律不得参与；缺任一 wrapper 即 die。
#   $TOOLS3 是本次 spike 的安装根（可用 AOS_SPIKE_TOOLS3 指到新目录），避免覆盖
#   已在链的 m4/bison/flex 所在 tools3；wrapper 源文件目录用 AOS_STRICT_WRAP 指定。
#
# 用法（Linux 构建机）：
#   AOS_GLIBC_LAB=/glibc-lab AOS_DISTFILES=~/aos-bootstrap/live-bootstrap/distfiles \
#     ./build/p8-spike/build-tools.sh              # 全量构建
#   AOS_GLIBC_LAB=/glibc-lab ./build/p8-spike/build-tools.sh --smoke-only   # 只验已构建产物
# 可选：AOS_BUILD_PYTHON（默认 python3.11，须 3.11.x）、JOBS（默认 7）、
#   AOS_SPIKE_TOOLS3（新安装根，默认 $LAB/tools3）、AOS_STRICT_WRAP（在链
#   m4/bison/flex wrapper 目录，默认 $LAB/tools3/wrap）。
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
SCRIPT_PATH=$SCRIPT_DIR/$(basename "$0")
. "$SCRIPT_DIR/../minimal-vm/common.sh"

LAB=${AOS_GLIBC_LAB:-/glibc-lab}
SYSROOT3=$LAB/sysroot3
CROSS=$LAB/cross2/bin
DISTFILES=${AOS_DISTFILES:-$HOME/aos-bootstrap/live-bootstrap/distfiles}
WORK=$LAB/work/p8-spike-tools
# 安装根默认沿用 $LAB/tools3；若该目录已有在链产物，用 AOS_SPIKE_TOOLS3
# 指到新目录，同时用 AOS_STRICT_WRAP 保留 m4/bison/flex 的源 wrapper 目录。
TOOLS3=${AOS_SPIKE_TOOLS3:-$LAB/tools3}
STRICT_WRAP=${AOS_STRICT_WRAP:-$LAB/tools3/wrap}
JOBS=${JOBS:-7}
LOADER=$SYSROOT3/usr/lib/ld-linux-x86-64.so.2
BUILD_PYTHON=${AOS_BUILD_PYTHON:-python3.11}

CC=x86_64-unknown-linux-gnu-gcc
AR=x86_64-unknown-linux-gnu-ar
RANLIB=x86_64-unknown-linux-gnu-ranlib
# 与 build-m4-bison-flex.sh 一致：pass2 cross2 工具链 + sysroot3 头文件。
SYSFLAGS="--sysroot=$SYSROOT3 -I$SYSROOT3/usr/include"

say() { echo "=== $* ==="; }

SMOKE_ONLY=0
case ${1:-} in
    --smoke-only) SMOKE_ONLY=1 ;;
    '') ;;
    *) die "usage: $0 [--smoke-only]" ;;
esac

# ---- 严格链前置（fail-closed，缺一即停，不用宿主件替代）--------------------
[ -x "$LOADER" ] || die "pass3 loader missing: $LOADER (run build-glibc-pass3.sh first)"
for t in "$CC" "$AR" "$RANLIB"; do
    [ -x "$CROSS/$t" ] || die "cross2 tool missing: $CROSS/$t"
done
# iasl 复用已在链的 m4/bison/flex（build-m4-bison-flex.sh 的产物）。
for w in m4 bison flex; do
    [ -x "$STRICT_WRAP/$w" ] || die "strict-chain wrapper missing: $STRICT_WRAP/$w (run build-m4-bison-flex.sh first)"
done

# verify_strict_elf <bin> <label>: 证明 ELF 来自严格链 gcc 15.2.0，不是宿主件。
verify_strict_elf() {
    bin=$1
    label=$2
    [ -f "$bin" ] || die "$label artifact missing: $bin"
    readelf -p .comment "$bin" 2>/dev/null | grep -q '15.2.0' \
        || die "$label is not strict-chain output (no GCC 15.2.0 .comment): $bin"
}

# ---- --smoke-only：只检查已构建产物能跑、版本正确、且不是宿主件 -------------
if [ "$SMOKE_ONLY" -eq 1 ]; then
    say "smoke-only: verify already-built strict-chain tools"
    for w in python3 nasm iasl; do
        # python3/nasm/iasl 的 wrapper 是本脚本产出，装在 $TOOLS3/wrap；
        # $STRICT_WRAP 只提供构建期 m4/bison/flex，不混用。
        [ -x "$TOOLS3/wrap/$w" ] || die "smoke-only: missing wrapper $TOOLS3/wrap/$w"
    done
    pyver=$("$TOOLS3/wrap/python3" -V 2>&1) \
        || die "strict-chain python3 does not run under pass3 loader"
    echo "$pyver" | grep -q '^Python 3\.11\.' \
        || die "python3 is not 3.11.x: $pyver"
    nasmver=$("$TOOLS3/wrap/nasm" -v 2>&1) \
        || die "strict-chain nasm does not run under pass3 loader"
    echo "$nasmver" | grep -q 'NASM version 2\.16\.03' \
        || die "nasm is not the pinned 2.16.03: $nasmver"
    iaslver=$("$TOOLS3/wrap/iasl" -v 2>&1) \
        || die "strict-chain iasl does not run under pass3 loader"
    echo "$iaslver" | grep -qiE 'version[[:space:]]+20260930|20260930' \
        || die "iasl is not the pinned 20260930: $iaslver"
    verify_strict_elf "$TOOLS3/usr/bin/python3.11" python3
    verify_strict_elf "$TOOLS3/usr/bin/nasm" nasm
    verify_strict_elf "$TOOLS3/usr/bin/iasl" iasl
    printf 'python3: %s\nnasm:    %s\niasl:    %s\n' \
        "$(echo "$pyver" | head -1)" \
        "$(echo "$nasmver" | head -1)" \
        "$(echo "$iaslver" | grep -iE 'version' | head -1)"
    echo "SPIKE_B_SMOKE_OK"
    exit 0
fi

# ---- 全量构建前置 ----------------------------------------------------------
[ -d "$DISTFILES" ] || die "missing distfiles directory: $DISTFILES"
[ ! -e "$WORK" ] || die "refusing to reuse existing build dir $WORK (use --smoke-only)"
[ ! -e "$TOOLS3" ] || die "refusing to overwrite existing $TOOLS3"
# 宿主 build python：只作生成器，版本必须 3.11.x（configure.ac:158-165 硬校验）。
command -v "$BUILD_PYTHON" >/dev/null 2>&1 \
    || die "build-time python '$BUILD_PYTHON' not found (need a 3.11.x generator; set AOS_BUILD_PYTHON)"
bpy_mm=$("$BUILD_PYTHON" -c 'import sys; print("%d.%d" % sys.version_info[:2])') \
    || die "cannot run build-time python '$BUILD_PYTHON'"
[ "$bpy_mm" = "3.11" ] \
    || die "build-time python must be 3.11.x (got $bpy_mm): --with-build-python check would fail"
BUILD_PYTHON_ABS=$(command -v "$BUILD_PYTHON")

mkdir -p "$WORK/src" "$TOOLS3/usr/bin" "$TOOLS3/wrap"
export PATH=$CROSS:$PATH
export LC_ALL=C

# make_wrapper <name>: 用 pass3 loader 运行严格链产物（照抄 build-m4-bison-flex.sh）。
make_wrapper() {
    name=$1
    bin=$TOOLS3/usr/bin/$name
    extra=
    if [ "$name" = python3 ]; then
        # python 需 PYTHONHOME 才能找到 DESTDIR 安装的 stdlib；这仍是 loader+wrapper 模式，
        # 只是多一个环境变量，不改变"exec pass3 loader 运行严格链 ELF"的本质。
        extra="PYTHONHOME=$TOOLS3/usr; export PYTHONHOME"
    fi
    cat > "$TOOLS3/wrap/$name" <<EOF
#!/bin/sh
# Generated by build-tools.sh (spike-B): run the strict-chain $name under the
# pass3 loader instead of the host loader. $name lives in $TOOLS3/usr/bin.
$extra
exec $LOADER --library-path $SYSROOT3/usr/lib $bin "\$@"
EOF
    chmod 0755 "$TOOLS3/wrap/$name"
}

# ---- 校验三份 upstream tarball 并解包（fail-closed）------------------------
verify_sha256 9120e0a653868f6e3698d36cdd99e5a58903ec9469e448f21d98f7b16d8fa290 \
    "$DISTFILES/Python-3.11.18.tar.xz"
verify_sha256 1412a1c760bbd05db026b6c0d1657affd6631cd0a63cddb6f73cc6d4aa616148 \
    "$DISTFILES/nasm-2.16.03.tar.xz"
verify_sha256 aa18901b92e30749be0edc3081c8d550c61fce4fa37546fc6a65d367a4ae71a5 \
    "$DISTFILES/acpica-unix-20260930.tar.gz"
tar -C "$WORK/src" -xf "$DISTFILES/Python-3.11.18.tar.xz"
tar -C "$WORK/src" -xf "$DISTFILES/nasm-2.16.03.tar.xz"
tar -C "$WORK/src" -xf "$DISTFILES/acpica-unix-20260930.tar.gz"
for d in Python-3.11.18 nasm-2.16.03 acpica-unix-20260930; do
    [ -d "$WORK/src/$d" ] || die "unexpected tarball layout: $d"
done

# CPython 交叉编译必须在 config.site 回答 pty 探测（configure.ac:6196-6205 会 die）。
cat > "$WORK/config.site" <<EOF
ac_cv_file__dev_ptmx=no
ac_cv_file__dev_ptc=no
EOF

# ===========================================================================
# 1. CPython 3.11.18 —— in-tree 构建（避开 check-clean-src 对 VPATH 的洁净检查）
# ===========================================================================
say "CPython 3.11.18 (build python = $BUILD_PYTHON_ABS, build-time generator only)"
cd "$WORK/src/Python-3.11.18"
# PYTHONDONTWRITEBYTECODE: 宿主 build python 不得在源码树写出 .pyc。
# --enable-ipv6 必须显式给：configure 在 cross_compiling=yes 时无法运行
# getaddrinfo 探测 program，未显式指定 ipv6 开关就硬编码 ac_cv_buggy_getaddrinfo=yes
# 然后报错；选 enable 而不是 disable，避免为了过 configure 砍掉网络能力。
PYTHONDONTWRITEBYTECODE=1 PYTHONNOUSERSITE=1 \
CONFIG_SITE="$WORK/config.site" \
./configure \
    --build=i686-unknown-linux-musl \
    --host=x86_64-unknown-linux-gnu \
    --with-build-python="$BUILD_PYTHON_ABS" \
    --prefix=/usr \
    --with-ensurepip=no \
    --disable-test-modules \
    --enable-ipv6 \
    CC=$CC AR=$AR RANLIB=$RANLIB \
    CFLAGS="-O2 $SYSFLAGS" \
    CPPFLAGS="--sysroot=$SYSROOT3" \
    LDFLAGS="--sysroot=$SYSROOT3" \
    > "$WORK/python-configure.log" 2>&1 \
    || { tail -40 "$WORK/python-configure.log"; die "python configure failed"; }
# 默认 make：parser.c/clinic 用 tarball 自带的预生成文件；frozen 模块 .h 由
# PYTHON_FOR_FREEZE(=build python) 现场生成（sdist 未随附，无法绕开，详见头部注释）。
# build python 只处理 pinned 源码树自带的 Lib/*.py，宿主自身解释器字节不进产物。
PYTHONDONTWRITEBYTECODE=1 PYTHONNOUSERSITE=1 \
    make -j"$JOBS" > "$WORK/python-make.log" 2>&1 \
    || { tail -40 "$WORK/python-make.log"; die "python build failed"; }
make install DESTDIR="$TOOLS3" > "$WORK/python-install.log" 2>&1 \
    || { tail -40 "$WORK/python-install.log"; die "python install failed"; }
make_wrapper python3
[ -f "$TOOLS3/usr/bin/python3.11" ] || die "python install did not produce usr/bin/python3.11"
"$TOOLS3/wrap/python3" -V > "$WORK/python-version.txt" 2>&1 \
    || die "cross-built python3 does not run under the pass3 loader"
grep -q '^Python 3\.11\.' "$WORK/python-version.txt" \
    || die "built python is not 3.11.x: $(cat "$WORK/python-version.txt")"
verify_strict_elf "$TOOLS3/usr/bin/python3.11" python3
echo "PYTHON_OK: $(cat "$WORK/python-version.txt")"

# ===========================================================================
# 2. NASM 2.16.03 —— tarball 自带 configure，绕开 perl/autoconf
# ===========================================================================
say "NASM 2.16.03"
cd "$WORK"
mkdir -p nasm-build && cd nasm-build
"$WORK/src/nasm-2.16.03/configure" \
    --build=i686-unknown-linux-musl \
    --host=x86_64-unknown-linux-gnu \
    --prefix=/usr \
    CC=$CC AR=$AR RANLIB=$RANLIB \
    CFLAGS="-O2 $SYSFLAGS" \
    CPPFLAGS="--sysroot=$SYSROOT3" \
    LDFLAGS="--sysroot=$SYSROOT3" \
    > "$WORK/nasm-configure.log" 2>&1 \
    || { tail -40 "$WORK/nasm-configure.log"; die "nasm configure failed"; }
make -j"$JOBS" > "$WORK/nasm-make.log" 2>&1 \
    || { tail -40 "$WORK/nasm-make.log"; die "nasm build failed"; }
make install DESTDIR="$TOOLS3" > "$WORK/nasm-install.log" 2>&1 \
    || { tail -40 "$WORK/nasm-install.log"; die "nasm install failed"; }
make_wrapper nasm
"$TOOLS3/wrap/nasm" -v > "$WORK/nasm-version.txt" 2>&1 \
    || die "cross-built nasm does not run under the pass3 loader"
grep -q 'NASM version 2\.16\.03' "$WORK/nasm-version.txt" \
    || die "built nasm is not 2.16.03: $(cat "$WORK/nasm-version.txt")"
verify_strict_elf "$TOOLS3/usr/bin/nasm" nasm
echo "NASM_OK: $(head -1 "$WORK/nasm-version.txt")"

# ===========================================================================
# 3. iasl (ACPICA 20260930) —— parser 由在链的 m4/bison/flex 生成
# ===========================================================================
say "iasl / ACPICA 20260930 (m4+bison+flex from $STRICT_WRAP)"
# PATH 只放严格链 wrapper：宿主 bison/flex/m4 一律不得参与 parser 生成。
cd "$WORK/src/acpica-unix-20260930/generate/unix"
# CFLAGS 走环境变量（Makefile.config 用 `CFLAGS += ...`，命令行传会覆盖掉 ACPICA
# 必需的 -D_GNU_SOURCE/-I 等；环境变量则作为初值被追加，两者都保留）。
CFLAGS="$SYSFLAGS" LDFLAGS="--sysroot=$SYSROOT3" \
PATH="$STRICT_WRAP:$TOOLS3/wrap:$PATH" \
make -j"$JOBS" PROGS=iasl \
    CC=$CC AR=$AR RANLIB=$RANLIB \
    YACC="$STRICT_WRAP/bison" \
    LEX="$STRICT_WRAP/flex" \
    MACROPROC="$STRICT_WRAP/m4" \
    > "$WORK/iasl-make.log" 2>&1 \
    || { tail -50 "$WORK/iasl-make.log"; die "iasl build failed"; }
[ -f "$WORK/src/acpica-unix-20260930/generate/unix/bin/iasl" ] \
    || die "iasl build did not produce generate/unix/bin/iasl"
cp "$WORK/src/acpica-unix-20260930/generate/unix/bin/iasl" "$TOOLS3/usr/bin/iasl"
make_wrapper iasl
"$TOOLS3/wrap/iasl" -v > "$WORK/iasl-version.txt" 2>&1 \
    || die "cross-built iasl does not run under the pass3 loader"
grep -qiE 'version[[:space:]]+20260930|20260930' "$WORK/iasl-version.txt" \
    || die "built iasl is not 20260930: $(cat "$WORK/iasl-version.txt")"
verify_strict_elf "$TOOLS3/usr/bin/iasl" iasl
echo "IASL_OK: $(grep -iE 'version' "$WORK/iasl-version.txt" | head -1)"

# ===========================================================================
# 交付物溯源 + 复跑 --smoke-only 自检
# ===========================================================================
say "provenance + final smoke"
{
    echo "# spike-B tools built by the strict chain (cross2 gcc 15.2.0 -> sysroot3)"
    echo "# build-time python generator: $BUILD_PYTHON_ABS (3.11.x, generator only; not in artifacts)"
    # 各工具的版本开关不同：python3 用 -V，nasm/iasl 用 -v。明确指定，不依赖
    # "-V 恰好失败再 fallback"——那会在某工具 -V 意外成功时记错版本。
    printf 'python3: %s sha256=%s\n' \
        "$("$TOOLS3/wrap/python3" -V 2>&1 | head -1)" "$(sha256 "$TOOLS3/usr/bin/python3.11")"
    printf 'nasm:    %s sha256=%s\n' \
        "$("$TOOLS3/wrap/nasm" -v 2>&1 | head -1)" "$(sha256 "$TOOLS3/usr/bin/nasm")"
    printf 'iasl:    %s sha256=%s\n' \
        "$("$TOOLS3/wrap/iasl" -v 2>&1 | grep -iE 'version' | head -1)" "$(sha256 "$TOOLS3/usr/bin/iasl")"
    echo "# wrappers exec $LOADER --library-path $SYSROOT3/usr/lib"
    echo "# iasl parser generated by $STRICT_WRAP/{m4,bison,flex}; no host bison/flex/m4"
    echo "# host python is build-time generator ONLY; artifact ELFs are cross2 gcc 15.2.0 output"
    echo "# residual: frozen-module marshal .h generated by build python from pinned Lib/*.py (CPython cross-build inherent)"
} > "$TOOLS3/PROVENANCE.txt"
cat "$TOOLS3/PROVENANCE.txt"

"$SCRIPT_PATH" --smoke-only || die "final smoke-only self-check failed"

say "spike-B DONE: CPython 3.11.18 + NASM 2.16.03 + iasl 20260930 all from the strict chain"
echo "SPIKE_B_OK"

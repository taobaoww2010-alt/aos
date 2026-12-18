#!/bin/bash
# P8 D3 首件：EDK2 BaseTools（C 工具 + Python 包）严格链自编。
#
# 目标：在独立 prefix 产出可用的 EDK2 BaseTools（GenFv/GenFw/GenFfs/VfrCompile/...），
# 由 cross2 GCC 15.2 从 pinned edk2-stable202611 tarball 编出，不拼装宿主二进制。
# 本脚本不产出 OVMF.fd（那是 D3 第二阶段 ovmf 的事），也不写任何 P8 验收 PASS。
#
# 一手依据（edk2-stable202611 源码，SHA256 3c1eb08d...）：
#   - BaseTools/Source/C/GNUmakefile：LIBRARIES=Common，APPLICATIONS=VfrCompile/BrotliCompress/
#     EfiRom/GenCrc32/GenFfs/GenFv/GenFw/GenSec/LzmaCompress/TianoCompress/VolInfo/DevicePath
#   - BaseTools/Source/C/Makefiles/header.makefile：Linux 下若未设 PYTHON_COMMAND，
#     自动 `env python3` 探测（会命中宿主 python3）；可用环境变量 PYTHON_COMMAND 覆盖。
#   - VfrCompile 实际用【树内 Pccts antlr/dlg】（GNUmakefile L60-68）生成 VfrSyntax/VfrLexer，
#     不经宿主 bison/flex；树内 antlr/dlg 由 cross2 自编，.comment 为 15.2.0。
#     TOOL_INCLUDE 必须保留 `-I Pccts/h`，否则 pcctscfg.h/AToken.h 找不到。
#
# 依赖：GenFv/GenFw 等链接 -luuid 并 #include <uuid/uuid.h> —— sysroot3 里没有 libuuid，
# 本脚本先自编 libuuid（util-linux 2.38.1 源码，按上游 sha256sums 钉死）到 $PREFIX。
#
# 阶段：libuuid | basetools | verify | all
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/../minimal-vm/common.sh"

LAB=${AOS_GLIBC_LAB:-/glibc-lab}
PREFIX=${AOS_D3_PREFIX:-$LAB/p8-formal/prefix}
WORK=${AOS_D3_WORK:-$LAB/work/p8-formal}
DISTFILES=${AOS_DISTFILES:-$HOME/aos-bootstrap/live-bootstrap/distfiles}
JOBS=${JOBS:-3}

EDK2_TAG=edk2-stable202611
EDK2_SHA=3c1eb08dcd7e466cbd36776a40f588bcf9167ee99d77058a7125aebe03ed6d14
# edk2 tarball 不含 submodule 内容；BrotliCompress 依赖 .gitmodules 所述 google/brotli
# 子模块。取 edk2-stable202611 的 gitlink 提交 db24a98 的 tarball 并按 SHA256 钉死。
BROTLI_COMMIT=db24a98aed38a16de78cc05ca15cdd8dc2a0d92d
BROTLI_SHA=113b9685dfc14dd2f3360d077283266eec2fbdfb0fe3e5600f11be151da0d68e
# 构建期 Python 生成器（同 D1：p8 spike 在链自编 CPython 3.11.18，只用作构建期生成器）。
# 注意：不能用 tools3-spike-b 的 python3 —— 它缺 _posixsubprocess/_struct/_hashlib
# 等扩展，BaseTools 的 GnuMakeUtils.py `import subprocess` 直接失败。
BUILD_PY=${AOS_D3_PYTHON:-$LAB/tools3/build-python-3.11/bin/python3.11}
# header.makefile 用 `ifndef PYTHON_COMMAND` 探测；必须 export，确保子 make / 递归调用
# 也拿到严格链 build-python，不回落到 PATH 里缺 _posixsubprocess 的 spike-b python（调查员发现）
PYTHON_COMMAND=$BUILD_PY
export PYTHON_COMMAND BUILD_PY

CC=${AOS_D3_CC:-x86_64-unknown-linux-gnu-gcc}
STRICT_LD=$LAB/sysroot3/usr/lib/ld-linux-x86-64.so.2
STRICT_LDFLAGS="-Wl,--dynamic-linker,${STRICT_LD} -Wl,-rpath,${LAB}/sysroot3/usr/lib -Wl,-rpath,${LAB}/cross2/x86_64-unknown-linux-gnu/lib64"
# wrap 目录必须在前面：在链 python3/bison/flex 的 ELF 解释器写死宿主 loader
export PATH="$LAB/tools3-spike-b/wrap:$LAB/tools3/wrap:$LAB/cross2/bin:$PATH"

say() { echo "=== $* ==="; }
ok()  { echo "  ok    $*"; }

STAGE=${1:-all}
case $STAGE in libuuid|basetools|verify|all) ;; *) die "usage: $0 [libuuid|basetools|verify|all]" ;; esac

UL_VER=2.38.1
UL_SHA=60492a19b44e6cf9a3ddff68325b333b8b52b6c59ce3ebd6a0ecaa4c5117e84f

EDK2_DIR=$WORK/d3-edk2/edk2-$EDK2_TAG   # GitHub tag tarball 顶层目录带 edk2- 前缀
BT_OUT=$EDK2_DIR/BaseTools

preflight() {
    say "前置：严格链工具与 edk2 pin"
    command -v "$CC" >/dev/null 2>&1 || die "缺严格链 C 编译器"
    [ -x "$STRICT_LD" ] || die "缺 pass3 loader"
    tarball=$DISTFILES/$EDK2_TAG.tar.gz
    # common.sh 的 verify_sha256 依赖 `python3` 做 hashlib；此时 PATH 已把在链 python3
    # （缺 _hashlib，没有 sha256）放在最前，故这里改用 coreutils sha256sum 校验。
    [ -f "$tarball" ] || die "缺 edk2 源码包: $tarball"
    actual=$(sha256sum "$tarball" | awk '{print $1}')
    [ "$actual" = "$EDK2_SHA" ] || die "edk2 pin 不符: $actual"
    ok "edk2 $EDK2_TAG pin 一致"
    brotli=$DISTFILES/brotli-$BROTLI_COMMIT.tar.gz
    [ -f "$brotli" ] || die "缺 brotli 子模块源码包: $brotli"
    actual=$(sha256sum "$brotli" | awk '{print $1}')
    [ "$actual" = "$BROTLI_SHA" ] || die "brotli pin 不符: $actual"
    ok "brotli 子模块 $BROTLI_COMMIT pin 一致"
    [ -x "$BUILD_PY" ] || die "缺构建期 python3.11：$BUILD_PY"
    [ -x "$LAB/tools3-spike-b/wrap/nasm" ] || die "缺在链 nasm（tools3-spike-b）"
    ok "构建期 python3.11 与在链 nasm 可见"
    # 生成器落点 fail-closed（安全官 F2）：五件必须全部落在 $LAB，缺一即宿主洗白风险
    local gen gp
    for gen in bison flex m4 python3 nasm; do
        gp=$(command -v "$gen" 2>/dev/null || true)
        case "$gp" in "$LAB"/*) ;; *) die "生成器 $gen 未落在严格链（$gp），宿主混入风险" ;; esac
    done
    ok "生成器 bison/flex/m4/python3/nasm 均落在严格链"
}

stage_libuuid() {
    say "阶段 0/3 自编 libuuid（util-linux $UL_VER）"
    [ -f "$PREFIX/lib/libuuid.a" ] && [ -f "$PREFIX/include/uuid/uuid.h" ] && { ok "libuuid 已在 $PREFIX"; return 0; }
    local src=$DISTFILES/util-linux-$UL_VER.tar.xz
    [ -f "$src" ] || die "缺 util-linux 源码: $src"
    local actual; actual=$(sha256sum "$src" | awk '{print $1}')
    [ "$actual" = "$UL_SHA" ] || die "util-linux pin 不符: $actual"
    local d=$WORK/d3-libuuid
    rm -rf "$d"; mkdir -p "$d"
    tar xJf "$src" -C "$d"
    local b=$d/util-linux-$UL_VER
    # 宏取自 util-linux 2.38.1 的 autoconf 探测结果（glibc 2.40/linux 6.18 上全为已定义）
    local ops="-O2 -fPIC -DHAVE_UNISTD_H -DHAVE_STDLIB_H -DHAVE_SYS_TIME_H -DHAVE_SYS_FILE_H -DHAVE_SYS_IOCTL_H -DHAVE_SYS_SOCKET_H -DHAVE_SYS_UN_H -DHAVE_USLEEP -DHAVE_GETRANDOM -DHAVE_SYS_SYSCALL_H -DHAVE_TLS"
    local srcs="libuuid/src/clear.c libuuid/src/compare.c libuuid/src/copy.c libuuid/src/gen_uuid.c libuuid/src/isnull.c libuuid/src/pack.c libuuid/src/parse.c libuuid/src/unpack.c libuuid/src/unparse.c libuuid/src/uuid_time.c libuuid/src/predefined.c lib/randutils.c lib/md5.c lib/sha1.c"
    local objs=""
    for f in $srcs; do
        local o=$b/$(basename "$f" .c).o
        $CC $ops -I "$b/include" -I "$b/libuuid/src" -c "$b/$f" -o "$o" || die "libuuid 编译失败: $f"
        objs="$objs $o"
    done
    x86_64-unknown-linux-gnu-ar crs "$b/libuuid.a" $objs
    cat > "$b/libuuid.map" <<MAP
UUID_1.0 {
 global:
  uuid_clear; uuid_compare; uuid_copy; uuid_generate; uuid_generate_random;
  uuid_generate_time; uuid_is_null; uuid_parse; uuid_unparse; uuid_unparse_lower;
  uuid_unparse_upper; uuid_time; uuid_type; uuid_variant; uuid_generate_time_safe;
  uuid_generate_sha1; uuid_parse_range;
 local: *;
};
MAP
    # sysroot3 libc.so 是含绝对 `=/usr/lib` 的 ld script，链接共享库时直接给 libc.so.6
    $CC -shared -Wl,-soname,libuuid.so.1 -Wl,--version-script,"$b/libuuid.map" \
        -Wl,--dynamic-linker,"$STRICT_LD" -o "$b/libuuid.so.1.3.0" $objs \
        -nostdlib "$LAB/sysroot3/usr/lib/libc.so.6" "$LAB/sysroot3/usr/lib/libc_nonshared.a"
    mkdir -p "$PREFIX/lib" "$PREFIX/include/uuid"
    cp "$b/libuuid.a" "$b/libuuid.so.1.3.0" "$PREFIX/lib/"
    ln -sf libuuid.so.1.3.0 "$PREFIX/lib/libuuid.so.1"
    ln -sf libuuid.so.1 "$PREFIX/lib/libuuid.so"
    cp "$b/libuuid/src/uuid.h" "$PREFIX/include/uuid/uuid.h"
    [ -f "$PREFIX/lib/libuuid.a" ] || die "libuuid 安装失败"
    echo "D3_LIBUUID_OK"
}

stage_basetools() {
    say "阶段 1/3 BaseTools C 工具（$CC）"
    mkdir -p "$WORK/d3-edk2"
    if [ ! -f "$EDK2_DIR/BaseTools/Source/C/GNUmakefile" ]; then
        tar xzf "$DISTFILES/$EDK2_TAG.tar.gz" -C "$WORK/d3-edk2"
    fi
    # 子模块内容只在源码树缺失时解入，不覆盖已有
    local bdir=$BT_OUT/Source/C/BrotliCompress/brotli
    if [ ! -f "$bdir/c/common/constants.h" ]; then
        rm -rf "$bdir" "$WORK/d3-edk2/brotli-x"
        tar xzf "$DISTFILES/brotli-$BROTLI_COMMIT.tar.gz" -C "$WORK/d3-edk2"
        mv "$WORK/d3-edk2/brotli-$BROTLI_COMMIT" "$bdir"
        ok "brotli 子模块已解入 BaseTools/Source/C/BrotliCompress/brotli"
    fi
    ok "源码树 $BT_OUT"
    local log=$WORK/d3-basetools-make.log
    # PYTHON_COMMAND：构建期 python3.11；环境变量覆盖 header.makefile 的自动探测。
    # 注意：不得在 make 命令行传 CFLAGS —— VfrCompile/Pccts 子 make 继承后会把 antlr 自身的
    # `CFLAGS = -I. -I$(SET) -I$(PCCTS_H)` 覆盖掉，antlr.c 找不到 pcctscfg.h。
    # 严格链旗标只走 EXTRA_LDFLAGS（header 追加到 LDFLAGS）。
    # 同样不得在命令行传 LDFLAGS 覆盖 header 的 LDFLAGS = （空）？LDFLAGS 走 make 命令行会被子 make
    # 继承并覆盖各子目录 GNUmakefile 的 `LIBS +=`，故 -L 通过 LIBS 命令前缀给（GenF*/VfrCompile 的
    # LIBS 是 `=` 会覆盖命令行但不覆盖环境？—— make 命令行变量优先级最高，直接前置到 LIBS）。
    # GenFv/GenFw 的 CROSS_LIB_UUID/CROSS_LIB_UUID_INC 是其 GNUmakefile 自带的交叉编译钩子。
    ( cd "$BT_OUT/Source/C" && make -j"$JOBS" \
        HOST_ARCH=X64 \
        PYTHON_COMMAND="$BUILD_PY" \
        CC="$CC" \
        CXX="${AOS_D3_CXX:-x86_64-unknown-linux-gnu-g++}" \
        BUILD_CC="$CC" \
        BUILD_CXX="${AOS_D3_CXX:-x86_64-unknown-linux-gnu-g++}" \
        EXTRA_OPTFLAGS="-I $PREFIX/include" \
        CROSS_LIB_UUID="$PREFIX/lib" \
        EXTRA_LDFLAGS="${STRICT_LDFLAGS} -L$PREFIX/lib -Wl,-rpath-link,$LAB/sysroot3/usr/lib" \
        CROSS_LIB_UUID_INC="$PREFIX/include" \
        ) >"$log" 2>&1 || { tail -30 "$log" >&2; die "BaseTools 构建失败，日志: $log"; }
    ok "make 完成，日志: $log"
    ls -l "$BT_OUT/Source/C/bin" | head -40
    # 交付根固定在 $PREFIX/bin：被验物 == 交付物（QA v2 判据 8）。
    local need="GenFv GenFw GenFfs GenCrc32 GenSec VolInfo TianoCompress BrotliCompress LzmaCompress EfiRom VfrCompile DevicePath"
    mkdir -p "$PREFIX/bin"
    for t in $need; do
        [ -x "$BT_OUT/Source/C/bin/$t" ] || die "BaseTools 未产出 $t"
        cp -f "$BT_OUT/Source/C/bin/$t" "$PREFIX/bin/$t"
    done
    ok "12 工具已交付到 $PREFIX/bin"
    echo "D3_BASETOOLS_OK"
}

strict_run() {  # 用 pass3 loader 运行在链 ELF（解释器可能写死宿主 loader）
    local bin=$1; shift
    "$STRICT_LD" --library-path "$LAB/sysroot3/usr/lib:$LAB/cross2/x86_64-unknown-linux-gnu/lib64:$PREFIX/lib" "$bin" "$@"
}

stage_verify() {
    say "阶段 2/3 校验：交付目录/可执行性/.comment/解释器/ldd/生成器/清单"
    # 被验物 == 交付物：只验 $PREFIX/bin，不验源码树里的临时产物（QA v2 判据 8）
    local bin=$PREFIX/bin
    [ -d "$bin" ] || die "缺交付 bin 目录: $bin"
    local need="GenFv GenFw GenFfs GenCrc32 GenSec VolInfo TianoCompress BrotliCompress LzmaCompress EfiRom VfrCompile DevicePath"
    for t in $need; do
        [ -x "$bin/$t" ] || die "缺工具 $t"
    done
    ok "12 个 C 工具齐全（交付根 $bin）"

    # 1) 可执行性：退出码受控 + 输出含工具特征；严禁 || true + 非空判断——
    #    loader 的 "error while loading shared libraries" 也是非空文本，会假绿（QA v2 判据 2）
    local t out rc okrun
    for t in $need; do
        okrun=0
        for arg in "--version" "-h" ""; do
            rc=0
            out=$(strict_run "$bin/$t" $arg 2>&1) || rc=$?
            [ "$rc" -lt 128 ] || die "$t 异常终止（rc=$rc，信号/崩溃）"
            case "$out" in
                *"error while loading"*|*"not found"*|*"cannot open shared"*) continue ;;
            esac
            case "$out" in
                *"$t"*|*Usage*|*usage*|*version*|*Version*|*Copyright*) okrun=1; break ;;
            esac
            [ "$rc" -eq 0 ] && [ -n "$out" ] && { okrun=1; break; }
        done
        [ "$okrun" -eq 1 ] || die "$t 在 pass3 loader 下无可信输出（疑似 loader 报错或空输出）"
        ok "$t 可运行: ${out:0:60}"
    done

    # 2) .comment 双向断言：含 15.2.0 且不含 11.4.0/Ubuntu/clang（QA v2 判据 3）
    #    原脚本只挡 "GCC: (Ubuntu"，裸 11.4.0 会漏——D1 就是被这个坑过。
    for t in $need; do
        readelf -p .comment "$bin/$t" >/tmp/d3-comment.txt 2>&1 || die "$t 读 .comment 失败"
        grep -q "15.2.0" /tmp/d3-comment.txt || die "$t .comment 不含 cross2 GCC 15.2.0"
        if grep -q "11\.4\.0\|clang version\|GCC: (Ubuntu\|GCC: (GNU) 11" /tmp/d3-comment.txt; then
            die "$t .comment 混入宿主编译器: $(grep -oE '11\.4\.0|clang version[^]]*|Ubuntu' /tmp/d3-comment.txt | head -1)"
        fi
    done
    ok "12 个工具 .comment 双向断言通过（15.2.0 且无宿主污染）"

    # 3) 解释器硬断言：必须 == pass3 loader，不放行宿主 /lib64（QA v2 判据 4）
    #    D1 首轮 PASS 作废正因宿主库混装；这里必须逼构建侧把 --dynamic-linker 落地。
    local interp rp so
    for t in $need; do
        interp=$(readelf -lW "$bin/$t" | grep -o "interpreter: [^]]*" | head -1)
        case "$interp" in
            *"$STRICT_LD"*) ;;
            *) die "$t 解释器异常（须为 pass3 loader $STRICT_LD）: $interp" ;;
        esac
        if readelf -dW "$bin/$t" | grep "NEEDED" | grep -q "libuuid"; then die "$t 动态依赖 libuuid"; fi
        rp=$( { readelf -dW "$bin/$t" | grep -E "RPATH|RUNPATH" || true; } | sed 's/.*Library r\(un\)\?path: \[//; s/\].*//' | tr ':' ' ')
        for d in $rp; do
            case "$d" in "$LAB"/*) ;; *) die "$t rpath 含非 lab 路径: $d" ;; esac
        done
        # 依赖解析主判据：用 pass3 loader --list 看真实解析（宿主 ldd 视角对自定义 INTERP 不准）。
        # 任何宿主库路径或 not found 即 fail-closed（D1 bpftool 的核心教训）。
        while read -r so; do
            # 取 "=>" 右侧的解析绝对路径判断（左侧是 soname）。
            # 严格链 sysroot3/usr/lib 路径含 "/usr/lib/" 子串，必须先按 $LAB 前缀放行，
            # 再判宿主绝对路径；否则会把严格链 libc 误判为宿主库（假红）。
            resolved=${so##*=> }
            case "$resolved" in
                "$LAB"/*|"$PREFIX"/*) continue ;;
            esac
            case "$so" in
                *"not a dynamic"*|*"statically linked"*) continue ;;
            esac
            case "$so" in
                *"/lib/x86_64-linux-gnu/"*|*"/usr/lib/"*|*"/lib64/"*|*"not found"*) die "$t 依赖解析命中宿主库或缺失: $so" ;;
            esac
        done < <("$STRICT_LD" --library-path "$LAB/sysroot3/usr/lib:$LAB/cross2/x86_64-unknown-linux-gnu/lib64:$PREFIX/lib" --list "$bin/$t" 2>&1)
    done
    ok "12 个工具解释器==pass3 loader / rpath 合规 / ldd 无宿主库 / 无动态 libuuid"

    # 4) 生成器溯源（🔴 防洗白）：command -v 必须落在 $LAB，宿主 bison/flex/m4 会生成
    #    .c 再由严格 GCC 编译，.comment 仍是 15.2.0——只靠编译器检查会漏（安全官 F2）
    local gen
    for gen in bison flex m4 python3 nasm; do
        local gp; gp=$(command -v "$gen" 2>/dev/null || true)
        case "$gp" in
            "$LAB"/*) ;;
            *) die "生成器 $gen 落在宿主或非严格链路径（$gp）——会洗白污染" ;;
        esac
        local gv; gv=$("$gen" --version 2>&1 | head -1) || die "生成器 $gen 无法运行"
        ok "生成器 $gen => $gp [$gv]"
    done
    # 解包树不得出现写死的宿主工具绝对路径
    if grep -rIl --include='*.makefile' --include='GNUmakefile' --include='*.mk' \
        -E '/usr/bin/(bison|flex|m4|python3)' "$BT_OUT/Source/C" >/tmp/d3-gen-hits.txt 2>&1; then
        die "解包树含宿主工具绝对路径: $(head -3 /tmp/d3-gen-hits.txt)"
    fi

    # 5) 交付目录自洽：$PREFIX/bin 是与 D1 共享的 prefix，不要求"恰好 12 个文件"；
    #    改为断言 12 个目标工具都是 ELF 且无 python/脚本混入、无 build-python 残留。
    for t in $need; do
        [ -f "$bin/$t" ] || die "缺交付工具 $t"
        file "$bin/$t" 2>/dev/null | grep -q "ELF" || die "$t 非 ELF"
        local r; r=$( { readelf -dW "$bin/$t"; readelf -lW "$bin/$t"; } 2>&1 )
        case "$r" in *build-python*|*tools3*) die "$t 的 NEEDED/RPATH 引用构建期 python" ;; esac
    done
    if find "$bin" -maxdepth 1 -type f \( -name 'python*' -o -name '*.py' -o -name '*.pyc' \) | grep -q .; then
        die "交付 bin 混入 python/脚本文件（build-python 不得进交付物）"
    fi
    ok "交付目录自洽：12 个目标工具均为 ELF，无 python/脚本，无 build-python 残留"

    # 6) libuuid.a 纯度（🟠 防静态宿主件）：.comment 含 15.2.0 且无宿主编译器
    local lu="$PREFIX/lib/libuuid.a"
    [ -f "$lu" ] || die "缺交付 libuuid.a"
    local luc; luc=$(readelf -p .comment "$lu" 2>/dev/null || true)
    case "$luc" in *15.2.0*) ;; *) die "libuuid.a .comment 不含 15.2.0" ;; esac
    case "$luc" in *11.4.0*|*Ubuntu*|*clang*) die "libuuid.a 混入宿主编译器" ;; esac
    # 6b) libuuid 正控：pinned BaseTools 全树无 uuid_*() 调用，"NEEDED 无 libuuid"是平凡通过。
    #     这里严格链编译一个 uuid_generate/unparse 探针、静态链 libuuid.a、pass3 loader 实跑，
    #     验证输出是合法 UUID——这才是 libuuid.a 真的可用的证据（v8 门 12/14 证据诚实性要求）。
    local probe_c=$WORK/d3-libuuid-probe.c probe=$WORK/d3-libuuid-probe
    cat > "$probe_c" <<'PROBE'
#include <stdio.h>
#include <uuid/uuid.h>
int main(void){uuid_t u; char s[37]; uuid_generate(u); uuid_unparse(u,s); printf("%s\n",s); return 0;}
PROBE
    ( export PATH="$LAB/cross2/bin:$PATH"; \
      $CC -I"$PREFIX/include" -c "$probe_c" -o "$probe_c.o" && \
      $CC -o "$probe" "$probe_c.o" "$lu" \
          -Wl,--dynamic-linker,"$STRICT_LD" -Wl,-rpath,"$LAB/sysroot3/usr/lib" ) \
        || die "libuuid 正控探针编译/链接失败"
    local pcomment; pcomment=$(readelf -p .comment "$probe" 2>/dev/null || true)
    case "$pcomment" in *15.2.0*) ;; *) die "libuuid 探针 .comment 无 15.2.0" ;; esac
    case "$pcomment" in *11.4.0*|*Ubuntu*|*clang*) die "libuuid 探针混入宿主编译器" ;; esac
    local uuid_out; uuid_out=$("$STRICT_LD" --library-path "$LAB/sysroot3/usr/lib" "$probe" 2>&1) || die "libuuid 探针 pass3 运行失败: $uuid_out"
    [[ "$uuid_out" =~ ^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$ ]] \
        || die "libuuid 探针输出非合法 UUID: $uuid_out"
    ok "libuuid 正控通过：严格链静态链接 + pass3 实跑产出合法 UUID $uuid_out"

    # 7) 交付物 SHA256SUMS：走 coreutils sha256sum（common.sh 的 verify_manifest 用缺 _hashlib 的 python3，会假失败）
    # 只对 12 个目标工具生成清单（$PREFIX/bin 与 D1 共享，不能纳入全部文件）
    ( cd "$bin" && printf '%s\n' $need | LC_ALL=C sort | xargs sha256sum > basetools.SHA256SUMS )
    ( cd "$bin" && sha256sum -c basetools.SHA256SUMS >/dev/null ) || die "交付物清单校验失败"
    cp "$bin/basetools.SHA256SUMS" "$WORK/d3-basetools.SHA256SUMS"
    ok "交付物 SHA256SUMS 生成并校验全绿（coreutils）"

    # 8) 实际功能冒烟：GenFv/GenFw 空跑打印用法；VfrCompile --version 有固定 banner
    strict_run "$bin/GenFv" >/tmp/d3-genfv.txt 2>&1 || true
    grep -qi "GenFv\|Usage" /tmp/d3-genfv.txt || die "GenFv 冒烟无用法输出"
    out=$( { strict_run "$bin/VfrCompile" --version 2>&1 || true; } | head -1 )
    case "$out" in "VfrCompile version"*) ;; *) die "VfrCompile --version 失败: $out" ;; esac
    ok "GenFv/VfrCompile 冒烟通过"

    # 9) provenance 无条件落盘（去掉可静默跳过的开关与 eu-readelf 依赖）
    {
        echo "# D3 BaseTools C tools built by strict chain (cross2 gcc 15.2.0 -> sysroot3)"
        echo "# edk2 $EDK2_TAG sha256=$EDK2_SHA  brotli $BROTLI_COMMIT sha256=$BROTLI_SHA"
        echo "# util-linux $UL_VER libuuid sha256=$UL_SHA"
        echo "# libuuid.a sha256=$(sha256sum "$lu" | awk '{print $1}')"
        echo "# libuuid 进入交付 ELF: 否（pinned BaseTools 全树无 uuid_* 调用；libuuid.a 仅由正控探针验证可用）"
        echo "# libuuid 正控探针 UUID: $uuid_out（cross2 静态链 libuuid.a + pass3 loader 实跑）"
        echo "# generator-paths: $(for gen in bison flex m4 python3 nasm; do command -v $gen; done | tr '\n' ' ')"
        for t in $need; do
            echo "$t: $(strict_run "$bin/$t" --version 2>&1 | head -1 | cut -c1-80) sha256=$(sha256sum "$bin/$t" | awk "{print \$1}")"
        done
    } > "$WORK/d3-basetools-PROVENANCE.txt"
    ok "PROVENANCE 已无条件落盘 $WORK/d3-basetools-PROVENANCE.txt"
    echo "D3_BASETOOLS_VERIFY_OK"
}

preflight
case $STAGE in
    libuuid)   stage_libuuid ;;
    basetools) stage_basetools ;;
    verify)    stage_verify ;;
    all)       stage_libuuid; stage_basetools; stage_verify ;;
esac

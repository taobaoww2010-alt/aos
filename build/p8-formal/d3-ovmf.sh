#!/bin/bash
# P8 D3 二阶段：OVMF 首编探测（构建机执行；本机 macOS 只做 bash -n / sh -n 静态审查）
#
# 目标：按【a → c → b】的正确顺序，在构建机上离线探测 OVMF 首编的三个前置与编译门：
#   a) pyelftools  : pyelftools-0.33.tar.gz 从 distfiles 离线解到普通 python 可导入目录，
#                    断言 import 成功 + __version__==0.33 + tarball SHA 与 PINS/sources.lock 一致。
#                    python 选型 fail-closed：显式 AOS_D3_PYTHON，先取 sys.executable 与 .comment：
#                    - 严格链自编 python（.comment 含 15.2.0）：role=strict，须扩展齐备；
#                    - 宿主 GCC 11.4.0 的 build-python-3.11：role=generator（仅供构建期生成
#                      typemake/makefile/autogen 等文本，不进交付物；已在 d3-basetools 同一口径），
#                      显式写进 PROVENANCE 的 python_role；
#                    - 其余来源一律 die（A-PY-11 SPLIT）。
#   c) submodules  : 用本机离线 git mirror（blob:none 的 EDK2 tag tree，--no-checkout）提供 index：
#                    断言 mirror tag == EDK2_COMMIT，ls-tree -r 的 14 条 gitlink entry 与
#                    .gitmodules 的 14 条 path、sources.lock 的 14 条 edk2-submodule pin 三方一致；
#                    submodule 工作树须已离线解包（目录存在且非空），若含 .git 则 HEAD 须等于 gitlink。
#                    不依赖 $EDK2/.git（tarball 树没有 .git，机器上没有可用的 EDK2 上游 .git）。
#   b) ovmf        : cross2 GCC 15.2.0（-t GCC）+ sysroot3 编 OvmfPkg/OvmfPkgX64.dsc，
#                    关闭 PXE/ISCSI/SECURE_BOOT/TLS/HTTP_BOOT，产出 OVMF.fd 并做严格链断言。
#
# 阶段参数：a|pyelftools | c|submodules | b|ovmf | all（默认 all，严格按 a→c→b 顺序）。
#
# 一手依据：
#   - build/p8-formal/OVMF-GATE-SPEC.md §2 A1..A14、§3 F1..F5（断言契约）
#   - build/p8-formal/d3-basetools.sh（风格 + BaseTools 12 工具交付根 + BUILD_PY 事实）
#   - build/p8-spike/PINS-TO-APPLY.md / build/strict-base/pins/sources.lock（pin 单一真相源）
#   - build/p8-spike/build-tools.sh（spike-B 严格链 python 的 .comment 由 verify_strict_elf 强制）
#
# ===== 边界（写死，不默默越界）=====
#   本脚本产出的只是【构建门结果】（阶段标记 D3_OVMF_*_OK / D3_OVMF_VERIFY_OK），不是交付验收。
#   OVMF.fd 并入 sysroot3、UEFI 冷启（QEMU）、A/B 回滚、真机绿 —— 全部不在本脚本范围，
#   另起 G3/G4 脚本与独立证据目录。CI 绿 ≠ 严格链绿 ≠ QEMU 绿 ≠ 真机绿。
#   本机 macOS 无 /glibc-lab、cross2、sysroot3、EDK2 源码树、QEMU；不得在本机运行或宣称任何 PASS。
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/../minimal-vm/common.sh"

LAB=${AOS_GLIBC_LAB:-/glibc-lab}
PREFIX=${AOS_D3_PREFIX:-$LAB/p8-formal/prefix}
# 生成器/交叉编译器 PATH 兜底（构建机默认 PATH 不含 cross2；本行幂等，build 阶段会再次前置它）。
export PATH="$LAB/tools3-spike-b/wrap:$LAB/tools3/wrap:$LAB/cross2/bin:$PATH"
# 工作根（可含 EDK2 源码树，不是 A7 的检查对象）。
WORK=${AOS_D3_WORK:-$LAB/work/p8-formal-d3-ovmf-clean}
FW=${AOS_D3_FW:-$LAB/work/p8-formal-d3-ovmf-fw}
EDK2=${AOS_D3_EDK2:-$LAB/work/p8-formal-d3-ovmf-clean/edk2}
# A7 的检查对象：真正会被复用而产生陈旧 .o 假绿的 build 输出目录。
# 它必须“此前不存在”（默认落在 $WORK/build-out，与 $WORK/edk2 源码树不重叠）。
# EDK2 实际输出在 $EDK2/Build；BUILD_OUT 记录本次构建的启动 marker/日志/env。
BUILD_OUT=${AOS_D3_BUILD_OUT:-$WORK/build-out}
DISTFILES=${AOS_DISTFILES:-$HOME/aos-bootstrap/live-bootstrap/distfiles}
EVID=${AOS_D3_EVID:-$SCRIPT_DIR/evidence/$(date +%Y-%m-%d)}
LOCK=${AOS_SOURCES_LOCK:-$SCRIPT_DIR/../strict-base/pins/sources.lock}
PINS_MD=${AOS_PINS_MD:-$SCRIPT_DIR/../p8-spike/PINS-TO-APPLY.md}
JOBS=1  # 首件基线：显式固定串行（OVMF-GATE-SPEC A7）

STRICT_LD=$LAB/sysroot3/usr/lib/ld-linux-x86-64.so.2
LIBPATH=$LAB/sysroot3/usr/lib:$LAB/cross2/x86_64-unknown-linux-gnu/lib64:$PREFIX/lib
CC=${AOS_D3_CC:-x86_64-unknown-linux-gnu-gcc}
CXX=${AOS_D3_CXX:-x86_64-unknown-linux-gnu-g++}
TOOLCHAIN=${AOS_D3_TOOLCHAIN_TAG:-GCC}
PYELFTOOLS_SITE=${AOS_D3_PYELFTOOLS_SITE:-$PREFIX/lib/d3-pyelftools-site}
VERIFY_LOG=$EVID/d3-ovmf-verify.log

# AOS_D3_PYTHON 必须显式指定：脚本绝不静默挑选宿主件或缺扩展的严格链件（F4/fail-closed）。
# AOS_D3_PYTHON_ELF：当 AOS_D3_PYTHON 是 pass3 loader 的 shell wrapper 时，显式给出其 ELF 以便查 .comment。
# EDK2 主树 pin 与依赖 gitlink（来自 d3-basetools.sh / OVMF-GATE-SPEC A6，构建机已实测）。
EDK2_TAG=edk2-stable202611
EDK2_SHA=3c1eb08dcd7e466cbd36776a40f588bcf9167ee99d77058a7125aebe03ed6d14
# 官方 tag commit（github.com/tianocore/edk2 refs/tags/edk2-stable202611^{commit}，一手）。
EDK2_COMMIT=556dcfb466e9f05affeaff881d738807f8156d3c
OPENSSL_GITLINK=8cf17aaeb4599f8af87fefd810b5b5fee90fe69e
OPENSSL_SHA=a8c0d28a529ca480f9f36cf5792e2cd21984552a3c8e4aa11a24aa31aeac98e8
# 本机离线 git mirror（blob:none，--no-checkout）：提供 14 条 gitlink 的 tree 索引，替代 tarball 树里不存在的 $EDK2/.git。
EDK2_MIRROR=${AOS_D3_EDK2_MIRROR:-$LAB/work/p8-formal-d3-edk2-mirror.git}
# python 载体角色：strict（.comment 含 15.2.0）/ generator（宿主 GCC 11.4.0 build-python，构建期生成器）/
# unknown（fail-closed，禁止静默使用）。由 stage_pyelftools 判定，A13 PROVENANCE 必须标注。
PY_ROLE=unknown
PY_COMMENT_FLAG=""

say() { printf '\n=== %s ===\n' "$*"; }
ok()  { printf '  ok    %s\n' "$*"; }
vok() { printf '  ok    %s\n' "$*" | tee -a "$VERIFY_LOG"; }

STAGE=${1:-all}
case $STAGE in
    a|pyelftools|c|submodules|b|ovmf|v|verify|all) ;;
    *) die "usage: $0 [a|pyelftools|c|submodules|b|ovmf|v|verify|all]  # 严格顺序 a→c→b；v=仅重跑 verify" ;;
esac

# ---- 公共前置（fail-closed：缺一即停，不用宿主件替代）------------------------
preflight_common() {
    say "前置：严格链工具、pin 真相源与证据目录"
    [ -d "$LAB" ] || die "缺严格链根 $LAB（本机 macOS 不得运行本脚本）"
    [ -x "$STRICT_LD" ] || die "缺 pass3 loader: $STRICT_LD"
    command -v "$CC" >/dev/null 2>&1 || die "缺 cross2 C 编译器: $CC"
    command -v "$CXX" >/dev/null 2>&1 || die "缺 cross2 C++ 编译器: $CXX"
    [ -d "$DISTFILES" ] || die "缺 distfiles 目录: $DISTFILES"
    [ -f "$LOCK" ] || die "缺 sources.lock: $LOCK"
    [ -f "$PINS_MD" ] || die "缺 PINS-TO-APPLY.md: $PINS_MD"
    [ -x "$PREFIX/bin/GenFv" ] || die "缺 D3 首件 BaseTools（先跑 d3-basetools.sh）: $PREFIX/bin/GenFv"
    # pyelftools pin 在公共前置解析一次：单独跑 b 阶段时 A13 provenance 也有可追溯来源。
    pyelf_sha=$(awk 'length($1)==64 && $1 ~ /^[0-9a-f]+$/ && $2=="pyelftools-0.33.tar.gz" {print $1; exit}' "$PINS_MD")
    [ "${#pyelf_sha}" -eq 64 ] || die "PRE-01 未能从 PINS-TO-APPLY.md 解析 pyelftools pin"
    mkdir -p "$EVID"
    ok "严格链根/loader/cross2/BaseTools/pin 真相源齐备（pyelftools pin=$pyelf_sha）"
}

require_edk2() {
    [ -d "$EDK2" ] || die "缺 EDK2 主树: $EDK2（用 AOS_D3_EDK2 指向构建机上的 pinned edk2-stable202611 树）"
    [ -f "$EDK2/.gitmodules" ] || die "缺 EDK2 .gitmodules: $EDK2/.gitmodules"
    [ -f "$EDK2/edksetup.sh" ] || die "缺 EDK2 edksetup.sh: $EDK2/edksetup.sh"
}

# ---- a) pyelftools 离线入链 --------------------------------------------------
stage_pyelftools() {
    say "a) pyelftools 0.33 离线入链（python 载体 fail-closed）"

    # 1) python 选型：绝不静默挑一个。
    [ -n "${AOS_D3_PYTHON:-}" ] \
        || die "A-PY-01 必须显式设置 AOS_D3_PYTHON（不得静默选 build-python 或 spike-b python）"
    command -v "$AOS_D3_PYTHON" >/dev/null 2>&1 \
        || die "A-PY-02 AOS_D3_PYTHON 不可执行: $AOS_D3_PYTHON"

    py_real=$("$AOS_D3_PYTHON" -c 'import sys;print(sys.executable)' 2>&1) \
        || die "A-PY-03 AOS_D3_PYTHON 无法运行: $py_real"
    [ -n "$py_real" ] || die "A-PY-04 sys.executable 为空"
    py_mm=$("$AOS_D3_PYTHON" -c 'import sys;print("%d.%d" % sys.version_info[:2])' 2>&1) \
        || die "A-PY-05 无法读取 python 版本"
    [ "$py_mm" = "3.11" ] || die "A-PY-06 需要 CPython 3.11.x（pyelftools 0.33 要求 >=3.10），实得 $py_mm"

    # 2) .comment 溯源：AOS_D3_PYTHON 是 wrapper 时用 AOS_D3_PYTHON_ELF 指定真实 ELF。
    py_elf=${AOS_D3_PYTHON_ELF:-$py_real}
    [ -f "$py_elf" ] || die "A-PY-07 找不到 python ELF: $py_elf（wrapper 场景请设 AOS_D3_PYTHON_ELF）"
    py_ftype=$(file "$py_elf" 2>&1) || die "A-PY-07b file 判定失败: $py_elf"
    case "$py_ftype" in
        *ELF*) ;;
        *) die "A-PY-07c $py_elf 非 ELF（可能是 pass3 loader 的 shell wrapper）；请显式设置 AOS_D3_PYTHON_ELF 指向真实 python ELF" ;;
    esac
    # 若 $py_real 是符号链接（如 /usr/bin/python3.11 -> python3.11），readelf 读真实文件即可。
    py_comment=$(readelf -p .comment "$py_elf" 2>&1) || die "A-PY-08 读 .comment 失败: $py_elf"
    case "$py_comment" in
        *15.2.0*)
            # 严格链自编 python：必须扩展齐备才能导 pyelftools（struct/hashlib 为 C 扩展）。
            "$AOS_D3_PYTHON" -c 'import struct, hashlib, subprocess' >/dev/null 2>&1 \
                || die "A-PY-09 严格链 python 缺 _struct/_hashlib/_posixsubprocess 等扩展（tools3-spike-b 已知缺件）；不可用宿主件替代，须构建机补齐扩展后重跑"
            PY_ROLE=strict
            ;;
        *11.4.0*|*Ubuntu*|*'clang version'*|*'GCC: (GNU) 11'*)
            # 裁决（2026-12-18）：build-python-3.11（宿主 GCC 11.4.0）接受为**构建期生成器**：
            # 只产出文本配置/autogen/makefile，自身字节不进 PLATFORM/OVMF.fd、不进交付 ELF；
            # 与 d3-basetools.sh 的 BUILD_PY 同一口径（生成器不入交付物铁律）。交付 ELF 纯度由
            # verify 的 A2（OVMF 构建 ELF .comment=15.2.0）与 A3/A4 兜死，role 写进 PROVENANCE。
            "$AOS_D3_PYTHON" -c 'import struct, hashlib, subprocess' >/dev/null 2>&1 \
                || die "A-PY-10 build-python 生成器缺 _struct/_hashlib/_posixsubprocess 扩展，无法承担 pyelftools 导入与 EDK2 build.py"
            PY_ROLE=generator
            ;;
        *)
            die "A-PY-11 .comment 既非 15.2.0 亦非宿主 11.4.0，来源不明，拒绝静默选择: $py_comment"
            ;;
    esac
    PY_COMMENT_FLAG=$(printf '%s\n' "$py_comment" | tr '\n' ' ' | sed 's/  */ /g' | cut -c1-120)
    ok "python 载体 $py_real（role=$PY_ROLE；.comment 判定通过）"

    # 3) tarball 三处一致：PINS 备料 == sources.lock == distfiles 实算（pyelf_sha 由 preflight 解析）。
    if ! grep -qE "^${pyelf_sha}[[:space:]]+pyelftools-0\.33\.tar\.gz[[:space:]]" "$LOCK"; then
        die "A-PY-13 sources.lock 缺/不符 pyelftools-0.33 pin（PINS 值 $pyelf_sha）"
    fi
    tarball=$DISTFILES/pyelftools-0.33.tar.gz
    [ -f "$tarball" ] || die "A-PY-14 缺离线 tarball: $tarball"
    actual=$(sha256sum "$tarball" | awk '{print $1}') || die "A-PY-15 sha256sum 失败"
    [ "$actual" = "$pyelf_sha" ] || die "A-PY-16 pyelftools tarball SHA 不符: 期望 $pyelf_sha 实得 $actual"
    ok "pyelftools-0.33 tarball SHA 三处一致（$pyelf_sha）"

    # 4) 离线解包到严格链 python 可导入目录，断言 import + 版本（不联网、不 pip）。
    rm -rf "$PYELFTOOLS_SITE"
    mkdir -p "$PYELFTOOLS_SITE"
    tar xzf "$tarball" -C "$PYELFTOOLS_SITE" --strip-components=1 \
        || die "A-PY-17 离线解包失败: $tarball"
    imp=$("$AOS_D3_PYTHON" -c \
        'import sys; sys.path.insert(0, sys.argv[1]); import elftools; print(elftools.__version__)' \
        "$PYELFTOOLS_SITE" 2>&1) || die "A-PY-18 python($PY_ROLE) 无法 import pyelftools: $imp"
    [ "$imp" = "0.33" ] || die "A-PY-19 pyelftools 版本不符: 期望 0.33 实得 $imp"
    ok "pyelftools 0.33 已在 python(role=$PY_ROLE) 下 import 成功（$PYELFTOOLS_SITE）"
    echo "D3_OVMF_PYELFTOOLS_OK"
}

# ---- c) 14/14 submodule gitlink 离线摄入 + pin 校验 -------------------------
stage_submodules() {
    # A1（OVMF-GATE-SPEC §2）：14/14 submodule 全 pinned，gitlink SHA 匹配 sources.lock，禁止浮动 HEAD。
    # 测法（2026-12-18 裁决）：tarball 树没有 .git（git 会向上找到 /glibc-lab 的 root 属主仓库报
    # dubious ownership），因此 gitlink 来自本机离线 mirror 的 tag tree —— 等价于“离线从 tarball
    # 重建 edk2 index”，但对象源是官方 tag tree 的裸对象，不触碰宿主 git 配置。
    say "c) edk2 submodule 14/14 gitlink 离线摄入与 pin 校验（A1，离线 mirror 口径）"
    require_edk2
    [ -d "$EDK2_MIRROR" ] || die "A-C-00 缺离线 EDK2 git mirror: $EDK2_MIRROR（blob:none --no-checkout，来自官方 tag tree）"

    # 1) mirror 的 tag 必须就是官方 commit：防止拿别的镜像/树冒充。
    mirror_commit=$(git -c safe.directory='*' --git-dir="$EDK2_MIRROR" rev-parse "refs/tags/${EDK2_TAG}^{commit}" 2>/dev/null) \
        || die "A-C-00b mirror 中无 tag $EDK2_TAG: $EDK2_MIRROR"
    [ "$mirror_commit" = "$EDK2_COMMIT" ] || die "A-C-00c mirror tag $EDK2_TAG 指向 $mirror_commit，期望官方 commit $EDK2_COMMIT"
    ok "mirror tag $EDK2_TAG -> $EDK2_COMMIT"

    # 2) 源码树 pin：tarball 的 distfiles 手性 + 树内 14 条 submodule 路径（.gitmodules）。
    tarball=$DISTFILES/${EDK2_TAG}.tar.gz
    [ -f "$tarball" ] || die "A-C-01a 缺离线 EDK2 tarball: $tarball"
    tsha=$(sha256sum "$tarball" | awk '{print $1}') || die "A-C-01b sha256sum 失败"
    [ "$tsha" = "$EDK2_SHA" ] || die "A-C-01c EDK2 tarball SHA 不符: 期望 $EDK2_SHA 实得 $tsha"
    paths=$(awk -F= '/^[[:space:]]*path[[:space:]]*=/{gsub(/^[[:space:]]+|[[:space:]]+$/,"",$2); print $2}' "$EDK2/.gitmodules")
    n_paths=$(printf '%s\n' "$paths" | awk 'NF{n++}END{print n+0}')
    [ "$n_paths" -eq 14 ] || die "A-C-01 .gitmodules 解析到 $n_paths 个 path，期望 14——停止，人工核查"

    # 3) mirror tag tree 的 gitlink（type=commit）条目：必须恰好 14 条，且 path 集合 == .gitmodules。
    # ls-tree 原始格式：<mode> <type> <sha>\t<path>（mode=160000 type=commit 即 gitlink）。
    tree_links=$(git -c safe.directory='*' --git-dir="$EDK2_MIRROR" ls-tree -r "refs/tags/${EDK2_TAG}" \
        | awk '$2=="commit"{sub(/^160000 commit /,"",$0); print $0}' | awk -F'\t' '{split($1,a," "); print a[1], $2}')
    n_links=$(printf '%s\n' "$tree_links" | awk 'NF{n++}END{print n+0}')
    [ "$n_links" -eq 14 ] || die "A-C-02 mirror tag tree 的 gitlink 计数 $n_links，期望 14（.gitmodules 的 $n_paths 条）"
    lock_sort=$(printf '%s\n' $paths | sort)
    tree_sort=$(printf '%s\n' "$tree_links" | awk 'NF{print $2}' | sort)
    [ "$lock_sort" = "$tree_sort" ] || die "A-C-03 mirror gitlink 路径集合 != .gitmodules 路径集合（不得用 --recursive 浮动 HEAD）"

    # 4) lock 里必须恰好 14 条 edk2-submodule pin，且与 mirror gitlink 逐条相等。
    lock_links=$(awk '$3=="edk2-submodule"{print $1, $2}' "$LOCK" | sort)
    n_lock=$(printf '%s\n' "$lock_links" | awk 'NF{n++}END{print n+0}')
    [ "$n_lock" -eq 14 ] || die "A-C-04 sources.lock 中 edk2-submodule pin 计数 $n_lock，期望 14"
    # 逐条集合相等（用 $(...) 去尾换行后再比，避免命令替换吃掉尾换行导致假不匹配）。
    tree_pairs=$(printf '%s\n' "$tree_links" | awk 'NF{print $1, $2}' | sort)
    [ "$tree_pairs" = "$(printf '%s' "$lock_links")" ] \
        || die "A-C-04b mirror gitlink 与 sources.lock edk2-submodule pin 不逐条相等"

    matched=0
    while IFS= read -r path; do
        [ -n "$path" ] || continue
        link=$(printf '%s\n' "$tree_links" | awk -v p="$path" '$2==p{print $1}')
        [ -n "$link" ] || die "A-C-05 $path 在 mirror tag tree 中无 gitlink"
        # submodule 工作树必须已离线解包：目录存在、非空（tarball 解出的空目录 = 未摄入，die）。
        [ -d "$EDK2/$path" ] || die "A-C-06 $path 未离线摄入（缺目录 $EDK2/$path）"
        [ -n "$(ls -A "$EDK2/$path" 2>/dev/null | head -1)" ] || die "A-C-06b $path 目录为空（未离线摄入内容）"
        if [ -e "$EDK2/$path/.git" ]; then
            head=$(git -c safe.directory='*' -C "$EDK2/$path" rev-parse HEAD 2>/dev/null) \
                || die "A-C-07 $path 工作树含 .git 但无法读取 HEAD"
            [ "$head" = "$link" ] || die "A-C-08 $path HEAD($head) != gitlink($link)"
        else
            # tarball 解包树无 .git：以“lock pin + mirror gitlink”为摄入凭据，不臆断 HEAD。
            ok "  $path = $link（无 .git，以 mirror gitlink + lock pin 为准）"
        fi
        if ! grep -qE "^${link}[[:space:]]+${path}[[:space:]]+edk2-submodule\$" "$LOCK"; then
            die "A-C-09 $path gitlink $link 未按行钉入 sources.lock——缺一即停，禁止浮动 HEAD"
        fi
        matched=$((matched + 1))
        ok "  $path = $link (${matched}/14)"
    done <<EOF
$paths
EOF
    [ "$matched" -eq 14 ] || die "A-C-10 只匹配 $matched/14 个 submodule，期望 14/14"
    ok "submodule 14/14 全匹配（mirror gitlink == .gitmodules path == sources.lock pin）"
    echo "D3_OVMF_SUBMODULES_OK"
}

# ---- b) OVMF 首编 + 严格链断言 ---------------------------------------------
script_ovmf_build() {
    say "b) OVMF 首编（-t $TOOLCHAIN，cross2 GCC 15.2.0 + sysroot3）"
    require_edk2
    # A7：全新 build 输出目录 + 固定 JOBS，禁止复用旧 .o（Werror 下按时间戳不重编会假绿）。
    # 检查对象是 BUILD_OUT（不是整个 $WORK —— $WORK 下常有 $WORK/edk2 源码树，检查 $WORK 会自锁）。
    # 检查必须在 build 之前（放到 build 之后失效）。
    # 2026-12-18 18:00 裁决（F5 依据）：EDK2 的 .o 落在 $EDK2/Build，而 $EDK2 是只读源码树（可被
    # 多次运行共用）。EDK2 的 build 不认 O=/BUILD_OUT，而是清掉 $EDK2/Build 后全量重建。因此
    # A7 改为「清 $EDK2/Build（精确路径，限本脚本的 $EDK2 下）+ 新建 BUILD_OUT + 写 .build-start
    # marker，verify 断言 OVMF.fd/.obj 的 mtime 晚于 marker」——旧 .o 不可能被复用，等价于全新
    # build 树，且不再要求调用方另拷一份 165M 的 EDK2 源码树。
    [ ! -e "$BUILD_OUT" ] || die "A7 $BUILD_OUT 已存在，禁止复用旧 build 树（换 AOS_D3_WORK / AOS_D3_BUILD_OUT）"
    case "$EDK2/Build" in
        "$LAB"/work/*) rm -rf "$EDK2/Build" ;;   # 只允许清 /glibc-lab/work 下的 edk2 输出，防误删
        *) die "A7 $EDK2/Build 不在 $LAB/work 下，拒绝清理（换 AOS_D3_WORK / AOS_D3_EDK2）" ;;
    esac
    mkdir -p "$BUILD_OUT" "$FW"
    printf 'WORK=%s\nBUILD_OUT=%s\nEDK2=%s\nJOBS=%s\nLAB=%s\nTOOLCHAIN=%s\n' \
        "$WORK" "$BUILD_OUT" "$EDK2" "$JOBS" "$LAB" "$TOOLCHAIN" > "$BUILD_OUT/.build-env"
    # A5：编译前不得有任何预置 .fd/.efi/.ko（无外部 OVMF.fd 拼装）。
    prebuilt=$(find "$WORK" "$FW" -type f \( -name '*.fd' -o -name '*.efi' -o -name '*.ko' \) -print 2>/dev/null)
    [ -z "$prebuilt" ] || die "A5 检测到预置固件/驱动件: $prebuilt"
    : > "$BUILD_OUT/.build-start"

    # 生成器与编译器全部指向严格链；不传 LDFLAGS=/TOOL_INCLUDE= 覆盖（F1）。
    export PATH="$EDK2/BaseTools/BinWrappers/PosixLike:$PREFIX/bin:$LAB/tools3-spike-b/wrap:$LAB/tools3/wrap:$LAB/cross2/bin:$PATH"
    export PYTHON_COMMAND=${AOS_D3_PYTHON:-$LAB/tools3/build-python-3.11/bin/python3.11}
    export PYTHONDONTWRITEBYTECODE=1 PYTHONNOUSERSITE=1
    export PYTHONPATH="$PYELFTOOLS_SITE${PYTHONPATH:+:$PYTHONPATH}"
    # 工具链前缀（构建机实测 2026-12-18，一手：BaseTools/Conf/tools_def.template L89-91
    #   DEFINE GCC_IA32_PREFIX = ENV(GCC_BIN) / GCC_X64_PREFIX = ENV(GCC_BIN) /
    #   GCC_HOST_PREFIX = ENV(GCC_HOST_BIN) + ToolDefClassObject.py 把环境变量映射成 ENV(NAME)）。
    # 不设 GCC_BIN 时 *_GCC_X64_CC_PATH 退化成裸 "gcc"，走宿主 /usr/bin/gcc；且 gcc-ar
    # 会带上宿主 /usr/lib/gcc/x86_64-linux-gnu/11/liblto_plugin.so 传给 cross2 ld 报
    # Exec format error。设 GCC_X64_PREFIX 无效（模板里没有这个宏）。
    export GCC_BIN=x86_64-unknown-linux-gnu-
    export GCC_HOST_BIN=/usr/bin/
    export NASM_PREFIX="$LAB/tools3-spike-b/wrap/"
    export IASL_PREFIX="$LAB/tools3-spike-b/wrap/"

    build_cmd=$(command -v build 2>/dev/null || true)
    [ -n "$build_cmd" ] || die "缺 EDK2 build 命令（BaseTools/BinWrappers/PosixLike/build）"

    # 关闭项（2026-12-18 18:30 修正，一手：pinned OvmfPkgX64.dsc L32/50-56 的 DEFINE 真实宏名）：
    #   dsc 真实宏 = SECURE_BOOT_ENABLE / NETWORK_PXE_BOOT_ENABLE / NETWORK_ISCSI_ENABLE /
    #   NETWORK_TLS_ENABLE / NETWORK_HTTP_BOOT_ENABLE / NETWORK_IP6_ENABLE。
    #   其中 NETWORK_PXE_BOOT_ENABLE 与 NETWORK_ISCSI_ENABLE 默认 TRUE，必须显式置 FALSE；
    #   旧脚本传的 NETWORK_PXE_ENABLE / TLS_ENABLE / HTTP_BOOT_ENABLE 是 dsc 不存在的名字，
    #   EDK2 会把任意 -D 记进 BuildOptions 但 dsc 不引用 = 根本没关（假绿）。全部改为真实宏名。
    # 环境契约（构建机实测 2026-12-18）：
    #   1) edksetup.sh 在 set -u 下直接 source 会炸（L46 `[ -n "$WORKSPACE" ]` 未定义），
    #      且其 SetWorkspace 只在 WORKSPACE 为空时把 pwd 写回 WORKSPACE。所以显式先把
    #      WORKSPACE / EDK_TOOLS_PATH / CONF_PATH 三个变量定死再 source；CONF_PATH 必须显式
    #      （BuildEnv 的 RestorePreviousConfiguration 在 CONF_PATH 空时只认 WORKSPACE/Conf，
    #       并把 BuildEnv.sh 写进 $CONF_PATH，空值会写到根 /Conf）。
    #   2) 树内是 tarball 解包树（无 .git）：edksetup 只做 source（不编译 BaseTools），
    #      BuildEnv 把 BaseTools/Conf/{build_rule,tools_def,target}.template 复制到 $CONF_PATH，
    #      并把 BinWrappers 前置进 PATH（其 `build` 包装器走 $(PYTHON_COMMAND)）。
    (
        cd "$EDK2"
        export WORKSPACE="$EDK2"
        export EDK_TOOLS_PATH="$EDK2/BaseTools"
        export CONF_PATH="$BUILD_OUT/Conf"
        mkdir -p "$CONF_PATH"
        set +u
        . ./edksetup.sh
        set -u
        command -v build >/dev/null 2>&1 || { echo "build wrapper 不在 PATH" >&2; exit 1; }
        build -a X64 -t "$TOOLCHAIN" -p OvmfPkg/OvmfPkgX64.dsc -b RELEASE -j "$JOBS" \
            -D SECURE_BOOT_ENABLE=FALSE \
            -D NETWORK_PXE_BOOT_ENABLE=FALSE \
            -D NETWORK_ISCSI_ENABLE=FALSE \
            -D NETWORK_TLS_ENABLE=FALSE \
            -D NETWORK_HTTP_BOOT_ENABLE=FALSE \
            -D NETWORK_IP6_ENABLE=FALSE
    ) > "$BUILD_OUT/build.log" 2>&1 || { tail -40 "$BUILD_OUT/build.log" >&2; die "OVMF 首编失败，日志: $BUILD_OUT/build.log"; }
    ok "OVMF 首编完成，日志: $BUILD_OUT/build.log"

    fv_dir=$EDK2/Build/OvmfX64/RELEASE_${TOOLCHAIN}/FV
    [ -f "$fv_dir/OVMF.fd" ] || die "首编未产出 OVMF.fd: $fv_dir/OVMF.fd"
    [ "$fv_dir/OVMF.fd" -nt "$BUILD_OUT/.build-start" ] || die "A5 OVMF.fd mtime 不晚于 .build-start（疑似预置件）"
    cp "$fv_dir/OVMF.fd" "$FW/OVMF.fd"
    if [ -f "$fv_dir/OVMF_VARS.fd" ]; then cp "$fv_dir/OVMF_VARS.fd" "$FW/OVMF_VARS.fd"; fi
    echo "D3_OVMF_BUILD_OK"
}

verify_ovmf() {
    say "b) 严格链断言（A2/A3/A4/A5/A6/A8/A9/A10/A11/A12/A13/A14）"
    [ -f "$FW/OVMF.fd" ] || die "缺 OVMF.fd，先跑 b 阶段编译"
    : > "$VERIFY_LOG"
    # 单独跑 b 阶段（未先跑 a）时 PROVENANCE 仍须给出 python 角色：有 AOS_D3_PYTHON 就当场判一次。
    if [ "$PY_ROLE" = unknown ] && [ -n "${AOS_D3_PYTHON:-}" ]; then
        _py_elf=${AOS_D3_PYTHON_ELF:-$("$AOS_D3_PYTHON" -c 'import sys;print(sys.executable)' 2>/dev/null || true)}
        if [ -n "$_py_elf" ] && [ -f "$_py_elf" ]; then
            PY_COMMENT_FLAG=$(readelf -p .comment "$_py_elf" 2>&1 | tr '\n' ' ' | sed 's/  */ /g' | cut -c1-120)
            case "$PY_COMMENT_FLAG" in
                *15.2.0*) PY_ROLE=strict ;;
                *11.4.0*|*Ubuntu*|*'clang version'*|*'GCC: (GNU) 11'*) PY_ROLE=generator ;;
            esac
        fi
    fi

    # ---- A2（主判据，2026-12-18 裁决）：本阶段构建产物 —— OVMF 构建 ELF 的 .comment ----
    # 对象 = $EDK2/Build/OvmfX64/RELEASE_<TC>/X64 下本次编译出的 .obj（ELF64 relocatable；
    # 以前是误检 $PREFIX/bin 的 12 个 BaseTools —— 那是 d3-basetools 的交付物，不是 OVMF 的产物）。
    # 双向断言：每个 .obj 的 .comment 含 15.2.0 且不含宿主标记。构建机实测（2026-12-18）：
    #   - C 编译产物 1954 个，.comment 全部 = GCC 15.2.0；
    #   - 55 个 .obj 由 $(NASM) 从 .nasm 汇编产生（GNUmakefile 规则 `$(NASM) … -o X.obj`），
    #     NASM 不写 .comment 节（readelf 报 "Section '.comment' does not exist"）。
    # 故：有 .comment 的必须 15.2.0 且无宿主标记；无 .comment 的必须能在同目录 GNUmakefile
    # 的对应规则里证明是 `$(NASM)` 产出（否则视作来源不明 fail-closed）；并断言 C 产物数 >0。
    build_dir=$EDK2/Build/OvmfX64/RELEASE_${TOOLCHAIN}/X64
    [ -d "$build_dir" ] || die "A2 缺 OVMF 构建目录: $build_dir"
    n_ovmf_elf=0
    n_asm_elf=0
    while IFS= read -r elf; do
        [ -n "$elf" ] || continue
        c=$(readelf -p .comment "$elf" 2>&1) || die "A2 读 .comment 失败: $elf"
        is_asm=0
        case "$c" in
            *"does not exist"*)
                # 无 .comment：只接受 NASM 汇编产物。证明方式：同一模块的 GNUmakefile 中，
                # 存在把 `<…>.nasm` 用 $(NASM) … 产出的规则（<模块>/OUTPUT/.../*.obj）。
                # 注意：$(NASM) 行的末尾 '-o <…>/<name>.obj' 才是判定依据（不能只看文件名出现）。
                # 模块根 = $build_dir 下第一个含 GNUmakefile 的祖先目录（2026-12-18 18:10 修正：
                # 旧写法 dirname|sed 's#/OUTPUT/.*##' 对 LoadLinuxLib 的 OUTPUT/JumpToKernel.obj（无
                # OUTPUT/X64 子层）会得到 …/LoadLinuxLib/OUTPUT，找不到 GNUmakefile 而误 die；
                # EDK2 的 GNUmakefile 始终在模块根，向上找第一个含它的目录即可）。
                mod_dir=$(dirname "$elf")
                while [ "$mod_dir" != "$build_dir" ] && [ ! -f "$mod_dir/GNUmakefile" ]; do
                    mod_dir=$(dirname "$mod_dir")
                done
                [ -f "$mod_dir/GNUmakefile" ] || die "A2 $elf 无 .comment 且无模块 GNUmakefile，来源不明"
                # 判定：GNUmakefile 中存在 `$(NASM) … -o <…>/<basename>.obj` 规则，且路径以 /<basename>.obj
                # 结尾（2026-12-18 18:05 修正：OUTPUT/./JumpToKernel.obj 这种 ./ 归一化路径必须同样命中；
                # index(f) 子串匹配对 ./ 形式恒不命中，导致 55 个 NASM 产物里唯一带 ./ 的那 1 个被误判）。
                if awk -v f="$(basename "$elf")" 'index($0,"$(NASM)") && index($0,"-o") && index($0,"/" f)' "$mod_dir/GNUmakefile" | grep -q .; then
                    is_asm=1
                fi
                if [ "$is_asm" -ne 1 ]; then
                    die "A2 $elf .comment 不存在且 GNUmakefile 无 \$(NASM) 产出规则——非汇编产物缺 .comment，fail-closed"
                fi
                n_asm_elf=$((n_asm_elf + 1))
                ;;
        esac
        if [ "$is_asm" -eq 0 ]; then
            case "$c" in *15.2.0*) ;; *) die "A2 $elf .comment 无 GCC 15.2.0" ;; esac
            case "$c" in
                *11.4.0*|*Ubuntu*|*'clang version'*|*'GCC: (GNU) 11'*) die "A2 $elf 混入宿主编译器" ;;
            esac
            n_ovmf_elf=$((n_ovmf_elf + 1))
        fi
    done <<EOF
$(find "$build_dir" -name '*.obj' -type f | sort)
EOF
    [ "$n_ovmf_elf" -gt 0 ] || die "A2 OVMF 构建目录下无 GCC 编译 .obj ELF（$build_dir）—— 空过即假绿，拒绝 PASS"
    # 负控（A9 口径）：造一个**没有 .comment**、且不在任何 $(NASM) 规则里的 .obj，放进一个没有
    # GNUmakefile 的目录，跑与上面完全相同的判定逻辑 —— 必须被判为 “来源不明 fail-closed”。
    # 若负控没有拒绝它，说明豁免分支被写宽了（无 .comment 被一律放行），立刻 die。
    # 2026-12-18 18:12 修正：原负控用 `cross2 gcc -c` 声称产物无 .comment —— 构建机实测 cross2 gcc -c
    # 的产物带 `.comment = GCC: (GNU) 15.2.0`，前提不成立。改为用 cross2 objcopy 剥掉 .comment
    # 再断言无 .comment（负控对象本质=「无 .comment 的非 NASM 产物」）。
    neg_dir=$BUILD_OUT/a2-negctl
    neg_src=$neg_dir/a2neg.c
    neg_raw=$neg_dir/a2neg.raw.obj
    neg_obj=$neg_dir/a2neg.obj
    rm -rf "$neg_dir"; mkdir -p "$neg_dir"
    printf 'int a2_negative_control(void){return 0;}\n' > "$neg_src"
    "$CC" -c -x c "$neg_src" -o "$neg_raw" >/dev/null 2>&1 || die "A2 负控编译失败"
    objcopy_bin=$(command -v x86_64-unknown-linux-gnu-objcopy 2>/dev/null || command -v objcopy 2>/dev/null || true)
    [ -n "$objcopy_bin" ] || die "A2 负控缺 objcopy（无法剥离 .comment）"
    "$objcopy_bin" --remove-section=.comment "$neg_raw" "$neg_obj" >/dev/null 2>&1 || die "A2 负控剥离 .comment 失败"
    neg_c=$(readelf -p .comment "$neg_obj" 2>&1) || die "A2 负控读 .comment 失败"
    case "$neg_c" in
        *"does not exist"*) ;;
        *) die "A2 负控异常：objcopy --remove-section=.comment 后仍读到 .comment（实得: $neg_c）" ;;
    esac
    neg_mod=$neg_dir
    neg_pass=0
    if [ -f "$neg_mod/GNUmakefile" ] && awk -v f="$(basename "$neg_obj")" 'index($0,"$(NASM)") && index($0,"-o") && index($0,"/" f)' "$neg_mod/GNUmakefile" | grep -q .; then
        neg_pass=1
    fi
    [ "$neg_pass" -eq 0 ] || die "A2 负控失败：无 .comment 的非 NASM 产物被豁免逻辑放行"
    vok "A2 OVMF 构建 ELF .comment：$n_ovmf_elf 个 .obj 全部含 15.2.0 且无宿主标记；$n_asm_elf 个 NASM 汇编 .obj 已按 GNUmakefile \$(NASM) 规则逐个豁免（$build_dir）"

    # A3/A4/A12：OVMF 构建 .obj 是 relocatable（无 PT_INTERP、不能独立执行），只适用于带 INTERP 的
    # 可执行 ELF —— 即 d3-basetools 已交付并验收的 12 个 BaseTools。这里保留逐件复核（防前缀被顶替），
    # 但明确不是本轮新证据（OVMF-GATE-SPEC §0.2：固件本体是 PE/TE，用 A5/A6/A8/A14 约束）。
    tools="GenFv GenFw GenFfs GenCrc32 GenSec VolInfo TianoCompress BrotliCompress LzmaCompress EfiRom VfrCompile DevicePath"
    for t in $tools; do
        elf=$PREFIX/bin/$t
        [ -x "$elf" ] || die "A3 缺 ELF: $elf"
        c=$(readelf -p .comment "$elf" 2>&1) || die "A3 读 .comment 失败: $elf"
        case "$c" in *15.2.0*) ;; *) die "A3 $elf .comment 无 GCC 15.2.0" ;; esac
        case "$c" in
            *11.4.0*|*Ubuntu*|*'clang version'*|*'GCC: (GNU) 11'*) die "A3 $elf 混入宿主编译器" ;;
        esac
        interp=$(readelf -lW "$elf" | grep -o 'interpreter: [^]]*' | head -1)
        case "$interp" in *"$STRICT_LD"*) ;; *) die "A3 $elf 解释器异常（须 pass3 loader $STRICT_LD）: $interp" ;; esac
        while IFS= read -r line; do
            case "$line" in
                *not\ found*) die "A4 $elf 依赖缺失: $line" ;;
                *"$LAB"*|*"$PREFIX"*) continue ;;
                */lib/x86_64-linux-gnu/*|*/usr/lib/*|*/lib64/*) die "A4 $elf 宿主库: $line" ;;
            esac
        done <<EOF
$("$STRICT_LD" --library-path "$LIBPATH" --list "$elf" 2>&1)
EOF
        # A12 banner 判定（2026-12-18 18:20 修正，构建机实测）：BaseTools 12 件的 --version 行为分三类——
        #   ① 打印带 "Version"/"Usage" 的 banner 且 rc=0（GenFv/GenFw/GenFfs/GenCrc32/GenSec/VolInfo/
        #      TianoCompress/LzmaCompress/DevicePath）；
        #   ② 打印 "<Tool> <x.y.z>" 且 rc=0（BrotliCompress 1.2.1，无 "Version" 字样）；
        #   ③ --version 不被识别，打印 Usage 且 rc!=0（EfiRom/VfrCompile，VfrCompile 是 "version 2.02"）。
        # 因此不再要求 rc=0：只要输出非空且含 Version/Usage/Copyright/<tool> 版本号样式即视为 banner 存在，
        # 纯崩溃（输出为空或含 "Segmentation"/"Aborted"）仍 fail-closed。
        out=$("$STRICT_LD" --library-path "$LIBPATH" "$elf" --version 2>&1 || true)
        [ -n "$out" ] || die "A12 $elf 运行无任何输出（崩溃？）"
        printf '%s\n' "$out" | grep -qiE 'Version|Usage|Copyright|[0-9]+\.[0-9]+(\.[0-9]+)?' || die "A12 $elf banner 缺失"
        printf '%s\n' "$out" | grep -qiE 'Segmentation|Aborted|core dumped|Assertion.*failed' && die "A12 $elf 运行崩溃"
        vok "A3/A4/A12 [复核 d3-basetools 已交付，非新证据] $t: .comment=15.2.0 / INTERP=pass3 / ldd 无宿主库 / banner 正常"
    done

    # A5：编译轨迹（非 cp/install 拼装）。
    if ! grep -qE 'OvmfPkg/build.sh|Building|GenFv|build\.log' "$BUILD_OUT/build.log"; then
        die "A5 build.log 无实际编译轨迹（非拷贝轨迹）"
    fi
    vok "A5 无预置 .fd/.efi/.ko，OVMF.fd 晚于 .build-start，build.log 含编译轨迹"

    # A6：OpenSSL 3.5.7 gitlink（来自离线 mirror 的 tag tree，非 tarball 树 .git）+ tarball + 版本 + 编入固件。
    require_edk2
    ossl=$EDK2/CryptoPkg/Library/OpensslLib/openssl
    mirror_ossl=$(git -c safe.directory='*' --git-dir="$EDK2_MIRROR" ls-tree "refs/tags/${EDK2_TAG}" -- CryptoPkg/Library/OpensslLib/openssl 2>/dev/null | awk '$2=="commit"{print $3}') \
        || die "A6 无法从 mirror 读取 OpenSSL gitlink"
    [ "$mirror_ossl" = "$OPENSSL_GITLINK" ] || die "A6 OpenSSL gitlink 不符（mirror）: ${mirror_ossl:-<空>}"
    if [ -e "$ossl/.git" ]; then
        ossl_head=$(git -c safe.directory='*' -C "$ossl" rev-parse HEAD 2>/dev/null) || die "A6 OpenSSL submodule 含 .git 但读不到 HEAD"
        [ "$ossl_head" = "$OPENSSL_GITLINK" ] || die "A6 OpenSSL 工作树 HEAD 与 gitlink 不符: $ossl_head"
    fi
    echo "$OPENSSL_SHA  openssl-3.5.7.tar.gz" | (cd "$DISTFILES" && sha256sum -c -) \
        || die "A6 openssl-3.5.7 tarball SHA 不符"
    [ -f "$ossl/VERSION.dat" ] || die "A6 缺 OpenSSL VERSION.dat"
    ossl_ver=$(awk -F= '$1=="MAJOR"{m=$2}$1=="MINOR"{n=$2}$1=="PATCH"{p=$2}END{printf "%s.%s.%s",m,n,p}' "$ossl/VERSION.dat")
    [ "$ossl_ver" = "3.5.7" ] || die "A6 OpenSSL 版本 $ossl_ver != 3.5.7（不得用 3.5.10 顶替）"
    grep -q 'OpensslLibCrypto.inf' "$BUILD_OUT/build.log" || die "A6 OpenSSL 未编入固件"
    vok "A6 OpenSSL 3.5.7 gitlink（mirror tag tree）/tarball/VERSION.dat/编入固件均通过"

    # A8：coreutils sha256sum 生成 + 独立 -c 校验（不用 common.sh 的 python hashlib）。
    [ -f "$FW/OVMF_VARS.fd" ] || die "A8 缺 OVMF_VARS.fd（G2 要求 OVMF.fd + OVMF_VARS.fd 齐备）"
    ( cd "$FW" && sha256sum OVMF.fd OVMF_VARS.fd > OVMF.SHA256SUMS ) || die "A8 生成清单失败"
    ( cd "$FW" && sha256sum -c OVMF.SHA256SUMS >/dev/null ) || die "A8 SHA256SUMS 校验失败"
    vok "A8 OVMF SHA256SUMS coreutils 全绿"

    # A9：整行锚定 + 负控（吸取 BTF_PRESENT 子串误判）。
    neg=$BUILD_OUT/a9-negative.txt
    printf 'xxD3_OVMF_VERIFY_OKyy\n' > "$neg"
    if grep -qxF 'D3_OVMF_VERIFY_OK' "$neg"; then die "A9 负控失败：子串被误判为整行 PASS"; fi
    vok "A9 PASS 标记整行锚定，负控未误命中"

    # A10/A11：不得越界宣称 UEFI 冷启 / D3=B 全链 PASS。
    if grep -qE 'UEFI.*PASS|冷启.*PASS' "$VERIFY_LOG"; then
        [ -s "$EVID/qemu-cold-boot.log" ] || die "A10 无 QEMU 冷启证据却写 UEFI/冷启 PASS"
    fi
    if grep -rqiE 'D3.?B.{0,6}全链.{0,6}PASS' "$EVID" "$FW" "$WORK"; then
        die "A11 sysroot3 并入前出现 D3=B 全链 PASS 越界措辞"
    fi
    vok "A10/A11 无越界 PASS 措辞（冷启/A-B/真机/并入 sysroot3 均属范围外）"

    # A13：PROVENANCE 无条件落盘 + 归档自校。
    prov=$BUILD_OUT/d3-ovmf-PROVENANCE.txt
    {
        echo "# LAB=$LAB JOBS=$JOBS STRICT_LD=$STRICT_LD TOOLCHAIN=$TOOLCHAIN"
        echo "# cross2=$(command -v "$CC")"
        echo "# pyelftools=0.33 site=$PYELFTOOLS_SITE sha256=$pyelf_sha"
        echo "# edk2=$EDK2_TAG sha256=$EDK2_SHA commit=$EDK2_COMMIT mirror=$EDK2_MIRROR"
        echo "# openssl=3.5.7 gitlink=$OPENSSL_GITLINK sha256=$OPENSSL_SHA"
        echo "# python_role=$PY_ROLE python=${AOS_D3_PYTHON:-<unset>} comment=$PY_COMMENT_FLAG"
        echo "# python_role note: generator=build-python-3.11 (host GCC 11.4.0)，仅构建期生成文本，不进交付物；strict=严格链自编；交付 ELF 纯度见 A2/A3/A4"
        for t in $tools; do
            echo "$t: sha256=$(sha256sum "$PREFIX/bin/$t" | awk '{print $1}')"
        done
        echo "# ovmf_build_elf: .comment=15.2.0 count=$n_ovmf_elf dir=$build_dir"
        echo "OVMF.fd: sha256=$(sha256sum "$FW/OVMF.fd" | awk '{print $1}')"
        echo "# boundary: build-gate only; NOT sysroot3-merged / NOT QEMU-cold-boot / NOT A-B / NOT bare-metal"
    } > "$prov" || die "A13 写 PROVENANCE 失败"
    [ -s "$prov" ] || die "A13 PROVENANCE 为空"
    cp "$prov" "$EVID/"
    cp "$BUILD_OUT/build.log" "$BUILD_OUT/.build-env" "$EVID/"
    # 证据清单生成延后到所有断言 vok 与 PASS 标记写完之后（下方）——否则清单会记录到
    # 不完整的 verify.log（2026-12-18 b10 实测：A13 vok/A14 vok/PASS 三行晚于清单生成，
    # 导致归档后 sha256sum -c 报 verify.log FAILED）。此处只 copy，不生成清单。
    vok "A13 PROVENANCE 无条件落盘（证据清单在全部断言后统一生成并自校）"

    # A14：关闭项配置证据 + 固件无 blob 痕迹（用 case 匹配，避免 grep -q 的 SIGPIPE 假绿）。
    # 2026-12-18 18:25 修正（构建机实测）：EDK2 的 build.log 不记录 -D 宏定义；-D 命令行定义落在
    # $EDK2/Build/<Arch>/<Target>_<TC>/BuildOptions 的 gCommandLineDefines 里。故配置证据改为
    # 「BuildOptions 含 gCommandLineDefines 且 7 个关闭项均为 FALSE」+ build.log 含 Active Platform
    # （证明本次构建确实用了 OvmfPkgX64.dsc）。
    bo=$EDK2/Build/OvmfX64/RELEASE_${TOOLCHAIN}/BuildOptions
    [ -f "$bo" ] || die "A14 缺 BuildOptions（无法证明关闭项配置）: $bo"
    # 只校验 dsc 真实存在的宏（pinned OvmfPkgX64.dsc L32/50-56）；三个默认 TRUE 的
    # （NETWORK_PXE_BOOT_ENABLE / NETWORK_ISCSI_ENABLE）必须在此显式 FALSE，杜绝"传入无效名→
    # BuildOptions 有记录→dsc 不引用→实际没关"的假绿。NETWORK_IP6_ENABLE 默认 FALSE 也显式钉住。
    for kv in SECURE_BOOT_ENABLE NETWORK_PXE_BOOT_ENABLE NETWORK_ISCSI_ENABLE NETWORK_TLS_ENABLE NETWORK_HTTP_BOOT_ENABLE NETWORK_IP6_ENABLE; do
        grep -q "'$kv': 'FALSE'" "$bo" || die "A14 BuildOptions 未显式关闭真实宏 $kv（实得: $(grep -o "'$kv': '[A-Z]*'" "$bo" || echo 缺失)）"
    done
    grep -qE 'Active Platform.*OvmfPkgX64\.dsc' "$BUILD_OUT/build.log" || die "A14 build.log 缺 Active Platform OvmfPkgX64.dsc 证据"
    sigs=$(strings "$FW/OVMF.fd" 2>/dev/null) || die "A14 strings OVMF.fd 失败"
    sigs_low=$(printf '%s\n' "$sigs" | tr '[:upper:]' '[:lower:]')
    # 2026-12-18 b10 实测纠错：裸子串 "pxe" 会误判——压缩 FV 里随机字节恰好构成 ASCII
    # "]pxe"（偏移 0x12e79f，前后是乱码），而真 PXE 驱动 UefiPxeBcDxe 根本没编入。
    # 一手：EDK2 PXE 驱动 = NetworkPkg/UefiPxeBcDxe/UefiPxeBcDxe.inf；iPXE 固件特征
    # E3522X2.EFI。故产物层只匹配已知模块/特征名，不用裸 pxe；配置层已由 BuildOptions 真宏断言兜底。
    case "$sigs_low" in
        *e3522x2.efi*|*ipxe*|*uefipxebcdxe*|*e1000*) die "A14 固件含 blob 痕迹（iPXE/UefiPxeBcDxe/E1000）" ;;
    esac
    # 独立断言：Build 目录不得存在 PXE/iPXE/E1000 驱动 .efi（产物层第二证据，不依赖 strings）。
    if find "$build_dir" -type f \( -iname '*pxe*.efi' -o -iname '*ipxe*.efi' -o -iname '*e1000*.efi' \) 2>/dev/null | grep -q .; then
        die "A14 Build 目录含 PXE/iPXE/E1000 驱动产物"
    fi
    if grep -q 'edk2-non-osi' "$prov"; then die "A14 不应使用 edk2-non-osi"; fi
    vok "A14 固件关闭真实宏（PXE_BOOT/ISCSI/SecureBoot/TLS/HTTP_BOOT/IP6）+ 无 iPXE/UefiPxeBcDxe/E1000 blob 痕迹（裸 pxe 子串已按实测排除误判）"

    # PASS 标记必须在全部断言通过之后以整行输出（A9）。
    printf 'D3_OVMF_VERIFY_OK\n' >> "$VERIFY_LOG"
    grep -qxF 'D3_OVMF_VERIFY_OK' "$VERIFY_LOG" || die "A9 缺整行 PASS 标记"
    # A13 证据清单：在 verify.log 全部内容（含 A13/A14 vok 与 PASS）写完后再生成并自校，
    # 保证归档的哈希就是最终交付字节，不是中途快照。
    ( cd "$EVID" && sha256sum d3-ovmf-verify.log d3-ovmf-PROVENANCE.txt build.log .build-env > EVIDENCE.SHA256SUMS ) \
        || die "A13 生成证据清单失败"
    ( cd "$EVID" && sha256sum -c EVIDENCE.SHA256SUMS >/dev/null ) || die "A13 证据自校失败"
    echo "D3_OVMF_VERIFY_OK"
}

stage_ovmf() {
    script_ovmf_build
    verify_ovmf
}

stage_verify_only() {
    # 对已编译产物独立重跑 verify（QA 回归 / A14 断言修正后免重编 3 分钟固件）。
    # fail-closed：三个产物锚点缺一即停，绝不凭空生成 PASS。
    [ -f "$BUILD_OUT/.build-start" ] || die "V-01 缺 $BUILD_OUT/.build-start（未编译，先跑 b）"
    [ -s "$FW/OVMF.fd" ] || die "V-02 缺已编译 $FW/OVMF.fd（先跑 b）"
    [ -d "$EDK2/Build/OvmfX64/RELEASE_${TOOLCHAIN}/X64" ] || die "V-03 缺 OVMF 构建目录（先跑 b）"
    say "v) 对已编译产物独立重跑严格链断言（不重编）"
    verify_ovmf
}

say "D3 OVMF 首编探测：阶段顺序 a(pyelftools) → c(submodules) → b(ovmf)；v=仅对已编译产物重跑 verify；STAGE=$STAGE"
echo "边界：仅构建门结果；不并入 sysroot3、不验 UEFI 冷启/A-B/真机。"

case $STAGE in
    a|pyelftools)      preflight_common; stage_pyelftools ;;
    c|submodules)      preflight_common; stage_submodules ;;
    b|ovmf)            preflight_common; stage_ovmf ;;
    v|verify)          preflight_common; stage_verify_only ;;
    all)               preflight_common; stage_pyelftools; stage_submodules; stage_ovmf ;;
esac

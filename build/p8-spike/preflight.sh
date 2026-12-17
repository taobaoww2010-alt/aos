#!/bin/bash
# P8 S1/S2 spike 预检门（fail-closed）
#
# 用途：在真正花 3 天时间盒自编 CPython/NASM/iasl（S2 spike）之前，先确认
#   1) 构建机严格链环境齐备（pass3 sysroot + cross2 + distfiles）；
#   2) sources.lock 已钉入 S1 所需的每一棵新源码树且 SHA256 校验通过；
#   3) 磁盘空间够（LLVM 全量 15-20GB）。
# 任何一项不满足即非零退出——绝不允许"差不多就开跑"，绝不允许用宿主
# /opt/homebrew 的 iasl/python/gcc 冒充严格链产物。
#
# 本脚本只读，不下载、不编译、不改任何源码或 pin。
# 在 Linux 构建机执行：
#   AOS_GLIBC_LAB=/glibc-lab AOS_DISTFILES=~/aos-bootstrap/live-bootstrap/distfiles \
#     ./build/p8-spike/preflight.sh
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/../minimal-vm/common.sh"

LAB=${AOS_GLIBC_LAB:-/glibc-lab}
SYSROOT3=$LAB/sysroot3
CROSS=$LAB/cross2/bin
DISTFILES=${AOS_DISTFILES:-$HOME/aos-bootstrap/live-bootstrap/distfiles}
LOCK=${AOS_SOURCES_LOCK:-$SCRIPT_DIR/../strict-base/pins/sources.lock}
LOADER=$SYSROOT3/usr/lib/ld-linux-x86-64.so.2
MIN_FREE_GIB=${AOS_MIN_FREE_GIB:-25}

say() { printf '\n=== %s ===\n' "$*"; }
ok()  { printf '  ok    %s\n' "$*"; }
bad() { printf '  FAIL  %s\n' "$*" >&2; FAIL=1; }
FAIL=0

say "1/4 构建机严格链环境"
[ -x "$LOADER" ] || bad "pass3 loader 缺失: ${LOADER}（先跑 build-glibc-pass3.sh）" || true
[ -d "$CROSS" ]   || bad "cross2 工具链缺失: ${CROSS}" || true
command -v gcc >/dev/null 2>&1 || bad "宿主 gcc 缺失（仅用于 bootstrap，产物须落到 sysroot3）" || true
command -v python3 >/dev/null 2>&1 || bad "python3 缺失（校验脚本依赖）" || true
if [ "$FAIL" -eq 0 ]; then ok "pass3 sysroot / cross2 / gcc / python3 齐备"; fi

say "2/4 sources.lock 中 S1 新源码 pin 是否钉入"
# S1 必须新增的源码树；文件名前缀用于在 lock 中定位（版本由 pin 决定，不写死）。
# 来源类别 lab/distfiles/upstream 均可，但必须逐项有 sha256。
# 前缀必须与 s1-pin 报告 §2 pin 表的真实文件名对齐（大小写敏感），否则假 FAIL：
#   Python-3.11.18.tar.xz（大写 P）/ nasm-2.16.03.tar.xz / acpica-unix-*.tar.gz
#   pyelftools-0.33.tar.gz / zlib-1.4.tar.gz / elfutils-0.197.tar.bz2 / openssl-3.5.x.tar.gz
#   llvm-project-23.1.8.src.tar.xz / cmake-3.31.12.tar.gz（spike-A，见 p8-s1-pin-llvm-cmake 报告）
# 注意：iasl 是 ACPICA 项目产物，同一源码树，用 acpica 前缀定位，不单列 iasl。
required_prefixes="Python- nasm- acpica pyelftools zlib- elfutils- openssl- llvm-project- cmake-"
for pre in $required_prefixes; do
    hit=$(grep -iE "^[0-9a-f]{64}[[:space:]]+${pre}" "$LOCK" || true)
    if [ -n "$hit" ]; then
        ok "$pre → $(echo "$hit" | awk '{print $2}')"
    else
        bad "$pre 未钉入 sources.lock（先完成 S1 一手查证并写入真实 SHA256）"
    fi
done

say "3/4 distfiles 实存且 SHA256 与 pin 一致"
# 对 lock 中所有 required 前缀的条目，逐一核对 distfiles 中的实存与哈希。
while read -r sha file src; do
    case "$file" in
        Python-*|nasm-*|*acpica*|pyelftools-*|zlib-*|elfutils-*|openssl-*|llvm-project-*|cmake-*) ;;
        *) continue ;;
    esac
    p="$DISTFILES/$file"
    if [ ! -f "$p" ]; then
        bad "distfiles 缺文件: $p"
        continue
    fi
    actual=$(sha256 "$p")
    if [ "$actual" = "$sha" ]; then
        ok "$file sha256 一致 ($src)"
    else
        bad "$file sha256 不符: 期望 $sha 实际 $actual"
    fi
done < "$LOCK"

say "4/4 磁盘空间（LLVM Debug 全量 15-20GB）"
if [ -d "$LAB" ]; then
    # df -k 是 POSIX（GNU/BSD 都有），避免依赖 GNU 专有的 -BG。
    avail_kib=$(df -k "$LAB" | awk 'NR==2{print $4}')
    avail_gib=$(( avail_kib / 1024 / 1024 ))
    if [ "$avail_gib" -ge "$MIN_FREE_GIB" ]; then
        ok "可用空间 ${avail_gib}GiB ≥ ${MIN_FREE_GIB}GiB"
    else
        bad "可用空间 ${avail_gib}GiB < ${MIN_FREE_GIB}GiB，LLVM 全量构建会撑爆"
    fi
else
    bad "无法检测磁盘空间: ${LAB} 不存在"
fi

say "结论"
if [ "$FAIL" -ne 0 ]; then
    printf 'S2_SPIKE_READY=NO\n' >&2
    printf '所有 FAIL 项消除后再开跑 3 天时间盒 spike；不得以宿主件替代。\n' >&2
    exit 1
fi
printf 'S2_SPIKE_READY=YES\n'
printf '预检全过。下一步：用严格链 gcc 自编的最小 CPython/NASM/iasl 启动 S2。\n'

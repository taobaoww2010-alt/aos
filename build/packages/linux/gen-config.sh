#!/bin/sh
# 从 config.min 生成可复现的 .config（幂等）。
#
# 用法：gen-config.sh <内核源码目录>
#
# 步骤：
#   1) make defconfig       —— x86_64 可启动基线
#   2) merge_config.sh -m   —— 叠加 config.min（只合并，不立即求解）
#   3) make olddefconfig    —— 解析依赖，补全未显式声明的符号
#
# 重复执行结果一致：defconfig 每次重置基线，merge 与 olddefconfig 均为确定性的。
set -eu

if [ "$#" -ne 1 ]; then
    echo "用法: $0 <内核源码目录>" >&2
    exit 2
fi

SRC=$1
HERE=$(cd "$(dirname "$0")" && pwd)
FRAGMENT="$HERE/config.min"

[ -d "$SRC" ] || { echo "源码目录不存在: $SRC" >&2; exit 1; }
[ -f "$FRAGMENT" ] || { echo "缺少配置片段: $FRAGMENT" >&2; exit 1; }
[ -x "$SRC/scripts/kconfig/merge_config.sh" ] || {
    echo "未找到 $SRC/scripts/kconfig/merge_config.sh，源码树不完整" >&2
    exit 1
}

cd "$SRC"

echo "[1/3] make defconfig"
make -s defconfig

echo "[2/3] merge config.min"
# -m 只合并、不触发 make；冲突行会打印告警，最终以 olddefconfig 的依赖求解为准
scripts/kconfig/merge_config.sh -m .config "$FRAGMENT"

echo "[3/3] make olddefconfig"
make -s olddefconfig

echo "已生成 $SRC/.config（$(grep -c '^CONFIG_' .config) 个 CONFIG_ 行）"

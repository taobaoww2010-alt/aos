#!/bin/bash
# P8-S1 pin 落库（构建机执行；幂等 + fail-closed）
#
# 用途：把 PINS-TO-APPLY.md 里的 S1 新源码 pin 追加到 sources.lock。
#   - 单一真相源：pin 只写在 PINS-TO-APPLY.md，本脚本解析它，不另存一份拷贝，
#     避免脚本与文档两处哈希漂移。
#   - 幂等：已存在且哈希一致 → 跳过；不存在 → 追加；已存在但哈希不一致 → die，
#     绝不覆盖（防止把别人钉好的输入偷偷改掉）。
#   - 两阶段：先只读地把所有冲突/摄入件哈希校验完，全部通过才备份并追加，
#     杜绝"追加到一半才 die"造成半改的 lock。
#   - 若 distfiles 中已有摄入件，追加前逐字节校验 SHA256；未摄入则留待摄入时校验。
#
# 本机 macOS 不执行（无 distfiles/摄入件）；只做语法与 fail-closed 验证。
# 构建机执行：
#   AOS_DISTFILES="$HOME/aos-bootstrap/live-bootstrap/distfiles" \
#     ./build/p8-spike/apply-pins.sh
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/../minimal-vm/common.sh"

LOCK=${AOS_SOURCES_LOCK:-$SCRIPT_DIR/../strict-base/pins/sources.lock}
PINS_MD=${AOS_PINS_MD:-$SCRIPT_DIR/PINS-TO-APPLY.md}
DISTFILES=${AOS_DISTFILES:-$HOME/aos-bootstrap/live-bootstrap/distfiles}
VERIFY_DIST=${AOS_VERIFY_DIST:-1}

say() { printf '\n=== %s ===\n' "$*"; }
ok()  { printf '  ok    %s\n' "$*"; }

[ -f "$LOCK" ]    || die "sources.lock 不存在: $LOCK"
[ -f "$PINS_MD" ] || die "pin 备料文件不存在: $PINS_MD"

say "1/3 从 PINS-TO-APPLY.md 解析 pin（单一真相源）"
PINS=$(python3 - "$PINS_MD" <<'PY'
import sys, re
path = sys.argv[1]
lines = open(path, encoding='utf-8').read().splitlines()
inblock = False
out = []
pat = re.compile(r'^([0-9a-f]{64})\s+(\S+)\s+(lab|distfiles|upstream)\s*$')
for ln in lines:
    if ln.strip().startswith('```'):
        inblock = not inblock
        continue
    if inblock:
        m = pat.match(ln)
        if m:
            out.append('\t'.join(m.groups()))
if not out:
    raise SystemExit('ERROR: PINS-TO-APPLY.md 未解析到任何 pin 行（格式被改坏？）')
print('\n'.join(out))
PY
)
pin_count=$(printf '%s\n' "$PINS" | wc -l | tr -d ' ')
# S1 共 9 类，但 openssl 有两版并存 → 10 行。数量不符即视为备料被改坏，fail-closed。
[ "$pin_count" -eq 10 ] || die "期望 10 条 pin（9 类 + openssl 两版），实际解析到 ${pin_count} 条——停止，人工核查 PINS-TO-APPLY.md"
ok "解析到 $pin_count 条 pin"

say "2/3 只读预检：冲突检测 + 摄入件哈希（不改 lock）"
declare -a TO_APPEND
while IFS=$'\t' read -r sha file src; do
    [ -n "$file" ] || continue
    # 精确匹配文件名（转义正则元字符），避免 nasm- 前缀误命中其它行。
    pattern=$(printf '%s' "$file" | sed 's/[.[\*^$()+?{}|]/\\&/g')
    existing=$(grep -E "^[0-9a-f]{64}[[:space:]]+${pattern}[[:space:]]" "$LOCK" || true)
    if [ -n "$existing" ]; then
        existing_sha=$(printf '%s\n' "$existing" | awk 'NR==1{print $1}')
        if [ "$existing_sha" = "$sha" ]; then
            ok "已钉且一致: $file"
            continue
        fi
        die "冲突: ${file} 已钉为 ${existing_sha}，与备料 ${sha} 不符——不覆盖，人工核查"
    fi
    # 缺项：若摄入件已在 distfiles，先逐字节校验再列入追加清单。
    if [ "$VERIFY_DIST" = "1" ] && [ -f "$DISTFILES/$file" ]; then
        verify_sha256 "$sha" "$DISTFILES/$file" || die "$file 摄入件哈希不符，拒绝落库"
        ok "摄入件哈希一致: $file"
    fi
    TO_APPEND+=("$sha  $file  $src")
done <<EOF
$PINS
EOF

say "3/3 备份并追加（仅当有缺项）"
if [ "${#TO_APPEND[@]}" -eq 0 ]; then
    ok "幂等：无新增，sources.lock 未改动"
    exit 0
fi
BACKUP="${LOCK}.bak.$(date +%Y%m%d%H%M%S)"
cp "$LOCK" "$BACKUP"
ok "已备份 lock → $BACKUP"
for line in "${TO_APPEND[@]}"; do
    printf '%s\n' "$line" >> "$LOCK"
    ok "追加: $line"
done
say "完成"
printf 'PIN_APPLY_OK\n'
printf '新增 %d 条；备份：%s\n' "${#TO_APPEND[@]}" "$BACKUP"
printf '下一步：摄入这 %d 个 tarball 到 distfiles，然后跑 preflight.sh。\n' "${#TO_APPEND[@]}"

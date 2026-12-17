#!/bin/bash
# P8-S1 源码摄入（构建机执行；下载 + 逐字节 SHA256 校验；fail-closed）
#
# 用途：把 PINS-TO-APPLY.md 里钉的 10 个 tarball 下载到 distfiles 并校验。
#   - 单一真相源：pin（SHA256/文件名）与 URL 都只写在 PINS-TO-APPLY.md，
#     本脚本解析它，不另存拷贝，避免哈希/URL 漂移。
#   - 稳定 URL：用 release 原始 URL（不用跟随重定向后的 release-assets 临时签名 URL）。
#   - fail-closed：任何一项下载失败/哈希不符 → 停，不把坏文件当摄入件。
#   - 幂等：distfiles 里已存在且哈希一致 → 跳过下载。
#   - 断点：下载到 .part，成功后原子 mv 到目标名；重跑自动续（curl -C -）。
#
# 本机 macOS 不执行（纪律：宿主件不冒充严格链），仅做语法与 fail-closed 验证。
# 构建机执行：
#   AOS_DISTFILES="$HOME/aos-bootstrap/live-bootstrap/distfiles" \
#     ./build/p8-spike/fetch-sources.sh
#   AOS_DISTFILES=... ./build/p8-spike/fetch-sources.sh --verify-only   # 只校验不下载
set -euo pipefail

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/../minimal-vm/common.sh"

PINS_MD=${AOS_PINS_MD:-$SCRIPT_DIR/PINS-TO-APPLY.md}
DISTFILES=${AOS_DISTFILES:-$HOME/aos-bootstrap/live-bootstrap/distfiles}
RETRIES=${AOS_FETCH_RETRIES:-3}

say() { printf '\n=== %s ===\n' "$*"; }
ok()  { printf '  ok    %s\n' "$*"; }
bad() { printf '  FAIL  %s\n' "$*" >&2; FAIL=1; }

VERIFY_ONLY=0
case ${1:-} in
    --verify-only) VERIFY_ONLY=1 ;;
    '') ;;
    *) die "usage: $0 [--verify-only]" ;;
esac

[ -f "$PINS_MD" ] || die "pin 备料文件不存在: $PINS_MD"
mkdir -p "$DISTFILES"

say "1/2 解析 pin 表 + URL 表（单一真相源：PINS-TO-APPLY.md）"
# 输出 TSV: sha<TAB>file<TAB>url；缺 URL 的 pin 直接 fail-closed（拒绝"同构猜测"）。
TABLE=$(python3 - "$PINS_MD" <<'PY'
import sys, re
path = sys.argv[1]
text = open(path, encoding='utf-8').read()
lines = text.splitlines()

# 1) pin 块：`sha  file  src`（fenced code block 内）
inblock = False
pins = {}
pin_pat = re.compile(r'^([0-9a-f]{64})\s+(\S+)\s+(lab|distfiles|upstream)\s*$')
for ln in lines:
    if ln.strip().startswith('```'):
        inblock = not inblock
        continue
    if inblock:
        m = pin_pat.match(ln)
        if m:
            pins[m.group(2)] = m.group(1)

# 2) URL 行：`- <显示名>: <url>`；从 url 末段取文件名做键（避免依赖显示名）。
urls = {}
url_pat = re.compile(r'^\s*-\s+[^:]+:\s+(https?://\S+)')
for ln in lines:
    m = url_pat.match(ln)
    if m:
        u = m.group(1)
        urls[u.rstrip('/').split('/')[-1]] = u

if len(pins) != 10:
    raise SystemExit(f'ERROR: 期望 10 条 pin，解析到 {len(pins)} 条——停止')

missing = [f for f in pins if f not in urls]
if missing:
    raise SystemExit('ERROR: 下列 pin 在 URL 表中没有精确 URL，拒绝同构猜测：\n  ' + '\n  '.join(missing))

for f, sha in sorted(pins.items()):
    print(f'{sha}\t{f}\t{urls[f]}')
PY
)
row_count=$(printf '%s\n' "$TABLE" | wc -l | tr -d ' ')
[ "$row_count" -eq 10 ] || die "TSV 行数异常: $row_count"
ok "$row_count 条 pin 均有精确 URL（无同构猜测）"

FAIL=0
say "2/2 ${VERIFY_ONLY:+仅校验}${VERIFY_ONLY:+（--verify-only）}${VERIFY_ONLY:-下载并校验}"
while IFS=$'\t' read -r sha file url; do
    [ -n "$file" ] || continue
    target="$DISTFILES/$file"
    if [ -f "$target" ]; then
        actual=$(sha256 "$target")
        if [ "$actual" = "$sha" ]; then
            ok "已摄入且哈希一致: $file"
            continue
        fi
        # 已存在但哈希不符：不静默覆盖，停（可能是被污染/版本错）。
        bad "distfiles 已有 ${file} 但哈希不符（期望 ${sha} 实际 ${actual}）——不覆盖，人工核查"
        continue
    fi
    if [ "$VERIFY_ONLY" -eq 1 ]; then
        bad "缺失（--verify-only 不下载）: $file"
        continue
    fi
    part="$target.part"
    got=0
    attempt=1
    while [ "$attempt" -le "$RETRIES" ]; do
        # -C - 断点续传：若 .part 已存在则从断点继续；-f 硬失败（不把 404 页面存成文件）。
        if curl -fL --retry 0 -C - -o "$part" "$url" > "$DISTFILES/$file.fetch.log" 2>&1; then
            got=1
            break
        fi
        printf '  retry %d/%d: %s\n' "$attempt" "$RETRIES" "$file" >&2
        attempt=$((attempt + 1))
    done
    if [ "$got" -ne 1 ]; then
        tail -5 "$DISTFILES/$file.fetch.log" >&2 || true
        bad "下载失败（$RETRIES 次）: $file  ←  $url"
        continue
    fi
    actual=$(sha256 "$part")
    if [ "$actual" != "$sha" ]; then
        bad "下载件哈希不符: ${file}（期望 ${sha} 实际 ${actual}）——保留 .part 供排查，不发布为摄入件"
        continue
    fi
    mv -f "$part" "$target"
    rm -f "$DISTFILES/$file.fetch.log"
    ok "下载并校验通过: $file"
done <<EOF
$TABLE
EOF

say "结论"
if [ "$FAIL" -ne 0 ]; then
    printf 'FETCH_SOURCES=NO\n' >&2
    exit 1
fi
printf 'FETCH_SOURCES=YES\n'
printf '10 个 tarball 全部在 distfiles 且哈希一致。下一步：apply-pins.sh → preflight.sh。\n'

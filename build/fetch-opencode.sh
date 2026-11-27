#!/bin/bash
# 下载并校验镜像内置的 OpenCode 运行时
#
# 用法：
#   ./build/fetch-opencode.sh            # 下载/复用缓存
#   SKIP_OPENCODE_FETCH=1 ...            # 由调用方跳过
#
# 产物：build/opencode/opencode（Linux x64 独立二进制）

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
LOCK="$ROOT/os/vendor/opencode.lock"
OUT="$ROOT/build/opencode/opencode"

[[ -f $LOCK ]] || { echo "缺少 $LOCK" >&2; exit 1; }

VERSION=$(sed -n 's/^VERSION=//p' "$LOCK")
PACKAGE=$(sed -n 's/^PACKAGE=//p' "$LOCK")
SHA256=$(sed -n 's/^SHA256=//p' "$LOCK")
[[ -n $VERSION && -n $PACKAGE && -n $SHA256 ]] || {
  echo "锁文件缺字段：$LOCK" >&2
  exit 1
}

if [[ -x $OUT ]]; then
  echo "复用已下载的 opencode：$($OUT --version 2>/dev/null || echo "$OUT")"
  exit 0
fi

URL="https://registry.npmjs.org/$PACKAGE/-/$PACKAGE-$VERSION.tgz"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

echo "下载 opencode $VERSION：$URL"
curl -fsSL --retry 3 --retry-delay 2 -o "$TMP/opencode.tgz" "$URL"
ACTUAL=$(sha256sum "$TMP/opencode.tgz" | awk '{print $1}')
if [[ $ACTUAL != "$SHA256" ]]; then
  echo "sha256 不匹配：期望 $SHA256，实际 $ACTUAL" >&2
  exit 1
fi

tar -xzf "$TMP/opencode.tgz" -C "$TMP"
mkdir -p "$(dirname "$OUT")"
install -m 0755 "$TMP/package/bin/opencode" "$OUT"
echo "已安装：$OUT（$($OUT --version)）"

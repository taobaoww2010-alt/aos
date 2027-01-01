#!/usr/bin/env bash
# gen-cap-bundle.sh — 打包一个 G6 能力包（cap bundle → inbox tar）
# 用法：bash gen-cap-bundle.sh --name NAME --version V --kind KIND \
#         [--detail D] [--bin PATH] [--exec-prefix P] [--extra FILE]... --out OUT.tar [--workdir DIR]
# 产物布局：cap.json + CAPS.sha256 + （bin/ 等任意只读文件）；tar 为 ustar 无符号链接。
set -euo pipefail
NAME="" VER="" KIND="exec" DETAIL="" BIN="" EPREFIX="" OUT="" WORK=""
EXTRAS=()
while [ $# -gt 0 ]; do
  case "$1" in
    --name) NAME=$2; shift 2;;
    --version) VER=$2; shift 2;;
    --kind) KIND=$2; shift 2;;
    --detail) DETAIL=$2; shift 2;;
    --bin) BIN=$2; shift 2;;
    --exec-prefix) EPREFIX=$2; shift 2;;
    --extra) EXTRAS+=("$2"); shift 2;;
    --out) OUT=$2; shift 2;;
    --workdir) WORK=$2; shift 2;;
    *) echo "GEN_CAP_BUNDLE_FAIL: 未知参数 $1" >&2; exit 1;;
  esac
done
die(){ echo "GEN_CAP_BUNDLE_FAIL: $*" >&2; exit 1; }
[ -n "$NAME" ] && [ -n "$VER" ] && [ -n "$OUT" ] || die "缺 --name/--version/--out"
W=${WORK:-$(mktemp -d /tmp/cap-bundle.XXXXXX)}
rm -rf "$W/stage"; mkdir -p "$W/stage"
SHASUM=$(command -v sha256sum || command -v shasum) || die "缺 sha256sum/shasum"
# cap.json（单行 JSON，与 aos-creg/aos-caps 解析器一致）
JSON="{\"name\":\"$NAME\",\"kind\":\"$KIND\",\"version\":\"$VER\",\"detail\":\"$DETAIL\""
if [ -n "$BIN" ]; then [ -e "$BIN" ] || die "bin 不存在: $BIN"; JSON="$JSON,\"bin\":\"bin/$(basename "$BIN")\""; fi
if [ -n "$EPREFIX" ]; then JSON="$JSON,\"exec_prefix\":\"$EPREFIX\""; fi
JSON="$JSON}"
printf '%s\n' "$JSON" > "$W/stage/cap.json"
# 产物
if [ -n "$BIN" ]; then
  mkdir -p "$W/stage/bin"
  cp "$BIN" "$W/stage/bin/$(basename "$BIN")"
  chmod 755 "$W/stage/bin/$(basename "$BIN")"
fi
for f in "${EXTRAS[@]:-}"; do
  [ -n "$f" ] || continue
  [ -e "$f" ] || die "extra 不存在: $f"
  mkdir -p "$W/stage/$(dirname "$f")"
  cp "$f" "$W/stage/$f"
done
# CAPS.sha256（覆盖 stage 内除自身外全部常规文件，双向校验）
( cd "$W/stage" && find . -type f ! -name CAPS.sha256 | sed 's|^\./||' | LC_ALL=C sort | while read -r f; do
    printf '%s  %s\n' "$("$SHASUM" "$W/stage/$f" | awk '{print $1}')" "$f"
  done ) > "$W/stage/CAPS.sha256"
[ -s "$W/stage/CAPS.sha256" ] || die "CAPS.sha256 为空"
# 打 tar（固定成员顺序：cap.json CAPS.sha256 其余；不打包符号链接）
TARFMT=""
if tar --help 2>/dev/null | grep -q 'format'; then TARFMT="--format=ustar"; fi
MEMBERS="cap.json CAPS.sha256"
[ -d "$W/stage/bin" ] && MEMBERS="$MEMBERS bin"
( cd "$W/stage" && tar $TARFMT -cf "$OUT" $MEMBERS )
for f in "${EXTRAS[@]:-}"; do [ -n "$f" ] || continue; ( cd "$W/stage" && tar $TARFMT -rf "$OUT" "$f" ); done
echo "GEN_CAP_BUNDLE_OK out=$OUT bytes=$(stat -c%s "$OUT" 2>/dev/null || stat -f%z "$OUT")"

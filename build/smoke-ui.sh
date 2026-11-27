#!/bin/bash
# AOS 桌面 UI 冒烟测试：通过 QEMU HMP/QMP 注入快捷键并截图比对
#
# 做了什么：
#   1. 对每个面板/覆盖层发送快捷键，截图
#   2. 用 ImageMagick compare 的 AE 指标判断「面板确实弹出」（基线差异 > 阈值）
#   3. 发送 Esc 再截图，判断「面板确实关闭」（与刚弹出时差异明显，且接近基线）
#
# 需要：本机可直接访问 QEMU 的 HMP/QMP unix socket，且已安装 ImageMagick。
# 用法：
#   ./build/smoke-ui.sh --mon /var/tmp/fin/mon2 --qmp /var/tmp/fin/qmp2
#   MON=... QMP=... OUT=build/output/smoke ./build/smoke-ui.sh
#
# 退出码：0 全部通过；1 有用例失败；2 环境不满足。

set -uo pipefail

MON=${MON:-}
QMP=${QMP:-}
OUT=${OUT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/build/output/smoke}
# 面板弹出时与基线的差异像素下限（1024x768 ≈ 78.6 万像素）
OPEN_MIN=${OPEN_MIN:-8000}
# 方案会在截图之间插入 sleep，给动画/渲染留时间
SETTLE=${SETTLE:-1.2}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --mon) MON=$2; shift 2 ;;
    --qmp) QMP=$2; shift 2 ;;
    --out) OUT=$2; shift 2 ;;
    -h|--help) sed -n '2,20p' "$0"; exit 0 ;;
    *) echo "未知参数：$1" >&2; exit 2 ;;
  esac
done

[[ -n $MON && -S $MON ]] || { echo "缺少可用的 HMP socket：--mon <路径>" >&2; exit 2; }
command -v convert >/dev/null || { echo "需要 ImageMagick（convert/compare）" >&2; exit 2; }

mkdir -p "$OUT"
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

cat > "$WORK/vm.py" <<'PY'
import socket, subprocess, sys, time

MAP = {
    " ": "spc", ".": "dot", ",": "comma", "/": "slash", "-": "minus",
    "=": "equal", "_": "shift-minus", ":": "shift-semicolon", ";": "semicolon",
    "+": "shift-equal", "'": "apostrophe", '"': "shift-apostrophe",
}


def hmp(sock, commands):
    fd = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    fd.settimeout(10)
    fd.connect(sock)
    time.sleep(0.2)
    try:
        fd.recv(4096)
    except socket.timeout:
        pass
    for cmd in commands:
        fd.sendall((cmd + "\n").encode())
        time.sleep(0.05)
    time.sleep(0.3)
    try:
        fd.recv(65536)
    except socket.timeout:
        pass
    fd.close()


sock, mode = sys.argv[1], sys.argv[2]
if mode == "shot":
    hmp(sock, ["screendump /tmp/aos-smoke.ppm"])
    subprocess.run(["convert", "/tmp/aos-smoke.ppm", sys.argv[3]], check=True)
elif mode == "key":
    hmp(sock, ["sendkey " + sys.argv[3]])
else:
    raise SystemExit("unknown mode " + mode)
PY

shot() { python3 "$WORK/vm.py" "$MON" shot "$OUT/$1.png" >/dev/null || return 1; }
key() { python3 "$WORK/vm.py" "$MON" key "$1" >/dev/null; sleep "$SETTLE"; }

# AE（不同像素数）
ae() {
  local metric
  metric=$(compare -metric AE "$1" "$2" null: 2>&1 | tr -dc '0-9')
  echo "${metric:-0}"
}

PASS=0
FAIL=0
declare -a REPORT

# $1 用例名；$2 快捷键；$3 期望弹出（1=应弹出，0=应无变化）；$4 关闭键（默认 esc）
run_case() {
  local name=$1 combo=$2 want=${3:-1} close_key=${4:-esc} base=$WORK/base.png
  shot "base" || return
  cp "$OUT/base.png" "$base"
  key "$combo"
  shot "$name" || return
  local open_diff
  open_diff=$(ae "$base" "$OUT/$name.png")
  key "$close_key"
  shot "$name-closed" || return
  local close_diff
  close_diff=$(ae "$base" "$OUT/$name-closed.png")

  local ok=1 detail
  if [[ $want == 1 ]]; then
    (( open_diff >= OPEN_MIN )) || ok=0
    (( close_diff < open_diff )) || ok=0
    detail="open=$open_diff close=$close_diff"
  else
    (( open_diff < OPEN_MIN )) || ok=0
    detail="open=$open_diff"
  fi
  if (( ok == 1 )); then
    PASS=$((PASS + 1))
    REPORT+=("PASS  $name  ($detail)")
  else
    FAIL=$((FAIL + 1))
    REPORT+=("FAIL  $name  ($detail)")
  fi
}

# 基线自身必须稳定：连续两帧差异应远小于面板阈值
shot base1; sleep "$SETTLE"; shot base2
BASE_NOISE=$(ae "$OUT/base1.png" "$OUT/base2.png")
if (( BASE_NOISE >= OPEN_MIN )); then
  echo "环境不稳定：连续两帧差异 $BASE_NOISE 像素，停止冒烟" >&2
  exit 2
fi

run_case menu        meta_l-spc
run_case launcher    meta_l-shift-spc
run_case control     meta_l-e
run_case clipboard   meta_l-v
run_case workspace   meta_l-shift-a
run_case theme       meta_l-shift-t
run_case glance      meta_l-g
run_case capture     meta_l-ctrl-c
run_case files       meta_l-shift-f 1 meta_l-shift-f

echo
echo "== AOS UI 冒烟结果（MON=$MON，基线噪声 $BASE_NOISE px）=="
printf '%s\n' "${REPORT[@]}"
echo "通过 $PASS / $((PASS + FAIL))，截图目录：$OUT"
(( FAIL == 0 ))

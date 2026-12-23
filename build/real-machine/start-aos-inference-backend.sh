#!/usr/bin/env bash
# AOS 推理桥接服务启停脚本（监听 0.0.0.0:4096，转发到 OpenAI 兼容后端）
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BRIDGE_PY="${AOS_BRIDGE_PY:-$SCRIPT_DIR/aos-opencode-bridge.py}"

AOS_BRIDGE_HOST="${AOS_BRIDGE_HOST:-0.0.0.0}"
AOS_BRIDGE_PORT="${AOS_BRIDGE_PORT:-4096}"
OPENAI_BASE_URL="${OPENAI_BASE_URL:-http://127.0.0.1:11434/v1}"
MODEL="${MODEL:-deepseek-coder:6.7b}"
OPENAI_API_KEY="${OPENAI_API_KEY:-}"
PROVIDER_ID="${PROVIDER_ID:-ollama}"
MAX_TOKENS="${MAX_TOKENS:-512}"
OPENAI_TIMEOUT="${OPENAI_TIMEOUT:-300}"

PID_FILE="${AOS_BRIDGE_PID_FILE:-/tmp/aos-opencode-bridge.pid}"
LOG_FILE="${AOS_BRIDGE_LOG_FILE:-/tmp/aos-opencode-bridge.log}"
BASE_URL="http://127.0.0.1:${AOS_BRIDGE_PORT}"

export AOS_BRIDGE_HOST AOS_BRIDGE_PORT OPENAI_BASE_URL MODEL OPENAI_API_KEY PROVIDER_ID MAX_TOKENS OPENAI_TIMEOUT

is_running() {
  if [[ -f "$PID_FILE" ]]; then
    local pid
    pid="$(cat "$PID_FILE" 2>/dev/null || true)"
    if [[ -n "$pid" ]] && kill -0 "$pid" 2>/dev/null; then
      return 0
    fi
  fi
  return 1
}

do_start() {
  if is_running; then
    echo "桥接服务已在运行 (pid=$(cat "$PID_FILE"))"
    return 0
  fi
  if [[ ! -f "$BRIDGE_PY" ]]; then
    echo "缺少 $BRIDGE_PY" >&2
    return 1
  fi
  nohup python3 "$BRIDGE_PY" >>"$LOG_FILE" 2>&1 &
  echo $! >"$PID_FILE"
  local i
  for i in $(seq 1 30); do
    if curl -fsS --max-time 1 "$BASE_URL/global/health" >/dev/null 2>&1; then
      echo "桥接服务已启动: $BASE_URL (pid=$(cat "$PID_FILE"), backend=$OPENAI_BASE_URL, model=$MODEL)"
      echo "日志: $LOG_FILE"
      return 0
    fi
    sleep 0.2
  done
  echo "启动失败，请查看 $LOG_FILE" >&2
  return 1
}

do_stop() {
  if ! is_running; then
    echo "桥接服务未运行"
    rm -f "$PID_FILE"
    return 0
  fi
  local pid
  pid="$(cat "$PID_FILE")"
  kill "$pid" 2>/dev/null || true
  local i
  for i in $(seq 1 25); do
    if ! kill -0 "$pid" 2>/dev/null; then
      break
    fi
    sleep 0.2
  done
  if kill -0 "$pid" 2>/dev/null; then
    kill -9 "$pid" 2>/dev/null || true
  fi
  rm -f "$PID_FILE"
  echo "桥接服务已停止 (pid=$pid)"
}

do_status() {
  if is_running; then
    echo "RUNNING pid=$(cat "$PID_FILE") url=$BASE_URL backend=$OPENAI_BASE_URL model=$MODEL"
    curl -fsS --max-time 2 "$BASE_URL/global/health" && echo
  else
    echo "STOPPED"
  fi
}

do_check() {
  local ok=0
  echo "== 自检 =="
  command -v python3 >/dev/null || { echo "FAIL python3 缺失"; return 1; }
  echo "OK   python3=$(python3 --version)"
  [[ -f "$BRIDGE_PY" ]] || { echo "FAIL $BRIDGE_PY 缺失"; return 1; }
  echo "OK   bridge=$BRIDGE_PY"
  if curl -fsS --max-time 3 "${OPENAI_BASE_URL}/models" >/dev/null 2>&1; then
    echo "OK   backend=${OPENAI_BASE_URL}/models (model=$MODEL)"
  else
    echo "FAIL backend=${OPENAI_BASE_URL}/models 不可达（推理时将推 session.error）"
    ok=1
  fi
  if ! is_running; then
    echo "FAIL 桥接服务未运行（请先执行 $0 start）"
    return 1
  fi
  local health
  health="$(curl -fsS --max-time 3 "$BASE_URL/global/health")" || { echo "FAIL /global/health"; return 1; }
  echo "OK   /global/health $health"
  echo "OK   /config $(curl -fsS --max-time 3 "$BASE_URL/config")"
  local sid
  sid="$(curl -fsS --max-time 3 -X POST -H 'Content-Type: application/json' -d '{}' "$BASE_URL/session" | python3 -c 'import json,sys;print(json.load(sys.stdin)["id"])')"
  echo "OK   POST /session -> $sid"
  curl -fsS --max-time 3 "$BASE_URL/session/$sid" >/dev/null && echo "OK   GET /session/$sid"
  local first_event
  first_event="$(curl -sS --max-time 2 "$BASE_URL/event" 2>/dev/null | head -n 1 || true)"
  echo "$first_event" | grep -q 'server.connected' || { echo "FAIL GET /event 未收到 server.connected"; return 1; }
  echo "OK   GET /event $first_event"
  echo "== 自检完成 =="
  return "$ok"
}

case "${1:-}" in
  start) do_start ;;
  stop) do_stop ;;
  restart) do_stop; do_start ;;
  status) do_status ;;
  --check|check) do_check ;;
  *)
    echo "用法: $0 {start|stop|restart|status|--check}" >&2
    echo "环境变量: AOS_BRIDGE_HOST(默认 0.0.0.0) AOS_BRIDGE_PORT(默认 4096) OPENAI_BASE_URL MODEL OPENAI_API_KEY PROVIDER_ID" >&2
    exit 2
    ;;
esac

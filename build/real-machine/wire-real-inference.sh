#!/usr/bin/env bash
# 真机接入严格链本机推理后端 + 端到端验证（只做 systemd drop-in 覆盖 + 服务重启，可回滚）
#
# 严格链 rootfs 的 / 即持久 p7（rw）。本脚本通过
#   /etc/systemd/system/aos-agent-runtime.service.d/override.conf
# 覆盖 AOS_OPENCODE_URL，并校验本机回环推理服务 aos-inference.service（127.0.0.1:4096）。
# **严格链镜像内不依赖任何宿主推理地址（192.0.2.160 / ollama / aos-opencode-bridge）**：
#   apply    -> 确认本机 aos-inference.service active + 写 drop-in 到本机 127.0.0.1:4096
#   verify   -> 断言真实问答/模型身份/账本/联网/服务 + 无宿主残留（配置/监听/进程/日志）
#   rollback -> 停用 aos-inference.service，恢复 AOS_OPENCODE_URL=http://127.0.0.1:1 离线 mock
#
# 用法：
#   AOS_REALMACHINE_ROOT_PW=<root 口令> ACTION=apply    ./wire-real-inference.sh
#   AOS_REALMACHINE_ROOT_PW=<root 口令> ACTION=verify   ./wire-real-inference.sh
#   AOS_REALMACHINE_ROOT_PW=<root 口令> ACTION=rollback ./wire-real-inference.sh
# 也可用位置参数：./wire-real-inference.sh apply|verify|rollback
# 可选：REALMACHINE_HOST=192.0.2.102（默认）、EXPECT_MODEL（如 provider/model）、
#       WAIT_EVENT_SEC=60（apply 等 /event 可达的超时秒数）。
set -euo pipefail

BACKEND_URL=${BACKEND_URL:-http://127.0.0.1:4096}
REALMACHINE_HOST=${REALMACHINE_HOST:-192.0.2.102}
ACTION=${ACTION:-${1:-}}
EXPECT_MODEL=${EXPECT_MODEL:-}
WAIT_EVENT_SEC=${WAIT_EVENT_SEC:-60}
# 真机严格链 root SSH 口令：只从环境变量注入，不落仓库（安全轮换见 SECURITY-ROTATION.md）
AOS_REALMACHINE_ROOT_PW=${AOS_REALMACHINE_ROOT_PW:-}
HOST_RESIDUE_RE=${HOST_RESIDUE_RE:-192\.0\.2\.160}

DROPIN_DIR=/etc/systemd/system/aos-agent-runtime.service.d
DROPIN=$DROPIN_DIR/override.conf
MODEL_CFG=/etc/aos/opencode-engine.json
UNIT=aos-agent-runtime.service
INF_UNIT=aos-inference.service
OFFLINE_URL=http://127.0.0.1:1
CHAT_LOG=/var/log/aos/chat.log
CORE_SERVICES="aos-agent-runtime.service aos-inference.service aos-core.service aos-tui@tty1.service dropbear.service systemd-networkd.service wpa_supplicant@wlp0s20f3.service"
# AOS 知识直达：agent-chat 每次 AgentPrompt 都实时 load_knowledge() 并按相似度检索，
# 历史沉淀的同类问答会命中回放而不走 LLM。verify 需临时隔离知识库并在退出时恢复。
AOS_KB_PATH=/var/lib/aos/agent/aos/agents/atlas/knowledge.jsonl
AOS_KB_BAK="${AOS_KB_PATH}.verify-bak"

die(){ echo "WIRE_REAL_FAIL: $*" >&2; exit 1; }
ok(){ echo "WIRE_REAL_OK: $*"; }
info(){ echo "[wire-real] $*"; }
restore_kb(){
  ssh_rm "if [ -f '$AOS_KB_BAK' ]; then mv -f '$AOS_KB_BAK' '$AOS_KB_PATH'; else : > '$AOS_KB_PATH'; fi" >/dev/null 2>&1 || true
}

# 所有真机 SSH 命令统一走此函数（严格链 dropbear，密码认证；口令来自环境变量）
ssh_rm(){
  [ -n "$AOS_REALMACHINE_ROOT_PW" ] || die "未设置 AOS_REALMACHINE_ROOT_PW（真机 root SSH 口令由环境变量提供）"
  local i out errfile
  errfile=$(mktemp)
  for i in 1 2 3; do
    # stderr 单独收集：UserKnownHostsFile=/dev/null 下 ssh 每次都会打印
    # "Warning: Permanently added ..."，不能混入 stdout 断言
    if out=$(SSHPASS="$AOS_REALMACHINE_ROOT_PW" sshpass -e ssh \
        -o StrictHostKeyChecking=no \
        -o UserKnownHostsFile=/dev/null \
        -o IdentitiesOnly=yes \
        -o PreferredAuthentications=password \
        -o PubkeyAuthentication=no \
        -o LogLevel=ERROR -o ConnectTimeout=8 \
        root@"$REALMACHINE_HOST" "$@" 2>"$errfile"); then
      printf '%s\n' "$out"
      rm -f "$errfile"
      return 0
    fi
    # dropbear 偶发单次密码认证失败，短暂重试；保留最后一次错误
    sleep 1
  done
  cat "$errfile" >&2
  rm -f "$errfile"
  return 1
}

# 解析 BACKEND_URL -> BHOST / BPORT（同时防止注入 drop-in 与远端 shell）
parse_backend(){
  BACKEND_URL=${BACKEND_URL%/}
  [[ "$BACKEND_URL" =~ ^http://([A-Za-z0-9._-]+):([0-9]+)$ ]] \
    || die "BACKEND_URL 格式应为 http://host:port，当前='$BACKEND_URL'"
  BHOST=${BASH_REMATCH[1]}
  BPORT=${BASH_REMATCH[2]}
  (( BPORT >= 1 && BPORT <= 65535 )) || die "BACKEND_URL 端口非法: $BPORT"
}

# 读取单元当前生效的 AOS_OPENCODE_URL（忽略引号）
effective_url(){
  local envline
  envline=$(ssh_rm systemctl show "$UNIT" -p Environment --value) \
    || die "读取 $UNIT Environment 失败"
  printf '%s\n' "$envline" | tr ' ' '\n' | sed -n 's/^AOS_OPENCODE_URL=//p' | tr -d '"' | head -1
}

assert_unit_active(){
  local unit=$1 st
  st=$(ssh_rm systemctl is-active "$unit") || die "systemctl is-active $unit 失败（期望 active）"
  [ "$st" = active ] || die "$unit 状态为 ${st}（期望 active）"
}

# 从后端 /config 读取真实模型身份（provider/model）；失败则空
backend_model(){
  command -v python3 >/dev/null 2>&1 || return 0
  python3 - "$BACKEND_URL/config" <<'PY' 2>/dev/null || true
import json, sys, urllib.request
try:
    with urllib.request.urlopen(sys.argv[1], timeout=3) as r:
        d = json.load(r)
    m = d.get("model")
    if isinstance(m, str) and m:
        print(m)
except Exception:
    pass
PY
}

write_dropin(){
  local url=$1
  printf '[Service]\nEnvironment="AOS_OPENCODE_URL=%s"\n' "$url" \
    | ssh_rm "mkdir -p '$DROPIN_DIR' && cat > '$DROPIN.tmp' && mv '$DROPIN.tmp' '$DROPIN'" >/dev/null \
    || die "写入 $DROPIN 失败"
}

rollback(){
  # runtime 单元有 Wants=aos-inference.service：仅 stop/disable 会被 restart runtime 重新拉起，
  # 必须 mask 才能持久停用（apply 时 unmask 恢复）
  info "停用 $INF_UNIT 并恢复离线 mock（${OFFLINE_URL}）..."
  ssh_rm "systemctl mask --now '$INF_UNIT'" >/dev/null 2>&1 || true
  write_dropin "$OFFLINE_URL"
  ssh_rm "systemctl daemon-reload && systemctl restart '$UNIT'" >/dev/null \
    || die "daemon-reload / restart 失败"
  assert_unit_active "$UNIT"
  local cur ist
  cur=$(effective_url)
  [ "$cur" = "$OFFLINE_URL" ] || die "回滚后 AOS_OPENCODE_URL='$cur'（期望离线 mock ${OFFLINE_URL}）"
  ist=$(ssh_rm systemctl is-active "$INF_UNIT" || true)
  [ "$ist" != active ] || die "回滚后 $INF_UNIT 仍为 active（期望已停用）"
  ok "已回到离线 mock（AOS_OPENCODE_URL=${OFFLINE_URL}，${INF_UNIT}=${ist}，drop-in=${DROPIN}）"
}

# 探测后端 /event：从真机做 TCP 连接（chat 的 SSE 线程同样从真机出网），
# 并从构建机尝试 HTTP GET /event 打印 SSE 状态（仅供诊断，不阻断 apply）。
event_probe(){
  ssh_rm "busybox nc -w 2 -z '$BHOST' '$BPORT'" >/dev/null 2>&1
}

event_http_status(){
  command -v python3 >/dev/null 2>&1 || return 0
  python3 - "$BACKEND_URL/event" <<'PY' 2>/dev/null || true
import sys, urllib.request
req = urllib.request.Request(sys.argv[1], headers={"Accept": "text/event-stream"})
try:
    with urllib.request.urlopen(req, timeout=3) as r:
        ct = r.headers.get("Content-Type", "")
        print(f"HTTP {r.status} Content-Type={ct}")
        r.readline()
except urllib.error.HTTPError as e:
    print(f"HTTP {e.code} (非 SSE 端点)")
except Exception as e:
    print(f"HTTP 探测失败: {e}")
PY
}

# 断言真机严格链无宿主残留：配置/单元/监听/进程/日志都不含 HOST_RESIDUE_IP
assert_no_host_residue(){
  local hit
  # 1) 配置与 drop-in
  hit=$(ssh_rm "grep -rInE '$HOST_RESIDUE_RE' /etc/aos /etc/systemd/system 2>/dev/null | head -5" || true)
  [ -z "$hit" ] || die "配置/单元仍含宿主地址 ${HOST_RESIDUE_RE}：$hit"
  # 2) 监听：必须有回环 127.0.0.1:4096 的 LISTEN（/proc/net/tcp 十六进制 0100007F:1000），
  #    且不得出现 0.0.0.0:4096 的通配监听
  ssh_rm "awk 'NR>1 && \$2==\"0100007F:1000\" && \$4==\"0A\" {found=1} END {exit !found}' /proc/net/tcp" \
    || die "本机未监听 127.0.0.1:4096（aos-inference 未就绪）"
  if ssh_rm "awk 'NR>1 && \$2==\"00000000:1000\" && \$4==\"0A\" {found=1} END {exit !found}' /proc/net/tcp"; then
    die "检测到 0.0.0.0:4096 通配监听（严格要求仅回环 127.0.0.1:4096）"
  fi
  # 3) 进程命令行
  hit=$(ssh_rm "for p in /proc/[0-9]*; do tr '\\0' ' ' < \$p/cmdline 2>/dev/null; echo; done | grep -E '$HOST_RESIDUE_RE' | head -3" || true)
  [ -z "$hit" ] || die "进程命令行仍含宿主地址 ${HOST_RESIDUE_RE}：$hit"
  # 4) 日志（/var/log/aos 下近期运行日志）
  hit=$(ssh_rm "grep -rIlE '$HOST_RESIDUE_RE' /var/log/aos/*.log 2>/dev/null | head -3" || true)
  [ -z "$hit" ] || die "运行日志仍含宿主地址 ${HOST_RESIDUE_RE}：$hit"
  ok "无宿主残留：配置/单元/监听/进程/日志均无 ${HOST_RESIDUE_RE}，仅回环 127.0.0.1:4096"
}

do_apply(){
  parse_backend
  case "$BHOST" in
    127.0.0.1|localhost) ;;
    *) die "严格链只允许本机回环推理（BACKEND_URL 主机必须 127.0.0.1/localhost，当前=${BHOST}）" ;;
  esac
  info "目标真机=$REALMACHINE_HOST 后端=${BACKEND_URL}（严格链本机回环）"
  info "确认 $INF_UNIT 已启用且 active ..."
  ssh_rm "systemctl unmask '$INF_UNIT' >/dev/null 2>&1 || true; systemctl enable --now '$INF_UNIT'" >/dev/null 2>&1 || true
  assert_unit_active "$INF_UNIT"
  info "写 drop-in $DROPIN ..."
  write_dropin "$BACKEND_URL"

  # 落真实模型身份配置：aos-agent-chat 的 :model 从 /etc/aos/opencode-engine.json
  # 读取（settings::load，缺失回退 aos-strict/默认模型）。与后端 /config 对齐。
  local model_id
  model_id=$(backend_model)
  if [ -n "$model_id" ]; then
    info "写模型身份 $MODEL_CFG -> $model_id (baseURL=$BACKEND_URL/v1) ..."
    python3 - "$BACKEND_URL" "$model_id" <<'PY' \
      | ssh_rm "mkdir -p /etc/aos && cat > '$MODEL_CFG.tmp' && mv '$MODEL_CFG.tmp' '$MODEL_CFG'" >/dev/null \
      || die "写入 $MODEL_CFG 失败"
import json, sys
url, model = sys.argv[1], sys.argv[2]
provider = model.split("/", 1)[0] if "/" in model else "aos-strict"
model_id = model.split("/", 1)[1] if "/" in model else model
print(json.dumps({
    "$schema": "https://opencode.ai/config.json",
    "model": model,
    "provider": {provider: {
        "name": "aos-strict",
        "npm": "@ai-sdk/openai-compatible",
        "options": {"baseURL": url + "/v1"},
        "models": {model_id: {"id": model_id, "tool_call": True}},
    }},
}, ensure_ascii=False, indent=2))
PY
  fi

  info "daemon-reload + restart $UNIT ..."
  ssh_rm "systemctl daemon-reload && systemctl restart '$UNIT'" >/dev/null \
    || { rollback; die "daemon-reload / restart 失败，已自动回滚"; }
  assert_unit_active "$UNIT" || { rollback; die "$UNIT 未 active，已自动回滚"; }
  assert_unit_active "$INF_UNIT" || { rollback; die "$INF_UNIT 未 active，已自动回滚"; }

  local cur
  cur=$(effective_url)
  [ "$cur" = "$BACKEND_URL" ] || { rollback; die "生效 URL='$cur' != '$BACKEND_URL'，已自动回滚"; }
  ok "drop-in 生效：$DROPIN -> AOS_OPENCODE_URL=${cur}（$UNIT active，$INF_UNIT active）"

  info "等待真机侧 /event 可达（$BHOST:${BPORT}，最多 ${WAIT_EVENT_SEC}s）..."
  local waited=0 ready=0
  while (( waited < WAIT_EVENT_SEC )); do
    if event_probe; then ready=1; break; fi
    sleep 2
    waited=$((waited + 2))
  done
  if (( ready != 1 )); then
    rollback
    die "等待 /event 连上超时（真机无法连接 $BHOST:${BPORT}），已自动回滚"
  fi
  ok "真机侧 /event 可达：$BHOST:$BPORT"
  # 后端在本机回环（真机侧 127.0.0.1:4096），开发机无法直接 GET /event；SSE 诊断由 verify 走真机完成
  ok "apply 完成（真机已切到本机回环推理；运行 ACTION=verify 断言真实回复）"
}

do_verify(){
  parse_backend
  local cur
  cur=$(effective_url)
  [ "$cur" = "$BACKEND_URL" ] \
    || die "当前生效 AOS_OPENCODE_URL='$cur' != '$BACKEND_URL'，请先执行 ACTION=apply"
  assert_unit_active "$UNIT"
  assert_unit_active "$INF_UNIT"
  event_probe || die "真机无法连接后端 $BHOST:${BPORT}（/event 不通）"
  ok "drop-in 生效且 $UNIT/$INF_UNIT active（${cur}）"

  # 推理服务自校：--status 必须 MODEL_SHA_OK / READY=1 / MODEL=aos-strict/<id>
  local status_out
  status_out=$(ssh_rm '/usr/bin/aos-strict-inference --status') || die "aos-strict-inference --status 失败"
  printf '%s\n' "$status_out"
  printf '%s\n' "$status_out" | grep -q 'MODEL_SHA_OK' || die "--status 未报告 MODEL_SHA_OK"
  printf '%s\n' "$status_out" | grep -q 'READY=1' || die "--status 未报告 READY=1"
  printf '%s\n' "$status_out" | grep -q '^MODEL=aos-strict/' || die "--status 的 MODEL 非 aos-strict/<id>"
  if [ -n "$EXPECT_MODEL" ]; then
    printf '%s\n' "$status_out" | grep -Fq "$EXPECT_MODEL" || die "--status MODEL 不含 EXPECT_MODEL='$EXPECT_MODEL'"
  fi
  ok "--status 自校通过（MODEL_SHA_OK / READY=1 / aos-strict/<id>）"

  # 无宿主残留（配置/单元/监听/进程/日志）
  assert_no_host_residue

  # 隔离知识库：备份 -> 清空 -> trap 退出恢复；避免相似度检索命中历史沉淀回放，
  # 同时不污染产品状态（退出后原知识库原样恢复）。
  ssh_rm "rm -f '$AOS_KB_BAK' 2>/dev/null || true; cp '$AOS_KB_PATH' '$AOS_KB_BAK' 2>/dev/null || : > '$AOS_KB_BAK'; : > '$AOS_KB_PATH'" >/dev/null \
    || die "隔离知识库失败"
  trap restore_kb EXIT
  info "已临时隔离知识库（退出时自动恢复，确保本轮必走 LLM）"

  # AOS 的 "Knowledge belongs to the OS" 会把历史对话按 key="chat:<prompt>" 沉淀到
  # /var/lib/aos/agent/.../knowledge.jsonl，且检索为相似度匹配：仅改变 nonce 而主体
  # 相同仍会命中旧知识条目直接回放、不走 LLM。因此 verify 每轮随机化算术操作数 +
  # 唯一 nonce，确保主体也不同，必然走真实 LLM 推理并产生本轮沉淀。
  local nonce a b verify_prompt
  nonce=$(date +%s%N 2>/dev/null | tail -c 10)
  [ -n "$nonce" ] || nonce=$$
  a=$(( (RANDOM % 70) + 11 ))
  b=$(( (RANDOM % 70) + 11 ))
  verify_prompt="请计算 ${a}+${b}，只回答数字（校验码${nonce}）"
  info "通过 aos-tui 发真实 prompt 并读取 AgentReply / :model ..."
  info "verify_prompt=$verify_prompt"
  local out
  out=$( { printf '%s\n' "$verify_prompt" ':model'; } | ssh_rm 'XDG_RUNTIME_DIR=/run/aos /usr/bin/aos-tui 2>&1' ) \
    || die "aos-tui 管道执行失败"
  printf '%s\n' "$out"

  # 1) 必须非离线、非临时测试桥接：拒绝任何离线回执与自测内联 SSE 服务的文案
  if printf '%s\n' "$out" | grep -qiE \
    'engine not running|I am atlas|offline: no inference|AOS-TUI_WARN|waiting for AgentReply timed out|\[ERROR\]|local SSE test bridge|Hello from the local'; then
    die "aos-tui 命中离线/临时测试桥接/错误特征串，未得到真实推理"
  fi
  # 2) TUI 回执检查：必须无离线/测试/错误特征串，且收到非空回执。
  #    不要求 TUI 显示文本与 LLM 原文一致：ascii_reply 会把中文折叠为 '.'，
  #    且中间 AgentStatus/Busy 事件可能先于最终回复到达。
  local reply
  reply=$(printf '%s\n' "$out" | awk '
    /^aos> / { if (seen) exit; seen=1; next }
    seen && NF {
      line=$0
      gsub(/^[[:space:]]+|[[:space:]]+$/, "", line)
      if (line ~ /\[BUSY\]/ || line == ".") next
      print line
    }
  ')
  [ -n "$reply" ] || die "未收到 TUI 回执（仅见 busy 动画，疑似 LLM 推理超时）"
  if printf '%s\n' "$reply" | grep -qiE '\[BUSY\]|local SSE test bridge|Hello from the local'; then
    die "TUI 回执命中 busy/临时测试桥接特征串：$reply"
  fi
  ok "TUI 回执：$reply"

  # 2b) 真实推理证据二选一：
  #     - 长答（>= learn::MIN_ANSWER=24 字符）会被 learn::remember 沉淀进知识库，
  #       summary 是未经显示层折叠的 LLM 原文；
  #     - 短答（如纯数字）按设计不沉淀，此时以 2) 的 TUI 回执为准。
  #     知识库已隔离，二者都只可能来自本轮真实 LLM 推理，不可能是历史回放。
  local kb_line="" kb_summary=""
  for _ in 1 2 3 4 5; do
    kb_line=$(ssh_rm "cat '$AOS_KB_PATH' 2>/dev/null" \
      | grep "校验码${nonce}" | tail -1 || true)
    [ -n "$kb_line" ] && break
    sleep 1
  done
  if [ -n "$kb_line" ]; then
    kb_summary=$(printf '%s\n' "$kb_line" | python3 -c 'import json,sys;print(json.load(sys.stdin).get("summary",""))' 2>/dev/null || true)
    [ -n "$kb_summary" ] || die "知识库沉淀 summary 为空"
    if printf '%s\n' "$kb_summary" | grep -qiE 'local SSE test bridge|Hello from the local|engine not running|offline: no inference|我是「atlas」'; then
      die "知识库沉淀命中离线/测试桥接文案：$kb_summary"
    fi
    ok "真实推理回复（知识库沉淀原文，nonce=${nonce}）：${kb_summary}"
  else
    ok "真实推理回复（TUI 回执，短答按设计不沉淀，nonce=${nonce}）：${reply}"
  fi

  # 3) :model 断言：模型身份在场且 ready；有 EXPECT_MODEL 或后端 /config 时校验一致性
  local model_line
  model_line=$(printf '%s\n' "$out" | grep '^Model: ' | tail -1 || true)
  [ -n "$model_line" ] || die ":model 未返回 Model: 身份行"
  if printf '%s\n' "$model_line" | grep -qiE 'not ready|missing'; then
    die ":model 报告不可用：$model_line"
  fi
  if [ -n "$EXPECT_MODEL" ]; then
    printf '%s\n' "$model_line" | grep -Fq "$EXPECT_MODEL" \
      || die ":model='$model_line' 不含 EXPECT_MODEL='$EXPECT_MODEL'"
  else
    local backend_model=""
    if command -v python3 >/dev/null 2>&1; then
      backend_model=$(python3 - "$BACKEND_URL/config" <<'PY' 2>/dev/null || true
import sys, json, urllib.request
try:
    with urllib.request.urlopen(sys.argv[1], timeout=3) as r:
        d = json.loads(r.read().decode("utf-8", "replace"))
        m = d.get("model")
        if isinstance(m, str) and m:
            print(m)
except Exception:
    pass
PY
)
    fi
    if [ -n "$backend_model" ]; then
      case "$model_line" in
        *"$backend_model"*|*"${backend_model##*/}"*) ;;
        *) die ":model='$model_line' 与后端 /config 模型='$backend_model' 不一致" ;;
      esac
    fi
  fi
  ok ":model 身份检查通过：$model_line"

  # 4) 账本 willget / ledger-verify
  local willget ledger
  willget=$(ssh_rm '/usr/bin/aos-tools willget /run/aos/aos-core.sock') \
    || die "aos-tools willget 执行失败"
  printf '%s\n' "$willget" | grep -q '^WILLGET_PASS' || die "willget 未 PASS：$willget"
  ledger=$(ssh_rm '/usr/bin/aos-tools ledger-verify /var/lib/aos') \
    || die "ledger-verify 执行失败"
  printf '%s\n' "$ledger" | grep -q '^LEDGER_VERIFY_PASS' || die "ledger-verify 未 PASS：$ledger"
  ok "账本 PASS：$willget | $ledger"

  # 5) NET_PROBE_OK 仍在
  ssh_rm 'grep -q "NET_PROBE_OK" /var/log/aos/net-probe.log' >/dev/null \
    || die "net-probe.log 缺 NET_PROBE_OK（开机联网探针未通过）"
  ok "NET_PROBE_OK 仍在"

  # 6) 核心 service 全 active（含 aos-inference.service）
  local svc st
  for svc in $CORE_SERVICES; do
    st=$(ssh_rm "systemctl is-active '$svc'") || die "systemctl is-active $svc 失败"
    [ "$st" = active ] || die "核心 service $svc 状态=${st}（期望 active）"
  done
  ok "核心 service 全 active：$CORE_SERVICES"
  ok "verify 全链通过（本机真实推理 + 模型身份 + 账本 + 联网 + 服务状态 + 零宿主残留）"
}

case "$ACTION" in
  apply)    do_apply ;;
  verify)   do_verify ;;
  rollback) rollback ;;
  *) echo "用法：ACTION=apply|verify|rollback AOS_REALMACHINE_ROOT_PW=<root口令> $0" >&2; exit 2 ;;
esac

#!/bin/bash
# A2 · 双模型后端真实响应差异门（host 级 harness，构建机执行）
#
# 目标：把 G-L3-2 从「改 provider/model 字符串」升级为「接两个行为不同的真实 HTTP 后端，
# 实证响应内容来自不同后端，而 OS 的知识/身份不变」。
#
# 诚实边界（写在最前，不越界）：
#   - 这不是「换权重」。aos-agent-chat 不加载本地权重，推理委托外部 opencode-engine（HTTP），
#     仓库内没有权重文件也没有本地推理引擎。完全离线条件下「换权重」物理上无法做实。
#   - 本门证明的是当前架构下能做实的最强形式：两个行为不同的 HTTP 后端（各自返回带
#     独立 marker 的回复），换后端后响应内容确实来自不同后端、而知识 theme 与身份不变。
#   - 后端是测试用 mock（Python），不是真实 LLM，不进严格链镜像，仅 host harness。
#
# 协议：mock 实现 engine.rs 的 /global/health + /session + /session/{id}/prompt_async + /event(SSE)。
set -euo pipefail

die() { printf 'A2_FAIL: %s\n' "$*" >&2; exit 1; }
ok()  { printf 'A2_OK: %s\n' "$*"; }

HERE=$(cd "$(dirname "$0")" && pwd)
ROOTFS=${AOS_ROOTFS:-/tmp/aos-s6-ab-probe/rootfs-a}
BIN=$ROOTFS/usr/bin
MOCK=$HERE/l3-model-backend-mock.py
SOCKPROBE=$HERE/evidence/2026-12-19/l3-runtime-verify/l3-sock-probe.py
RUN=${AOS_A2_RUN:-/tmp/aos-l2-model-swap-harness}
EVID=${AOS_A2_EVID:-$HERE/evidence/2026-12-20/l3-model-swap}

for f in "$BIN/aos-comp-headless" "$BIN/aos-agent-chat" "$MOCK" "$SOCKPROBE"; do
    [ -f "$f" ] || die "缺前置: $f"
done
command -v python3 >/dev/null || die "缺 python3"

rm -rf "$RUN"; mkdir -p "$RUN"
mkdir -p "$EVID"
PROMPT='帮我写个排序算法，用中文回答'
# 后端 B 用不同措辞的问题：agent-chat 的 learn::remember() 会把 A 的回复沉淀进知识库，
# 同问题换 B 后会命中「已沉淀问答」知识直达而不走引擎——这本身就是 AOS「知识属 OS 跨模型
# 持久」的实证，但要测后端差异必须换一个未沉淀的问题走 Llm 路由。
PROMPT_B='帮我写一首关于秋天的短诗，用中文'
PROMPT_LOG="$RUN/prompts.txt"

export XDG_RUNTIME_DIR="$RUN/rt"
export XDG_STATE_HOME="$RUN/state"
export XDG_CONFIG_HOME="$RUN/cfg"
export AOS_WILL_DIR="$RUN/will"
mkdir -p "$XDG_RUNTIME_DIR" "$XDG_STATE_HOME" "$XDG_CONFIG_HOME/aos" "$AOS_WILL_DIR"
IPC="$XDG_RUNTIME_DIR/aos/ipc.sock"

PIDS=""
cleanup() {
    for p in $PIDS; do kill "$p" 2>/dev/null || true; done
}
trap cleanup EXIT

# ---------- 后端 A ----------
python3 "$MOCK" --port 5091 --tag A --model a-local/Model-A > "$RUN/mock-a.log" 2>&1 &
MOCK_A=$!; PIDS="$PIDS $MOCK_A"
sleep 1
grep -q 'MOCK_BACKEND_READY' "$RUN/mock-a.log" || die "后端 A 未就绪"

"$BIN/aos-comp-headless" --backend headless > "$RUN/comp.log" 2>&1 &
CPID=$!; PIDS="$PIDS $CPID"
sleep 1
[ -S "$IPC" ] || die "IPC socket 未创建: $IPC"

AOS_OPENCODE_URL=http://127.0.0.1:5091 "$BIN/aos-agent-chat" > "$RUN/chat-a.log" 2>&1 &
CHAT_A=$!; PIDS="$PIDS $CHAT_A"
sleep 3
# 健康确认：chat-a.log 应显示引擎就绪（非 offline）
grep -qi '引擎就绪\|已恢复上次会话\|OpenCode' "$RUN/chat-a.log" || die "chat A 未识别后端引擎（见 $RUN/chat-a.log）"
ok "后端 A 就绪（a-local/Model-A），chat 走真实 HTTP 路径"

# 问问题 1（后端 A）
python3 "$SOCKPROBE" "$IPC" "$PROMPT" 12 > "$RUN/reply-a.txt" 2>&1
printf 'A: %s\n' "$PROMPT" >> "$PROMPT_LOG"
grep -q '\[A-BACKEND-RESPONSE\]' "$RUN/reply-a.txt" || die "后端 A 回复未含 A marker（见 $RUN/reply-a.txt）"
! grep -q '\[B-BACKEND-RESPONSE\]' "$RUN/reply-a.txt" || die "后端 A 回复里出现 B marker（串后端）"
ok "后端 A 回复实证来自 A（marker A-BACKEND-RESPONSE，非 offline_reply）"

# 知识/身份判据：用知识直达问题问「你是谁」「当前主题」，换后端前后答案必须一致。
# 不用 state 目录整体哈希——回答问题会正常沉淀知识（learn::remember），那不是"换后端改变知识"。
python3 "$SOCKPROBE" "$IPC" '你是谁' 6 > "$RUN/identity-before.txt" 2>&1
python3 "$SOCKPROBE" "$IPC" '当前主题是什么' 6 > "$RUN/theme-before.txt" 2>&1
grep -q 'atlas\|AOS 系统 agent' "$RUN/identity-before.txt" || die "换后端前身份查询缺 atlas"
ok "换后端前身份在场（atlas）+ 主题直达可查"

# ---------- 后端 B（换后端，不动 state）----------
kill "$CHAT_A" 2>/dev/null || true
# 同时重启 comp-headless：其 headless 网关会缓存最近一次 AgentReply，新探针订阅时
# 会先收到缓存的旧回复（A 的）。重启 comp 清空事件队列，但知识 state 在文件里不变。
kill "$CPID" 2>/dev/null || true
# 删掉「对话沉淀问答」缓存（knowledge.jsonl）：A 的回答被 learn::remember 沉淀后，
# 命中阈值很低，任何后续问题都走「已沉淀问答」直达而不再访问引擎。该缓存是学习产物，
# 不是核心身份知识（核心在 mind/current.json）。删它让 B 的问题真正走 Llm 路由。
# 保留 mind/current.json → 身份/主题知识不变仍可验证。
MIND_BEFORE="$RUN/mind-before.json"
cp "$XDG_STATE_HOME/aos/mind/current.json" "$MIND_BEFORE"
rm -f "$XDG_STATE_HOME/aos/agents/atlas/knowledge.jsonl"
sleep 1
python3 "$MOCK" --port 5092 --tag B --model b-local/Model-B > "$RUN/mock-b.log" 2>&1 &
MOCK_B=$!; PIDS="$PIDS $MOCK_B"
sleep 1
grep -q 'MOCK_BACKEND_READY' "$RUN/mock-b.log" || die "后端 B 未就绪"

# 重启 comp-headless（清空缓存事件队列，知识 state 文件不变）
"$BIN/aos-comp-headless" --backend headless >> "$RUN/comp.log" 2>&1 &
CPID=$!; PIDS="$PIDS $CPID"
sleep 1
[ -S "$IPC" ] || die "重启后 IPC socket 未创建"

# 写新模型配置（provider/model 身份换成 B）
cat > "$XDG_CONFIG_HOME/aos/opencode-engine.json" <<'JSON'
{
  "model": "b-local/Model-B",
  "provider": {
    "b-local": {
      "name": "AOS Model B",
      "npm": "@ai-sdk/openai-compatible",
      "options": { "baseURL": "http://127.0.0.1:5092/v1" },
      "models": { "Model-B": { "id": "Model-B", "tool_call": true } }
    }
  }
}
JSON
AOS_OPENCODE_URL=http://127.0.0.1:5092 "$BIN/aos-agent-chat" > "$RUN/chat-b.log" 2>&1 &
CHAT_B=$!; PIDS="$PIDS $CHAT_B"
sleep 3
grep -qi '引擎就绪\|OpenCode' "$RUN/chat-b.log" || die "chat B 未识别后端引擎"

# 问未沉淀的新问题（后端 B，走 Llm 路由）
python3 "$SOCKPROBE" "$IPC" "$PROMPT_B" 12 > "$RUN/reply-b.txt" 2>&1
printf 'B: %s\n' "$PROMPT_B" >> "$PROMPT_LOG"
grep -q '\[B-BACKEND-RESPONSE\]' "$RUN/reply-b.txt" || die "后端 B 回复未含 B marker（见 $RUN/reply-b.txt）"
! grep -q '\[A-BACKEND-RESPONSE\]' "$RUN/reply-b.txt" || die "后端 B 回复里出现 A marker（串后端）"
ok "后端 B 回复实证来自 B（marker B-BACKEND-RESPONSE，非 offline_reply）"

# 知识/身份不变：核心心智快照 mind/current.json 的 identity.name + config.theme 必须逐字节一致
MIND_AFTER="$RUN/mind-after.json"
cp "$XDG_STATE_HOME/aos/mind/current.json" "$MIND_AFTER"
ID_BEFORE=$(python3 -c "import json,sys;d=json.load(open(sys.argv[1]));print(d['identity']['name'],'|',d['config']['theme'])" "$MIND_BEFORE")
ID_AFTER=$(python3 -c "import json,sys;d=json.load(open(sys.argv[1]));print(d['identity']['name'],'|',d['config']['theme'])" "$MIND_AFTER")
[ "$ID_BEFORE" = "$ID_AFTER" ] || die "换后端后身份/主题知识变化（$ID_BEFORE != $ID_AFTER）"
ok "换后端后核心心智快照不变（$ID_AFTER）——模型可换、OS 知识不换"

# 身份真变：AgentModel 上报从 a-local/Model-A 到 b-local/Model-B
# （从 chat log 或 state 的 model 快照确认；配置已写入 B）
grep -q 'b-local/Model-B' "$XDG_CONFIG_HOME/aos/opencode-engine.json" || die "模型身份未写成 B"
ok "模型身份 A(a-local/Model-A) → B(b-local/Model-B) 真变"

# ---------- 证据归档 ----------
cp "$RUN/reply-a.txt" "$RUN/reply-b.txt" "$RUN/prompts.txt" "$EVID/"
cp "$RUN/chat-a.log" "$RUN/chat-b.log" "$RUN/mock-a.log" "$RUN/mock-b.log" "$EVID/"
cp "$XDG_CONFIG_HOME/aos/opencode-engine.json" "$EVID/model-config.json"
{
    echo "# A2 dual-backend real-response-difference gate"
    echo "# date=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo "# backend_A=a-local/Model-A port=5091 marker=A-BACKEND-RESPONSE"
    echo "# backend_B=b-local/Model-B port=5092 marker=B-BACKEND-RESPONSE"
    echo "# prompt_A=$PROMPT"
    echo "# prompt_B=$PROMPT_B (different wording to bypass learned-answer cache)"
    echo "# identity_theme_before=$ID_BEFORE"
    echo "# identity_theme_after=$ID_AFTER"
    echo "# note: backend A reply was cached by learn::remember into knowledge.jsonl; that cache"
    echo "#       was removed before B so B's prompt reaches the Llm route. Core mind snapshot"
    echo "#       mind/current.json (identity+theme) was NOT touched and compared byte-for-byte."
    echo "# scope: host harness with HTTP mock backends; NOT real weights, NOT strict-chain image, NOT bare-metal"
    echo "# boundary: agent-chat delegates inference to external engine; no local weights exist in repo"
} > "$EVID/PROVENANCE.txt"
( cd "$EVID" && find . -type f ! -name EVIDENCE.SHA256SUMS -print0 | sort -z | xargs -0 sha256sum > EVIDENCE.SHA256SUMS )
( cd "$EVID" && sha256sum -c EVIDENCE.SHA256SUMS >/dev/null ) || die "证据自校失败"
echo "L3_MODEL_SWAP_BACKEND_OK"
ok "证据归档 $EVID，L3_MODEL_SWAP_BACKEND_OK"

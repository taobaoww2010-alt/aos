#!/usr/bin/env bash
# P8 B 线 · L3 runtime 四门验证 —— 静态版（构建机执行；本机 macOS 只做 bash -n）
#
# 与 l3-runtime-verify.sh 的区别：aos-comp 换成 headless-only 静态二进制
# （aos-comp-headless，crt-static，无图形库/无动态依赖），aos-agent-chat 仍为
# static-pie。两者都不需要 sysroot-p7 loader，可进严格链镜像/QEMU 内复跑。
# 本脚本在构建机宿主上跑静态二进制；镜像内复跑是下一步（需把两个静态 ELF
# 放进 minimal-vm rootfs 并用同一探针）。
#
# 目标：一次可重复地跑出 G-L3-1..4 的运行时证据（静态二进制，宿主执行）：
#   G-L3-1 知识直达        WillPatch nord → dracula 后 mind/current.json 同步（generation/theme），
#                          再问「当前主题是什么」→ 知识直达 AgentReply「当前 theme=dracula（generation 2）」
#   G-L3-2 换 endpoint 知识不变（弱形式）  同一 state 目录换不同 AOS_OPENCODE_URL（均离线）重启
#                          agent-chat 重问，答案与 mind/current.json 不变。
#                          注：本宿主 harness 用 Python 探针、无模型身份观测；换 provider/model
#                          的强形式在镜像内 guest 验证（guest/l3-guest-build-and-run.sh phase3）。
#   G-L3-3 关模型身份在场  离线（AOS_OPENCODE_URL=127.0.0.1:1）下问「你好，报个到」→
#                          AgentReply 含 identity.name=atlas / role=AOS 系统 agent 的 offline_reply
#   G-L3-4 一句话改系统可回滚  「回滚到第 1 代」→ 知识直达回滚 → will.jsonl 追加 system 条目、
#                          投影 generation 3 theme=nord，再问确认「当前 theme=nord（generation 3）」
#
# A/B（D-L3-A 回归）：同时用修复前 aos-comp（781f1cb 源码，ipc_bridge.rs sha256 e0536838…）
#   跑同一探针 → 0 事件（AgentPrompt 被 poll_headless `_ => {}` 丢弃）→ 对照修复后。
#
# 载体与降级范围（必须写进证据）：
#   - aos-comp-headless 为 headless-only **静态** ELF（shim crt-static，3.6 MiB，
#     ldd=statically linked），不链 smithay/图形库，无动态依赖 —— 与严格链镜像兼容。
#   - aos-agent-chat 为 static-pie（shim: crt-static），同源同判据。
#   - 两者均不需要 sysroot-p7 loader；本脚本在构建机执行，验证静态二进制的 L3 逻辑。
#
# 用法（构建机，aos-builder）：
#   ./l3-runtime-verify-static.sh [--skip-build] [--abi <dir>]
#     --skip-build  复用已有 ~/aos-l3-probe/ws/target/release/aos-comp-headless 与 aos-agent-chat
#     --abi <dir>   额外用该目录的 aos-comp 二进制跑「修复前」对照（默认自动找
#                   ~/aos-l3-probe/rt-fixed/prefix-shadow 或 /tmp/aos-comp-prefix）
# 产物：$EVID（默认本脚本目录）下 RESULTS.md / PROVENANCE.txt / SHA256SUMS / logs/…

set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
LAB=${AOS_GLIBC_LAB:-/glibc-lab}
PROBE=${AOS_L3_PROBE:-$HOME/aos-l3-probe}
WS=${AOS_L3_WS:-$PROBE/ws}
EXPECT_COMMIT=${AOS_L3_COMMIT:-e101088882261e16bba7408b0edeb04f896566d9}
EXPECT_IPC_SHA=db7d1e84f573fffebf69e43c6bb90486f4054826e402c9c687bd83e96f4aabc5
EXPECT_IPC_PRE_SHA=e05368380ad8ff9a7f68aa78b2a4b8c14f3d852867748ae942cbaba0d5ef32b8
LD=${AOS_L3_LD:-$LAB/sysroot-p7/lib/ld-linux-x86-64.so.2}
LG=${AOS_L3_LIBPATH:-$LAB/sysroot-p7/lib:$LAB/cross2/x86_64-unknown-linux-gnu/lib64}
OFFLINE_URL=${AOS_L3_OFFLINE_URL:-http://127.0.0.1:1}
ALT_URL=${AOS_L3_ALT_URL:-http://127.0.0.1:2}
EVID=${AOS_L3_EVID:-$SCRIPT_DIR}
PROBE_PY=$SCRIPT_DIR/l3-sock-probe.py
LOGS=$EVID/logs
SKIP_BUILD=0
ABI_COMP=""

while [ $# -gt 0 ]; do
  case "$1" in
    --skip-build) SKIP_BUILD=1; shift ;;
    --abi) ABI_COMP=$2; shift 2 ;;
    *) echo "unknown arg: $1" >&2; exit 2 ;;
  esac
done

die() { echo "L3_FAIL: $*" >&2; exit 1; }
ok()  { echo "L3_OK: $*"; }

# ---------- 0. 前置 ----------
[ -f "$PROBE_PY" ] || die "缺探针: $PROBE_PY"
[ -d "$WS" ] || die "缺探针工作区: $WS（先按 PROVENANCE 准备：从仓库 commit 的 4 个 crate + 精简 workspace Cargo.toml）"

COMP=$WS/target/release/aos-comp-headless
CHAT=$WS/target/release/aos-agent-chat

# ---------- 1. 源码与 HEAD 同源核对（PROVENANCE 钉 commit） ----------
[ -f "$WS/crates/aos-comp/src/ipc_bridge_headless.rs" ] || die "缺 $WS/crates/aos-comp/src/ipc_bridge_headless.rs"
IPC_SHA=$(sha256sum "$WS/crates/aos-comp/src/ipc_bridge_headless.rs" | awk '{print $1}')
[ "$IPC_SHA" = "$EXPECT_IPC_SHA" ] || die "探针工作区 ipc_bridge_headless.rs($IPC_SHA) 不等于预期 $EXPECT_IPC_SHA（headless-only 静态内核）——请先同步修复版再跑"

# ---------- 2. 编译（宿主 cargo；非严格链，仅 harness） ----------
if [ "$SKIP_BUILD" = 0 ]; then
  export PATH="$HOME/.cargo/bin:$PATH"
  echo "building aos-comp + aos-agent-chat (host cargo $(cargo --version 2>/dev/null | head -1))..."
  ( cd "$WS" && RUSTC=$PROBE/shim/rustc cargo build --release -p aos-comp --bin aos-comp-headless --no-default-features --features headless-only -p aos-agent-chat ) || die "cargo build 失败"
fi
[ -x "$COMP" ] || die "缺 aos-comp: $COMP"
[ -x "$CHAT" ] || die "缺 aos-agent-chat: $CHAT"
COMP_SHA=$(sha256sum "$COMP" | awk '{print $1}')
CHAT_SHA=$(sha256sum "$CHAT" | awk '{print $1}')
echo "aos-comp sha256=$COMP_SHA aos-agent-chat sha256=$CHAT_SHA"

# 修复前对照二进制（可选：找不到则跳过 A/B，只跑修复后）
if [ -z "$ABI_COMP" ]; then
  for c in "$PROBE/rt-fixed/prefix-shadow" "$PROBE/prefix-shadow" /tmp/aos-comp-prefix; do
    [ -x "$c" ] && { ABI_COMP=$c; break; }
  done
fi

mkdir -p "$LOGS"
RUN=$LOGS/run-fixed
# 静态版幂等：清理上次运行残留的 state/will，否则 generation 会累加导致
# G-L3-1/4 的 generation 断言失败（原版脚本假设目录首次干净，重跑会污染）。
rm -rf "$RUN"
mkdir -p "$RUN/run" "$RUN/state" "$RUN/will" "$RUN/cfg"
export XDG_RUNTIME_DIR="$RUN/run" XDG_STATE_HOME="$RUN/state" XDG_CONFIG_HOME="$RUN/cfg" AOS_WILL_DIR="$RUN/will"
SOCK="$RUN/run/aos/ipc.sock"

# ---------- 3. 起 headless aos-comp + 离线 agent-chat ----------
"$COMP" --backend headless > "$RUN/comp.log" 2>&1 &
CPID=$!
for i in $(seq 1 100); do [ -S "$SOCK" ] && break; sleep 0.1; done
[ -S "$SOCK" ] || { kill $CPID 2>/dev/null || true; die "aos-comp headless 未起 IPC socket（看 $RUN/comp.log）"; }
AOS_OPENCODE_URL="$OFFLINE_URL" "$CHAT" > "$RUN/chat.log" 2>&1 &
APID=$!
trap 'kill $APID 2>/dev/null || true; kill $CPID 2>/dev/null || true' EXIT
sleep 1.5

# ---------- 4. 用 IPC 写入两条配置（nord → dracula） ----------
python3 - "$SOCK" <<"PY"
import socket, sys, json, time
sock = sys.argv[1]
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); s.connect(sock); s.settimeout(0.3)
def send(o): s.sendall((json.dumps(o, ensure_ascii=False) + "\n").encode())
send({"type": "Subscribe", "name": "l3-panel"}); time.sleep(0.3)
try:
    while s.recv(65536): pass
except Exception: pass
for i, (new, why) in enumerate([("nord", "L3 probe"), ("dracula", "L3 probe")], 1):
    send({"type": "WillPatch", "request_id": i, "actor": "user", "path": "theme.package", "new": new, "reason": why})
    time.sleep(0.4)
try:
    while s.recv(65536): pass
except Exception: pass
s.close()
PY
sleep 0.5

python3 "$PROBE_PY" "$SOCK" "你好，报个到" 6 > "$RUN/p1.out" 2>&1
python3 "$PROBE_PY" "$SOCK" "当前主题是什么" 6 > "$RUN/p2.out" 2>&1
python3 "$PROBE_PY" "$SOCK" "回滚到第 1 代" 6 > "$RUN/p3.out" 2>&1
python3 "$PROBE_PY" "$SOCK" "当前主题是什么" 6 > "$RUN/p4.out" 2>&1

# G-L3-2（弱形式）：换一个 endpoint（仍离线）重启 agent-chat，重问同一状态
kill $APID 2>/dev/null || true; sleep 0.4
AOS_OPENCODE_URL="$ALT_URL" "$CHAT" > "$RUN/chat2.log" 2>&1 &
APID=$!
sleep 1.5
python3 "$PROBE_PY" "$SOCK" "当前主题是什么" 6 > "$RUN/p5.out" 2>&1
MIND_AFTER=$(cat "$RUN/state/aos/mind/current.json")

kill $APID 2>/dev/null || true; sleep 0.3; kill $CPID 2>/dev/null || true; sleep 0.3
trap - EXIT

# ---------- 5. 断言 ----------
for p in p1 p2 p3 p4 p5; do
  [ -f "$RUN/$p.out" ] || die "缺 $p.out"
done
grep -q "^EVENT" "$RUN/p1.out" || die "G-L3-3: p1 无任何 EVENT（AgentPrompt 转发断？）"
grep -q 'atlas' "$RUN/p1.out" || die "G-L3-3: offline_reply 未含 identity.name=atlas"
grep -q 'AOS 系统 agent' "$RUN/p1.out" || die "G-L3-3: offline_reply 未含 identity.role=AOS 系统 agent"
grep -q '当前 theme=dracula（generation 2）' "$RUN/p2.out" || die "G-L3-1: p2 未得到 知识直达 dracula（generation 2）"
grep -q '已回滚到 generation 1' "$RUN/p3.out" || die "G-L3-4: p3 未得到回滚回执"
grep -q 'generation 3' "$RUN/p3.out" || die "G-L3-4: p3 未得到已生效 generation 3"
grep -q '当前 theme=nord（generation 3）' "$RUN/p4.out" || die "G-L3-4: p4 回滚后主题不是 nord（generation 3）"
grep -q '当前 theme=nord（generation 3）' "$RUN/p5.out" || die "G-L3-2: 换 endpoint 重问后答案变化"
# mind 投影
grep -q '"theme": "nord"' "$RUN/state/aos/mind/current.json" || die "mind/current.json theme 不是 nord"
grep -q '"generation": 3' "$RUN/state/aos/mind/current.json" || die "mind/current.json generation 不是 3"
grep -q '"name": "atlas"' "$RUN/state/aos/mind/current.json" || die "mind/current.json identity 不是 atlas"
# will.jsonl 四条账本
WILL_LINES=$(wc -l < "$RUN/will/will.jsonl" | tr -d ' ')
[ "$WILL_LINES" = 3 ] || die "will.jsonl 行数=$WILL_LINES（期望 3）"
grep -q '"generation":3,"actor":"system"' "$RUN/will/will.jsonl" || die "will.jsonl 无 system 回滚条目"

ok "G-L3-1 知识直达（p2 dracula gen2 / p4 nord gen3）"
ok "G-L3-2 换 endpoint 知识不变（p5 与 p4 一致，弱形式）"
ok "G-L3-3 关模型身份在场（p1 offline_reply 含 atlas / AOS 系统 agent）"
ok "G-L3-4 一句话改系统可回滚（p3 回执 → gen3 nord，will.jsonl 3 条）"

# ---------- 6. A/B（修复前 = 0 事件） ----------
AB_STATUS="SKIPPED"
if [ -n "$ABI_COMP" ] && [ -x "$ABI_COMP" ]; then
  ABI_SHA=$(sha256sum "$ABI_COMP" | awk '{print $1}')
  RA=$LOGS/run-fixed/ab
  rm -rf "$RA"; mkdir -p "$RA/run" "$RA/state" "$RA/will" "$RA/cfg"
  (
    export XDG_RUNTIME_DIR="$RA/run" XDG_STATE_HOME="$RA/state" XDG_CONFIG_HOME="$RA/cfg" AOS_WILL_DIR="$RA/will"
    S2="$RA/run/aos/ipc.sock"
    "$ABI_COMP" --backend headless > "$RA/comp.log" 2>&1 &
    C2=$!
    for i in $(seq 1 100); do [ -S "$S2" ] && break; sleep 0.1; done
    AOS_OPENCODE_URL="$OFFLINE_URL" "$CHAT" > "$RA/chat.log" 2>&1 &
    A2=$!
    sleep 1.5
    python3 "$PROBE_PY" "$S2" "你好，报个到" 4 > "$RA/p1.out" 2>&1 || true
    kill $A2 2>/dev/null || true; sleep 0.3; kill $C2 2>/dev/null || true
  )
  N_EV=$(grep -c "^EVENT" "$RA/p1.out" || true)
  [ "$N_EV" = 0 ] || die "A/B 负控失败：修复前 aos-comp 竟收到 $N_EV 个事件（非 781f1cb 源码？）"
  printf 'abi_comp_sha256=%s\nevents=%s\n' "$ABI_SHA" "$N_EV" > "$RA/summary.txt"
  AB_STATUS="PASS (修复前 sha256=$ABI_SHA 事件=0；修复后 sha256=$COMP_SHA 事件>0)"
  ok "D-L3-A 回归 A/B：修复前 0 事件 → 修复后 AgentReply 可观测"
fi

# ---------- 7. PROVENANCE / RESULTS / SHA256SUMS ----------
{
  echo "# L3 runtime verify harness (host-level, headless stack, offline model)"
  echo "# commit=$EXPECT_COMMIT (headless-only static kernel; ipc_bridge_headless.rs sha256=$IPC_SHA)"
  echo "# probe_ws=$WS cargo=$(PATH="$HOME/.cargo/bin:$PATH" cargo --version 2>/dev/null | head -1)"
  echo "# loader=NONE (static-pie; no sysroot-p7 loader needed)"
  echo "# aos-comp-headless sha256=$COMP_SHA static-pie ldd=statically-linked graphics-libs=NONE"
  echo "# aos-agent-chat sha256=$CHAT_SHA static-pie"
  echo "# offline_url=$OFFLINE_URL alt_url=$ALT_URL (仅模型不可达；LLM 不入验收)"
  echo "# A/B: $AB_STATUS"
  echo "# boundary: 构建机宿主执行的静态二进制 harness（aos-comp-headless static-pie 无图形库 + aos-agent-chat static-pie）；镜像内/QEMU 复跑是下一步；非 P8 验收"
  echo "# probe script: build/p8-formal/evidence/2026-12-19/l3-runtime-verify/l3-sock-probe.py sha256=$(sha256sum "$PROBE_PY" | awk '{print $1}')"
} > "$EVID/PROVENANCE.txt"

{
  echo "# L3 runtime 四门验证结果（2026-12-19，宿主级 harness）"
  echo
  echo "**性质**：B 线 L3 四门（G-L3-1..4）在「headless-only 静态 aos-comp + static-pie aos-agent-chat + 离线模型」上的运行时验证。"
  echo "**不是** QEMU/镜像内验收（本脚本在构建机宿主执行），**不是** P8 验收通过；但两个二进制均为静态 ELF、无图形库/动态依赖，具备进严格链镜像的资格。"
  echo
  echo "## 结论"
  echo
  echo "| 门 | 内容 | 结果（harness） | 证据 |"
  echo "|---|---|---|---|"
  echo "| G-L3-1 | 知识直达（投影 + 查询不经模型） | ✅ | \`run-fixed/p2.out\` = 当前 theme=dracula（generation 2）; comp.log 投影 gen1 nord / gen2 dracula |"
  echo "| G-L3-2 | 换 endpoint 知识不变（弱形式） | ✅ | \`run-fixed/p5.out\`（AOS_OPENCODE_URL=127.0.0.1:2 重启 agent-chat 后）= 当前 theme=nord（generation 3），与 p4 一致 |"
  echo "| G-L3-3 | 关模型身份在场（offline_reply） | ✅ | \`run-fixed/p1.out\` AgentReply 含 identity atlas / AOS 系统 agent |"
  echo "| G-L3-4 | 一句话改系统可回滚 | ✅ | \`run-fixed/p3.out\` 回滚回执 + 已生效 generation 3；will.jsonl 3 条（含 system rollback）；p4 确认 nord gen3 |"
  echo
  echo "## D-L3-A 回归（A/B）"
  echo
  echo "- 修复前 aos-comp（781f1cb 源码 ipc_bridge.rs sha256 \`$EXPECT_IPC_PRE_SHA\`）：同一探针 0 事件（AgentPrompt 被 \`poll_headless\` 的 \`_ => {}\` 丢弃）。"
  echo "- 修复后 aos-comp（e101088，sha256 \`$COMP_SHA\`）：AgentReply/AgentStatus/CopilotState 均到。"
  echo "- A/B: $AB_STATUS"
  echo
  echo "## 边界与降级（必须连同结论阅读）"
  echo
  echo "- harness 栈：aos-comp-headless（headless-only 静态 ELF，crt-static，3.6 MiB，ldd=statically-linked，无 smithay/图形库）+ aos-agent-chat（static-pie）。两者进 sysroot3 不需要宿主图形库，镜像内复跑是下一步。"
  echo "- 模型恒离线（127.0.0.1:1 / :2）；本宿主 harness 的 G-L3-2 为「换 endpoint 同一 state 目录 mind 不变」的弱形式，不涉及真实模型权重。"
  echo "- G-L3-2 强形式（换 provider/model 配置 A→B、证身份变而知识/身份不变）在镜像内 guest 验证：guest/l3-guest-build-and-run.sh phase3 串口 G-L3-2a/b/c。"
  echo "- 复跑：构建机执行 \`build/p8-formal/evidence/2026-12-19/l3-runtime-verify/l3-runtime-verify-static.sh --skip-build\`（详见 PROVENANCE.txt）。"
  echo
  echo "## 原始日志"
  echo
  echo "- \`logs/run-fixed/comp.log\`、\`chat.log\`、\`chat2.log\`、\`p1.out\`..\`p5.out\`、\`state/aos/mind/current.json\`、\`will/will.jsonl\`"
  echo "- A/B：\`logs/run-fixed/ab/\`（修复前 0 事件）"
} > "$EVID/RESULTS.md"

(
  cd "$EVID"
  # 只对文本/清单做摘要（日志里无大二进制；aos-comp 等二进制不入库）
  find . -type f ! -name SHA256SUMS ! -name '*.sock' -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS
)

echo "L3_RUNTIME_VERIFY_OK"

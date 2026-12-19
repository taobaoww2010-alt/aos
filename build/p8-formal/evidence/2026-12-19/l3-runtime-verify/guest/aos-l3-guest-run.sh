#!/bin/sh
# 镜像内 L3 四门驱动脚本（由 aos-l3-guest.service 触发）。
# 三个静态 ELF 全部在 rootfs /usr/bin：aos-comp-headless / aos-agent-chat / aos-l3-probe。
# 结果以 `L3_GUEST_*` 打到 stdout（systemd journal → 串口 console）。
#
# phase1: 四门 G-L3-1/3/4 + 记录初始模型身份 A（fallback aos-local/Bonsai-2-27B）
# phase2: 换 endpoint 重启 chat（弱形式 G-L3-2）
# phase3: 换 provider/model 配置重启 chat（强形式 G-L3-2）——验证身份 A→B 真变了、
#         知识 theme=nord gen3 与身份 atlas 不变，证明知识属 OS 跨模型持久。
set -u
B=/usr/bin
export XDG_RUNTIME_DIR=/run/aos-l3
export XDG_STATE_HOME=/run/aos-l3/state
export XDG_CONFIG_HOME=/run/aos-l3/cfg
export AOS_WILL_DIR=/run/aos-l3/will

echo "L3_GUEST_BEGIN: in-guest static L3 verification"

# phase1：comp-headless（静态）+ chat（static-pie，离线 url1）
"$B/aos-comp-headless" --backend headless >/run/aos-l3/comp.log 2>&1 &
CPID=$!
sleep 1
AOS_OPENCODE_URL=http://127.0.0.1:1 "$B/aos-agent-chat" >/run/aos-l3/chat.log 2>&1 &
APID=$!
sleep 3
"$B/aos-l3-probe" phase1
P1=$?

# phase2：换 endpoint 重启 chat（弱形式 G-L3-2），同 state 目录
kill $APID 2>/dev/null || true
sleep 1
AOS_OPENCODE_URL=http://127.0.0.1:2 "$B/aos-agent-chat" >/run/aos-l3/chat2.log 2>&1 &
APID=$!
sleep 3
"$B/aos-l3-probe" phase2
P2=$?

# phase3：换 provider/model 配置重启 chat（强形式 G-L3-2）。
# phase1 时未写配置 → agent-chat 用 fallback 身份 aos-local/Bonsai-2-27B（已在 phase1 记录为 A）。
# 这里写一个不同的 provider/model，使 AgentModel 上报的身份变成 B；state 目录不变，知识/身份应保持不变。
kill $APID 2>/dev/null || true
sleep 1
mkdir -p "$XDG_CONFIG_HOME/aos"
cat > "$XDG_CONFIG_HOME/aos/opencode-engine.json" <<'JSON'
{
  "model": "alt-provider/Trial-7B",
  "provider": {
    "alt-provider": {
      "name": "AOS Model",
      "npm": "@ai-sdk/openai-compatible",
      "options": { "baseURL": "http://127.0.0.1:3/v1" },
      "models": { "Trial-7B": { "id": "Trial-7B", "tool_call": true } }
    }
  }
}
JSON
AOS_OPENCODE_URL=http://127.0.0.1:3 "$B/aos-agent-chat" >/run/aos-l3/chat3.log 2>&1 &
APID=$!
sleep 3
"$B/aos-l3-probe" phase3
P3=$?

kill $APID $CPID 2>/dev/null || true
if [ "$P1" -eq 0 ] && [ "$P2" -eq 0 ] && [ "$P3" -eq 0 ]; then
    echo "L3_GUEST_VERIFY_OK: all four gates + model-identity switch passed in-guest (static ELF, no python/host libs)"
else
    echo "L3_GUEST_VERIFY_FAIL: phase1=$P1 phase2=$P2 phase3=$P3"
fi

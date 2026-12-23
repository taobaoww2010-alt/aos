#!/usr/bin/env bash
# aos-goald 功能/持久化测试（在 Linux 构建机运行；BIN 指向严格链编译产物）。
# 覆盖：触发、cooldown 跨调用/跨重启、for_s 去抖、exec/notify/log 动作、remove/list/status、
#       非法规则拒绝、JSON 转义、事件账本可解析。
set -euo pipefail
BIN=${BIN:-/tmp/aos-goald-out/aos-goald}
W=$(mktemp -d /tmp/goald-test-XXXXXX)
D=$W/state
trap 'kill ${DPID:-0} 2>/dev/null || true; rm -rf "$W"' EXIT
fail(){ echo "GOALD_TEST_FAIL: $*" >&2; echo "--- state dir ---"; ls -la "$D" 2>/dev/null || true; cat "$D/events.jsonl" 2>/dev/null || true; exit 1; }
ok(){ echo "GOALD_TEST_OK: $*"; }
[ -x "$BIN" ] || fail "缺二进制 $BIN"
# sysroot-p6 的 glibc 版本高于构建机宿主（2.35）时，用 sysroot 加载器直接跑同一份严格链 ELF
if ! "$BIN" status --state-dir "$W/probe" >/dev/null 2>&1; then
  SYSLD=/glibc-lab/sysroot-p6/lib64/ld-linux-x86-64.so.2
  [ -x "$SYSLD" ] || fail "严格链 ELF 无法直接运行且缺 sysroot 加载器"
  WRAP=$W/goald-wrap
  {
    echo '#!/bin/sh'
    echo "exec $SYSLD --library-path /glibc-lab/sysroot-p6/lib64:/glibc-lab/sysroot-p6/usr/lib $BIN \"\$@\""
  } > "$WRAP"
  chmod +x "$WRAP"
  BIN="$WRAP"
  echo "GOALD_TEST_INFO: 使用 sysroot 加载器运行严格链 ELF"
fi

# 1) log 动作触发 + cooldown
"$BIN" --state-dir "$D" add --id t-log --sensor uptime_s --op '>' --threshold 0 --cooldown 60 --action log --message 'up' >/dev/null
OUT=$("$BIN" --state-dir "$D" run-once)
echo "$OUT" | grep -q 'GOAL_FIRED id=t-log .* action=log exit=0' || fail "t-log 未触发: $OUT"
echo "$OUT" | grep -q 'fired=1' || fail "run-once fired!=1: $OUT"
OUT=$("$BIN" --state-dir "$D" run-once)
echo "$OUT" | grep -q 'fired=0 .*skipped_cooldown=1' || fail "cooldown 未生效: $OUT"
ok "log 触发 + cooldown（重复 run-once 不重发）"

# 2) notify 动作
"$BIN" --state-dir "$D" add --id t-notify --sensor disk_free_mb --op '>' --threshold -1 --cooldown 60 --action notify --message 'disk ok' >/dev/null
OUT=$("$BIN" --state-dir "$D" run-once)
echo "$OUT" | grep -q 'GOAL_FIRED id=t-notify' || fail "t-notify 未触发: $OUT"
grep -q '"message":"disk ok"' "$D/notify.jsonl" || fail "notify.jsonl 缺消息"
ok "notify 动作写 notify.jsonl"

# 3) exec 动作 + 重启不重发
"$BIN" --state-dir "$D" add --id t-exec --sensor procs --op '>=' --threshold 1 --cooldown 120 --action exec --arg "echo hit >> $W/marker" >/dev/null
OUT=$("$BIN" --state-dir "$D" run-once)
echo "$OUT" | grep -q 'GOAL_FIRED id=t-exec .* action=exec exit=0' || fail "t-exec 未触发: $OUT"
[ "$(grep -c hit "$W/marker")" = 1 ] || fail "exec marker 次数不对"
OUT=$("$BIN" --state-dir "$D" run-once)
echo "$OUT" | grep -q 'GOAL_FIRED id=t-exec' && fail "exec cooldown 失效"
[ "$(grep -c hit "$W/marker")" = 1 ] || fail "exec 被重复执行"
ok "exec 动作执行一次且不重复"

# 4) remove / list
"$BIN" --state-dir "$D" list | grep -q 'GOALS count=3' || fail "list 计数不对"
"$BIN" --state-dir "$D" remove t-log | grep -q 'GOAL_REMOVED id=t-log' || fail "remove 失败"
"$BIN" --state-dir "$D" list | grep -q 'GOALS count=2' || fail "remove 后计数不对"
"$BIN" --state-dir "$D" remove t-log 2>/dev/null && fail "重复 remove 应失败"
ok "list/remove"

# 5) 非法规则拒绝
"$BIN" --state-dir "$D" add --sensor bogus --op '>' --threshold 0 --action log >/dev/null 2>&1 && fail "非法 sensor 应拒绝"
"$BIN" --state-dir "$D" add --sensor uptime_s --op '=~' --threshold 0 --action log >/dev/null 2>&1 && fail "非法 op 应拒绝"
"$BIN" --state-dir "$D" add --sensor uptime_s --op '>' --threshold 0 --action exec >/dev/null 2>&1 && fail "exec 缺 arg 应拒绝"
"$BIN" --state-dir "$D" add --id t-exec --sensor uptime_s --op '>' --threshold 0 --action log >/dev/null 2>&1 && fail "重复 id 应拒绝"
ok "非法规则/重复 id 拒绝"

# 6) JSON 转义
"$BIN" --state-dir "$D" add --id t-esc --sensor uptime_s --op '>' --threshold 0 --cooldown 1 --action notify --message 'a "b" c' >/dev/null
"$BIN" --state-dir "$D" run-once >/dev/null
python3 - "$D" <<'PY' || fail "events/notify 非合法 JSON 或转义失败"
import json, sys, os
d = sys.argv[1]
for name in ("rules.jsonl", "events.jsonl", "notify.jsonl"):
    p = os.path.join(d, name)
    if not os.path.exists(p):
        continue
    for ln in open(p, encoding="utf-8"):
        ln = ln.strip()
        if ln:
            json.loads(ln)
msgs = [json.loads(l)["message"] for l in open(os.path.join(d, "notify.jsonl"), encoding="utf-8") if l.strip()]
assert 'a "b" c' in msgs, msgs
PY
ok "JSON 转义合法"

# 7) for_s 去抖 + daemon 常驻 + 跨重启 cooldown
D2=$W/state2
"$BIN" --state-dir "$D2" add --id t-for --sensor uptime_s --op '>' --threshold 0 --for 2 --cooldown 120 --action exec --arg "echo for-hit >> $W/for-marker" >/dev/null
"$BIN" --state-dir "$D2" daemon --interval 1 > "$W/daemon1.log" 2>&1 &
DPID=$!
sleep 1.0
[ ! -f "$W/for-marker" ] || fail "for_s 未满就触发（应等 2 个 interval）"
sleep 2.6
kill "$DPID" 2>/dev/null || true; wait "$DPID" 2>/dev/null || true; DPID=0
[ "$(grep -c for-hit "$W/for-marker" 2>/dev/null || true)" = 1 ] || fail "for_s 触发次数不对(应=1): $(cat "$W/daemon1.log")"
[ "$(grep -c 'GOAL_FIRED id=t-for' "$W/daemon1.log")" = 1 ] || fail "daemon 日志 t-for 触发次数!=1"
ok "for_s 去抖（连续成立 2 个 interval 才触发一次）"

"$BIN" --state-dir "$D2" daemon --interval 1 > "$W/daemon2.log" 2>&1 &
DPID=$!
sleep 2.2
"$BIN" --state-dir "$D2" status | tee "$W/status.txt" | grep -q 'daemon_alive=yes' || fail "status 未显示 daemon alive"
kill "$DPID" 2>/dev/null || true; wait "$DPID" 2>/dev/null || true; DPID=0
[ "$(grep -c for-hit "$W/for-marker")" = 1 ] || fail "重启后 cooldown 失效（重复执行）"
grep -q 'GOALD_READY' "$W/daemon1.log" && grep -q 'GOALD_READY' "$W/daemon2.log" || fail "daemon 启动日志缺失"
ok "daemon 常驻 + 跨重启 cooldown（重启后不重发）"

# 8) 新传感器：svc:<unit>（cgroup v2 active 探测）与 http:<port><path>（回环 HTTP 探针）
D3=$W/state3
SVC_UNIT=""
if [ -f /sys/fs/cgroup/system.slice/systemd-journald.service/cgroup.procs ]; then
  SVC_UNIT="systemd-journald"
fi
if [ -n "$SVC_UNIT" ]; then
  "$BIN" --state-dir "$D3" add --id t-svc-up --sensor "svc:$SVC_UNIT" --op '>=' --threshold 1 --cooldown 60 --action log >/dev/null
  "$BIN" --state-dir "$D3" run-once | grep -q 'GOAL_FIRED id=t-svc-up sensor=svc:systemd-journald value=1' || fail "svc 运行中单元应=1"
  "$BIN" --state-dir "$D3" list | grep -q 'id=t-svc-up .*sensor=svc:systemd-journald value=1 ' || fail "svc 传感器读值不为 1"
  ok "svc:<unit> 运行中=1"
else
  ok "svc:<unit> 跳过 active 分支（构建机无 cgroup v2 system.slice）"
fi
"$BIN" --state-dir "$D3" add --id t-svc-down --sensor "svc:aos-no-such-unit" --op '==' --threshold 0 --cooldown 60 --action log >/dev/null
"$BIN" --state-dir "$D3" run-once | grep -q 'GOAL_FIRED id=t-svc-down sensor=svc:aos-no-such-unit value=0' || fail "svc 不存在单元应=0"
ok "svc:<unit> 不存在单元=0"

if command -v python3 >/dev/null 2>&1; then
  HPORT=$((20000 + (RANDOM % 20000)))
  mkdir -p "$W/http"
  ( cd "$W/http" && python3 -m http.server "$HPORT" --bind 127.0.0.1 >/dev/null 2>&1 ) &
  HPID=$!
  sleep 0.8
  "$BIN" --state-dir "$D3" add --id t-http-up --sensor "http:$HPORT/" --op '==' --threshold 200 --cooldown 60 --action log >/dev/null
  "$BIN" --state-dir "$D3" list | grep -q "id=t-http-up .*sensor=http:$HPORT/ value=200 " || fail "http 探针未返回 200"
  "$BIN" --state-dir "$D3" run-once | grep -q 'GOAL_FIRED id=t-http-up sensor=http:' || fail "http 200 规则未触发"
  kill "$HPID" 2>/dev/null || true; wait "$HPID" 2>/dev/null || true
  DEAD=$((HPORT + 1))
  "$BIN" --state-dir "$D3" add --id t-http-down --sensor "http:$DEAD/health" --op '==' --threshold 0 --cooldown 60 --action log >/dev/null
  "$BIN" --state-dir "$D3" run-once | grep -q 'GOAL_FIRED id=t-http-down' || fail "http 连不上应=0 并触发"
  ok "http:<port><path> 探针（200 / 不可达=0）"
  # 非法 sensor 形态拒绝
  "$BIN" --state-dir "$D3" add --sensor "http:abc" --op '>' --threshold 0 --action log >/dev/null 2>&1 && fail "非法 http 规格应拒绝"
  "$BIN" --state-dir "$D3" add --sensor "svc:" --op '>' --threshold 0 --action log >/dev/null 2>&1 && fail "空 svc 单元应拒绝"
else
  ok "http 探针跳过（无 python3）"
fi

# 9) 包 D：规则权限模型（actor 白名单 / exec 前缀边界 / 配额）
D4=$W/state4
"$BIN" --state-dir "$D4" policy | grep -q 'exec_actors=root .*max_exec_rules=8 max_rules_per_actor=32 max_exec_per_min=12 exec_retries=1 log_max_bytes=262144' || fail "默认策略输出不符"
"$BIN" --state-dir "$D4" add --id ag-x --sensor uptime_s --op '>' --threshold 0 --action exec --arg 'exit 0' --actor agent >/dev/null 2>&1 && fail "agent 不应被允许设 exec 规则"
"$BIN" --state-dir "$D4" add --id ag-n --sensor uptime_s --op '>' --threshold 0 --action notify --message 'ok' --actor agent >/dev/null || fail "agent 应可设 notify 规则"
"$BIN" --state-dir "$D4" add --id bad-actor --sensor uptime_s --op '>' --threshold 0 --action log --actor 'a b' >/dev/null 2>&1 && fail "非法 actor 应拒绝"
cat > "$D4/policy.conf" <<'EOF'
# 包D 测试策略
exec_actor = ops
exec_prefix = /bin/true
max_exec_rules = 1
max_rules_per_actor = 2
exec_retries = 2
max_exec_per_min = 2
log_max_bytes = 200
EOF
"$BIN" --state-dir "$D4" policy | grep -q 'exec_actors=root,ops exec_prefixes=/bin/true max_exec_rules=1 max_rules_per_actor=2 max_exec_per_min=2 exec_retries=2 log_max_bytes=200' || fail "policy.conf 生效失败"
"$BIN" --state-dir "$D4" add --id ag-x --sensor uptime_s --op '>' --threshold 0 --action exec --arg '/bin/true' --actor agent >/dev/null 2>&1 && fail "agent 仍不应被允许设 exec 规则"
"$BIN" --state-dir "$D4" add --id ops-bad --sensor uptime_s --op '>' --threshold 0 --action exec --arg 'echo nope' --actor ops >/dev/null 2>&1 && fail "exec_prefix 白名单应拒绝未匹配命令"
"$BIN" --state-dir "$D4" add --id ops-ok --sensor uptime_s --op '>' --threshold 0 --cooldown 60 --action exec --arg '/bin/true' --actor ops >/dev/null || fail "ops 白名单 actor 应可设匹配前缀的 exec 规则"
"$BIN" --state-dir "$D4" add --id ops-2 --sensor uptime_s --op '>' --threshold 0 --action exec --arg '/bin/true' --actor root >/dev/null 2>&1 && fail "max_exec_rules=1 应拒绝第二条 exec 规则"
"$BIN" --state-dir "$D4" add --id ops-n2 --sensor uptime_s --op '>' --threshold 0 --action log --actor ops >/dev/null || fail "max_rules_per_actor=2 应允许第 2 条规则"
"$BIN" --state-dir "$D4" add --id ops-n3 --sensor uptime_s --op '>' --threshold 0 --action log --actor ops >/dev/null 2>&1 && fail "max_rules_per_actor=2 应拒绝第 3 条规则"
"$BIN" --state-dir "$D4" remove ops-ok --actor agent >/dev/null 2>&1 && fail "agent 不应被允许删 exec 规则"
"$BIN" --state-dir "$D4" list | grep -q 'id=ops-ok .* priority=0 actor=ops' || fail "list 缺 priority/actor 字段"
"$BIN" --state-dir "$D4" remove ops-ok --actor root >/dev/null || fail "root 应可删 exec 规则"
ok "规则权限模型（exec_actor 白名单 / exec_prefix 边界 / 配额 / actor 校验）"

# 10) exec 重试 + 死信账本 + dead clear
D5=$W/state5
mkdir -p "$D5"
printf 'exec_retries=2\nmax_exec_per_min=0\n' > "$D5/policy.conf"
"$BIN" --state-dir "$D5" add --id d-fail --sensor uptime_s --op '>' --threshold 0 --cooldown 0 --action exec --arg 'exit 3' --actor root >/dev/null
"$BIN" --state-dir "$D5" run-once > "$W/d5-run1.log"
grep -q 'GOAL_FIRED id=d-fail .* action=exec exit=3' "$W/d5-run1.log" || fail "d-fail 未触发: $(cat "$W/d5-run1.log")"
python3 - "$D5" <<'PY' || fail "events/dead 字段不符（attempts=3 dead=true）"
import json, sys, os
d = sys.argv[1]
ev = [json.loads(l) for l in open(os.path.join(d, "events.jsonl"), encoding="utf-8") if l.strip()]
assert len(ev) == 1, ev
e = ev[0]
assert e["exit"] == 3 and e["ok"] is False and e["attempts"] == 3 and e["dead"] is True, e
dl = [json.loads(l) for l in open(os.path.join(d, "dead.jsonl"), encoding="utf-8") if l.strip()]
assert len(dl) == 1 and dl[0]["id"] == "d-fail" and dl[0]["exit"] == 3 and dl[0]["attempts"] == 3, dl
PY
"$BIN" --state-dir "$D5" dead | grep -q 'GOAL_DEAD count=1 ' || fail "dead 列表计数不对"
"$BIN" --state-dir "$D5" status | grep -q 'dead=1' || fail "status dead 计数不对"
"$BIN" --state-dir "$D5" dead clear | grep -q 'GOAL_DEAD_CLEARED count=1 ' || fail "dead clear 失败"
[ -f "$D5/dead.jsonl.1" ] || fail "dead clear 未归档 dead.jsonl.1"
"$BIN" --state-dir "$D5" dead | grep -q 'GOAL_DEAD count=0 ' || fail "dead clear 后计数不为 0"
"$BIN" --state-dir "$D5" add --id d-ok --sensor uptime_s --op '>' --threshold 0 --cooldown 0 --action exec --arg 'exit 0' --actor root >/dev/null
"$BIN" --state-dir "$D5" run-once > "$W/d5-run2.log"
python3 - "$D5" <<'PY' || fail "成功事件 attempts!=1 或 dead!=false"
import json, sys, os
d = sys.argv[1]
ev = [json.loads(l) for l in open(os.path.join(d, "events.jsonl"), encoding="utf-8") if l.strip()]
e = [x for x in ev if x["id"] == "d-ok"]
assert len(e) == 1 and e[0]["attempts"] == 1 and e[0]["dead"] is False and e[0]["exit"] == 0, e
PY
ok "exec 重试（attempts=3）+ 死信 dead.jsonl + dead clear 归档"

# 11) 事件账本类文件按大小轮转（events.jsonl -> events.jsonl.1）
D6=$W/state6
mkdir -p "$D6"
printf 'log_max_bytes=200\n' > "$D6/policy.conf"
"$BIN" --state-dir "$D6" add --id rot --sensor uptime_s --op '>' --threshold 0 --cooldown 0 --action notify --message 'rotate me please' >/dev/null
for i in 1 2 3 4; do "$BIN" --state-dir "$D6" run-once >/dev/null; done
[ -f "$D6/events.jsonl.1" ] || fail "events.jsonl 未轮转到 .1"
[ -f "$D6/notify.jsonl.1" ] || fail "notify.jsonl 未轮转到 .1"
ok "事件账本按大小轮转（events/notify -> .1）"

# 12) 规则优先级（priority 大者先评估）+ 全局 exec 频率闸
D7=$W/state7
mkdir -p "$D7"
printf 'max_exec_per_min=1\n' > "$D7/policy.conf"
"$BIN" --state-dir "$D7" add --id r-low --sensor uptime_s --op '>' --threshold 0 --cooldown 0 --action notify --message low --priority 0 >/dev/null
"$BIN" --state-dir "$D7" add --id r-high --sensor uptime_s --op '>' --threshold 0 --cooldown 0 --action notify --message high --priority 10 >/dev/null
"$BIN" --state-dir "$D7" run-once >/dev/null
python3 - "$D7" <<'PY' || fail "priority 未按大者优先评估"
import json, sys, os
d = sys.argv[1]
ids = [json.loads(l)["id"] for l in open(os.path.join(d, "events.jsonl"), encoding="utf-8") if l.strip()]
assert ids == ["r-high", "r-low"], ids
PY
"$BIN" --state-dir "$D7" add --id r-exec --sensor uptime_s --op '>' --threshold 0 --cooldown 0 --action exec --arg 'exit 0' >/dev/null
"$BIN" --state-dir "$D7" run-once | grep -q 'GOAL_FIRED id=r-exec' || fail "首次 exec 应放行"
OUT=$("$BIN" --state-dir "$D7" run-once)
echo "$OUT" | grep -q 'GOAL_RATE_LIMIT id=r-exec max_exec_per_min=1' || fail "第二次 exec 应被频率闸限流: $OUT"
echo "$OUT" | grep -q 'skipped_rate=1' || fail "skipped_rate 计数不对: $OUT"
ok "规则优先级（priority=10 先于 0）+ exec 频率上限（max_exec_per_min=1）"

# 13) 规则总数硬配额 GOAL_MAX_RULES=64
D8=$W/state8
mkdir -p "$D8"
printf 'max_rules_per_actor=100\n' > "$D8/policy.conf"
for i in $(seq 1 64); do
  "$BIN" --state-dir "$D8" add --id "q$i" --sensor uptime_s --op '>' --threshold 0 --action log --actor root >/dev/null || fail "第 $i 条规则不应失败"
done
"$BIN" --state-dir "$D8" add --id q65 --sensor uptime_s --op '>' --threshold 0 --action log --actor root >/dev/null 2>&1 && fail "第 65 条规则应被总配额拒绝"
"$BIN" --state-dir "$D8" list > "$W/d8-list.txt"
grep -q 'GOALS count=64 ' "$W/d8-list.txt" || fail "规则总数应为 64"
ok "规则总数硬配额 64"

echo "GOALD_TEST_RESULT: PASS"

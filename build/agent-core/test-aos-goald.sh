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

"$BIN" --state-dir "$D2" status | grep -q 'daemon_alive=no' || fail "停止后 status 应显示 daemon_alive=no"
echo "GOALD_TEST_RESULT: PASS"

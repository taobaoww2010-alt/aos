#!/usr/bin/env bash
# aos-recipe 事务/回滚测试（在 Linux 构建机运行；BIN 指向严格链编译产物）。
# 覆盖：白名单拒绝、apply 成功、verify 失败自动回滚、apply 命令失败自动回滚、
#       人工 rollback、history 审计、未知键/重复键/越界拒绝、prev 文件。
set -euo pipefail
BIN=${BIN:-/tmp/aos-recipe-out/aos-recipe}
W=$(mktemp -d /tmp/recipe-test-XXXXXX)
trap 'rm -rf "$W"' EXIT
fail(){ echo "RECIPE_TEST_FAIL: $*" >&2; echo "--- state ---"; ls -la "$W"/state* 2>/dev/null || true; cat "$W"/state*/recipe.conf 2>/dev/null || true; cat "$W"/state*/recipe.history.jsonl 2>/dev/null || true; exit 1; }
ok(){ echo "RECIPE_TEST_OK: $*"; }
[ -x "$BIN" ] || fail "缺二进制 $BIN"
if ! "$BIN" --state-dir "$W/probe" status >/dev/null 2>&1; then
  SYSLD=/glibc-lab/sysroot-p6/lib64/ld-linux-x86-64.so.2
  [ -x "$SYSLD" ] || fail "严格链 ELF 无法直接运行且缺 sysroot 加载器"
  WRAP=$W/recipe-wrap
  {
    echo '#!/bin/sh'
    echo "exec $SYSLD --library-path /glibc-lab/sysroot-p6/lib64:/glibc-lab/sysroot-p6/usr/lib $BIN \"\$@\""
  } > "$WRAP"
  chmod +x "$WRAP"
  BIN="$WRAP"
  echo "RECIPE_TEST_INFO: 使用 sysroot 加载器运行严格链 ELF"
fi

D=$W/state
"$BIN" --state-dir "$D" status | grep -q 'RECIPE_STATUS .* body.period_ms=1000 prev=no history=0' || fail "默认状态不符"

# 1) 候选解析拒绝：未知键 / 非法值 / 越界 / 格式错（不落盘）
printf 'unknown.key=1\n' > "$W/bad1.conf"
"$BIN" --state-dir "$D" apply --candidate "$W/bad1.conf" >/dev/null 2>&1 && fail "未知键应拒绝"
printf 'body.period_ms=abc\n' > "$W/bad2.conf"
"$BIN" --state-dir "$D" apply --candidate "$W/bad2.conf" >/dev/null 2>&1 && fail "非法值应拒绝"
printf 'body.period_ms=50\n' > "$W/bad3.conf"
"$BIN" --state-dir "$D" apply --candidate "$W/bad3.conf" >/dev/null 2>&1 && fail "越界值应拒绝"
printf 'body.period_ms=500\nbody.period_ms=600\n' > "$W/bad4.conf"
"$BIN" --state-dir "$D" apply --candidate "$W/bad4.conf" >/dev/null 2>&1 && fail "重复键应拒绝"
printf 'body.period_ms=500\n' > "$W/ok1.conf"
[ "$("$BIN" --state-dir "$D" get body.period_ms)" = "1000" ] || fail "拒绝后不应改动当前配方"
ok "候选白名单/范围/重复键拒绝（不落盘）"

# 2) apply 成功（--apply-cmd / --verify-cmd 模拟重编生效与验证）
printf 'body.period_ms=500\n' > "$W/ok500.conf"
OUT=$("$BIN" --state-dir "$D" apply --candidate "$W/ok500.conf" --actor agent --reason test-ok \
  --apply-cmd 'echo "apply:$RECIPE_NEW"' --verify-cmd 'test "$RECIPE_NEW" = 500')
echo "$OUT" | grep -q 'RECIPE_APPLIED key=body.period_ms old=1000 new=500 apply_exit=0 verify_exit=0' || fail "apply 成功输出不符: $OUT"
[ "$("$BIN" --state-dir "$D" get body.period_ms)" = "500" ] || fail "apply 后 active 非 500"
grep -q '^body.period_ms=500$' "$D/recipe.conf" || fail "recipe.conf 未写 500"
grep -q '^AOS_BODY_PERIOD_MS=500$' "$D/body.env" || fail "body.env 未写 500"
grep -q '^body.period_ms=1000$' "$D/recipe.prev" || fail "recipe.prev 未备份旧值 1000"
python3 - "$D" <<'PY' || fail "history 行非合法 JSON 或字段不符"
import json, sys, os
rows = [json.loads(l) for l in open(os.path.join(sys.argv[1], "recipe.history.jsonl"), encoding="utf-8") if l.strip()]
assert len(rows) == 1 and rows[0]["result"] == "applied" and rows[0]["old"] == "1000" and rows[0]["new"] == "500" and rows[0]["actor"] == "agent", rows
PY
ok "apply 成功（recipe.conf/body.env/recipe.prev/history 一致）"

# 3) verify 失败 → 自动回滚到 apply 前（500）
printf 'body.period_ms=700\n' > "$W/ok700.conf"
set +e
OUT=$("$BIN" --state-dir "$D" apply --candidate "$W/ok700.conf" --apply-cmd 'true' --verify-cmd 'false' --rollback-cmd 'true')
RC=$?
set -e
[ "$RC" = 3 ] || fail "自动回滚退出码应为 3，实际 $RC: $OUT"
echo "$OUT" | grep -q 'RECIPE_ROLLBACK key=body.period_ms old=500 new=700 apply_exit=0 verify_exit=1 restored=500 restore_apply_exit=0' || fail "自动回滚输出不符: $OUT"
[ "$("$BIN" --state-dir "$D" get body.period_ms)" = "500" ] || fail "自动回滚后 active 非 500"
grep -q '^body.period_ms=500$' "$D/recipe.conf" || fail "自动回滚后 recipe.conf 非 500"
grep -q '^AOS_BODY_PERIOD_MS=500$' "$D/body.env" || fail "自动回滚后 body.env 非 500"
python3 - "$D" <<'PY' || fail "rolled_back history 行不符"
import json, sys, os
rows = [json.loads(l) for l in open(os.path.join(sys.argv[1], "recipe.history.jsonl"), encoding="utf-8") if l.strip()]
assert len(rows) == 2 and rows[1]["result"] == "rolled_back" and rows[1]["old"] == "500" and rows[1]["new"] == "700" and rows[1]["verify_exit"] == 1 and rows[1]["restored"] == "500", rows
PY
ok "verify 失败 → 自动回滚（conf/env 恢复 500 + history rolled_back）"

# 4) 内置验证边界生效：body.period_ms=99999 解析通过(<=600000)但 >5000 → verify 失败回滚
printf 'body.period_ms=99999\n' > "$W/big.conf"
set +e
OUT=$("$BIN" --state-dir "$D" apply --candidate "$W/big.conf" --apply-cmd 'true')
RC=$?
set -e
[ "$RC" = 3 ] || fail "内置验证应拒绝 99999 并回滚 rc=3，实际 $RC: $OUT"
echo "$OUT" | grep -q 'RECIPE_ROLLBACK .* old=500 new=99999 apply_exit=0 verify_exit=1 restored=500' || fail "内置验证回滚输出不符: $OUT"
[ "$("$BIN" --state-dir "$D" get body.period_ms)" = "500" ] || fail "内置验证回滚后 active 非 500"
ok "内置验证边界（parse 600000 / verify 5000）触发自动回滚"

# 5) apply 命令失败（重编/生效失败）→ 自动回滚
printf 'body.period_ms=800\n' > "$W/ok800.conf"
set +e
OUT=$("$BIN" --state-dir "$D" apply --candidate "$W/ok800.conf" --apply-cmd 'exit 9' --verify-cmd 'true' --rollback-cmd 'true')
RC=$?
set -e
[ "$RC" = 3 ] || fail "apply 命令失败应回滚 rc=3，实际 $RC: $OUT"
echo "$OUT" | grep -q 'RECIPE_ROLLBACK .* old=500 new=800 apply_exit=9 verify_exit=0 restored=500' || fail "apply 失败回滚输出不符: $OUT"
[ "$("$BIN" --state-dir "$D" get body.period_ms)" = "500" ] || fail "apply 失败回滚后 active 非 500"
ok "apply 命令失败（exit 9）→ 自动回滚"

# 6) 人工 rollback：恢复到最近一次 apply 前的 prev（当前 prev=500，active=500 → 幂等）
printf 'body.period_ms=600\n' > "$W/ok600.conf"
"$BIN" --state-dir "$D" apply --candidate "$W/ok600.conf" --apply-cmd 'true' --verify-cmd 'true' >/dev/null
[ "$("$BIN" --state-dir "$D" get body.period_ms)" = "600" ] || fail "apply 600 失败"
grep -q '^body.period_ms=500$' "$D/recipe.prev" || fail "prev 应为 500"
OUT=$("$BIN" --state-dir "$D" rollback --actor agent --reason test-manual --apply-cmd 'true')
echo "$OUT" | grep -q 'RECIPE_MANUAL_ROLLBACK key=body.period_ms old=600 restored=500 apply_exit=0' || fail "人工 rollback 输出不符: $OUT"
[ "$("$BIN" --state-dir "$D" get body.period_ms)" = "500" ] || fail "人工 rollback 后 active 非 500"
"$BIN" --state-dir "$D" history | grep -q 'RECIPE_HISTORY .* count=6' || fail "history 计数不对"
"$BIN" --state-dir "$D" history | grep -q '"result":"manual_rollback"' || fail "history 缺 manual_rollback"
ok "人工 rollback 恢复到 prev（600 → 500）+ history 审计"

echo "RECIPE_TEST_RESULT: PASS"

#!/usr/bin/env bash
# aos-distill 功能测试（在 Linux 构建机运行；BIN 指向严格链编译产物）。
# 覆盖：exec 失败→Pitfall 经验+修复技能草稿；修复验证 3 次成功→四道门 gate=pass；
#       人工 APPROVED→Active；失败过多/规则删除→自动失效（INVALIDATED+retired+经验降权）；
#       人工重开、高风险拒绝、--invalidate、通用主题路径 3 次成功草稿、幂等重跑。
set -euo pipefail
BIN=${BIN:-/tmp/aos-distill-out/aos-distill}
W=$(mktemp -d /tmp/distill-test-XXXXXX)
trap 'rm -rf "$W"' EXIT
fail(){ echo "DISTILL_TEST_FAIL: $*" >&2; for f in "$W"/*/mind/*.jsonl "$W"/*/skills-drafts/*/SKILL.md "$W"/*/skills-drafts/*/INVALIDATED; do [ -f "$f" ] && { echo "--- $f"; cat "$f"; }; done; exit 1; }
ok(){ echo "DISTILL_TEST_OK: $*"; }
[ -x "$BIN" ] || fail "缺二进制 $BIN"
# sysroot-p6 的 glibc 版本高于构建机宿主时，用 sysroot 加载器直接跑同一份严格链 ELF
if ! "$BIN" --help >/dev/null 2>&1; then
  SYSLD=/glibc-lab/sysroot-p6/lib64/ld-linux-x86-64.so.2
  [ -x "$SYSLD" ] || fail "严格链 ELF 无法直接运行且缺 sysroot 加载器"
  WRAP=$W/distill-wrap
  {
    echo '#!/bin/sh'
    echo "exec $SYSLD --library-path /glibc-lab/sysroot-p6/lib64:/glibc-lab/sysroot-p6/usr/lib $BIN \"\$@\""
  } > "$WRAP"
  chmod +x "$WRAP"
  BIN="$WRAP"
  echo "DISTILL_TEST_INFO: 使用 sysroot 加载器运行严格链 ELF"
fi

# 账本行生成：row <gen> <path> <new> <reason> [actor]
row(){ printf '{"schema_version":2,"generation":%s,"ts":%s,"ts_kind":"abs","body_id":"00","actor":"%s","path":"%s","old":"","new":"%s","reason":"%s","prev_hash":"0000000000000000","hash":"0000000000000000"}\n' \
  "$1" "$(( 1798000000000 + $1 * 1000 ))" "${5:-root}" "$2" "$3" "$4"; }

# 1) 空账本
S=$W/empty
"$BIN" --state-dir "$S" | grep -q 'DISTILL_SUMMARY .* entries=0 skipped=0 subjects=0 experiences=0 skills=0' || fail "空账本摘要不符"
"$BIN" --state-dir "$S" --apply | grep -q 'DISTILL_APPLY .* experiences=0 skills=0 active=0 retired=0 invalidated_now=0' || fail "空账本 apply 不符"
[ -f "$S/mind/experiences.jsonl" ] || fail "apply 未写 experiences.jsonl"
ok "空账本：摘要 + apply 写空 experiences.jsonl"

# 2) exec 失败事件 → Pitfall 经验 + 修复技能草稿
S=$W/fail
{
  row 1 goal.rule.fixme 'sensor=uptime_s op=> threshold=0 for_s=0 cooldown_s=0 action=exec arg=exit 3' 'goald:rule-add'
  row 2 goal.event.fixme 'fired sensor=uptime_s value=1 op=> threshold=0 action=exec exit=3 ok=0 fired=1' 'rule fixme fired (value=1)' system
} > "$S.ledger"
mkdir -p "$S"
OUT=$("$BIN" --state-dir "$S" --ledger "$S.ledger")
echo "$OUT" | grep -q 'DISTILL_SUMMARY .* entries=2 skipped=0 subjects=1 experiences=1 skills=1' || fail "失败摘要不符: $OUT"
echo "$OUT" | grep -q 'EXPERIENCE .* kind=pitfall subject=goal.exec.fixme layer=reflection lifecycle=candidate confidence=0.0' || fail "缺 pitfall 经验行: $OUT"
echo "$OUT" | grep -q 'SKILL name=aos-fix-goal-exec-fixme subject=goal.exec.fixme status=draft risk=low success=0 failure=1 streak=0 gate=hold:feedback approved=0 invalidated=0 will_invalidate=none' || fail "草稿摘要不符: $OUT"
"$BIN" --state-dir "$S" --ledger "$S.ledger" --apply | grep -q 'DISTILL_APPLY .* experiences=1 skills=1 active=0 retired=0 invalidated_now=0' || fail "失败 apply 不符"
grep -q '"kind":"pitfall","subject":"goal.exec.fixme"' "$S/mind/experiences.jsonl" || fail "experiences.jsonl 缺 pitfall"
grep -q '"verdict":"failed"' "$S/mind/experiences.jsonl" || fail "证据 verdict 非 failed"
grep -q '^status: draft$' "$S/skills-drafts/aos-fix-goal-exec-fixme/SKILL.md" || fail "SKILL.md 非 draft"
grep -q '^risk: low$' "$S/skills-drafts/aos-fix-goal-exec-fixme/SKILL.md" || fail "SKILL.md 缺 risk: low"
[ ! -e "$S/skills-drafts/aos-fix-goal-exec-fixme/APPROVED" ] || fail "未确认前不应有 APPROVED"
"$BIN" --state-dir "$S" --approve no-such-skill >/dev/null 2>&1 && fail "未知技能应拒绝 approve"
ok "exec 失败 → Pitfall 经验 + 修复技能草稿（gate=hold:feedback，未确认无 APPROVED）"

# 3) 修复验证：规则改为 exit 0 后 3 次成功 → gate=pass；人工确认 → Active；再次失败 → 自动失效
S=$W/cycle
{
  row 1 goal.rule.fixme 'sensor=uptime_s op=> threshold=0 for_s=0 cooldown_s=0 action=exec arg=exit 3' 'goald:rule-add'
  row 2 goal.event.fixme 'fired sensor=uptime_s value=1 op=> threshold=0 action=exec exit=3 ok=0 fired=1' 'rule fixme fired (value=1)' system
  row 3 goal.rule.fixme 'removed' 'goald:rule-remove'
  row 4 goal.rule.fixme 'sensor=uptime_s op=> threshold=0 for_s=0 cooldown_s=0 action=exec arg=exit 0' 'goald:rule-add'
  row 5 goal.event.fixme 'fired sensor=uptime_s value=1 op=> threshold=0 action=exec exit=0 ok=1 fired=1' 'rule fixme fired (value=1)' system
  row 6 goal.event.fixme 'fired sensor=uptime_s value=1 op=> threshold=0 action=exec exit=0 ok=1 fired=2' 'rule fixme fired (value=1)' system
  row 7 goal.event.fixme 'fired sensor=uptime_s value=1 op=> threshold=0 action=exec exit=0 ok=1 fired=3' 'rule fixme fired (value=1)' system
} > "$S.ledger"
mkdir -p "$S"
OUT=$("$BIN" --state-dir "$S" --ledger "$S.ledger")
echo "$OUT" | grep -q 'SKILL name=aos-fix-goal-exec-fixme subject=goal.exec.fixme status=draft risk=low success=3 failure=1 streak=3 gate=hold:attribution approved=0 invalidated=0 will_invalidate=none' || fail "修复验证后摘要不符（门②待人确认）: $OUT"
echo "$OUT" | grep -q 'EXPERIENCE .* kind=success subject=goal.exec.fixme layer=insight lifecycle=candidate' || fail "缺成功经验: $OUT"
"$BIN" --state-dir "$S" --ledger "$S.ledger" --apply >/dev/null
"$BIN" --state-dir "$S" --ledger "$S.ledger" --approve aos-fix-goal-exec-fixme | grep -q 'DISTILL_APPROVE name=aos-fix-goal-exec-fixme status=active approved=1 reopened=0' || fail "approve 输出不符"
grep -q '^status: active$' "$S/skills-drafts/aos-fix-goal-exec-fixme/SKILL.md" || fail "approve 后非 active"
grep -q '^approved_at: ' "$S/skills-drafts/aos-fix-goal-exec-fixme/APPROVED" || fail "APPROVED 内容不符"
OUT=$("$BIN" --state-dir "$S" --ledger "$S.ledger")
echo "$OUT" | grep -q 'SKILL name=aos-fix-goal-exec-fixme .* status=active .* gate=pass approved=1 invalidated=0 will_invalidate=none' || fail "确认后摘要不符: $OUT"
ok "修复后 3 次成功 gate=pass → 人工 APPROVED → Active"

# 再次失败（第 2 次失败 > MAX_FAILURE=1）→ 自动失效 + 经验降权
{
  cat "$S.ledger"
  row 8 goal.rule.fixme 'removed' 'goald:rule-remove'
  row 9 goal.rule.fixme 'sensor=uptime_s op=> threshold=0 for_s=0 cooldown_s=0 action=exec arg=exit 7' 'goald:rule-add'
  row 10 goal.event.fixme 'fired sensor=uptime_s value=1 op=> threshold=0 action=exec exit=7 ok=0 fired=1' 'rule fixme fired (value=1)' system
} > "$S.ledger2"
OUT=$("$BIN" --state-dir "$S" --ledger "$S.ledger2")
echo "$OUT" | grep -q 'SKILL name=aos-fix-goal-exec-fixme .* status=retired .* failure=2 .* gate=hold:feedback approved=1 invalidated=1 will_invalidate=too_many_failures' || fail "自动失效摘要不符: $OUT"
echo "$OUT" | grep -q 'EXPERIENCE .* kind=success subject=goal.exec.fixme layer=insight lifecycle=downweighted' || fail "成功经验未降权: $OUT"
"$BIN" --state-dir "$S" --ledger "$S.ledger2" --apply | grep -q 'DISTILL_APPLY .* active=0 retired=1 invalidated_now=1' || fail "失效 apply 不符"
grep -q '^reason: too_many_failures$' "$S/skills-drafts/aos-fix-goal-exec-fixme/INVALIDATED" || fail "INVALIDATED 原因不符"
grep -q '^status: retired$' "$S/skills-drafts/aos-fix-goal-exec-fixme/SKILL.md" || fail "失效后 SKILL.md 非 retired"
grep -q '"event":"auto_invalidate","name":"aos-fix-goal-exec-fixme","reason":"too_many_failures"' "$S/mind/distill.jsonl" || fail "distill.jsonl 缺自动失效审计"
# 幂等：再 apply 不重复计 invalidated_now
"$BIN" --state-dir "$S" --ledger "$S.ledger2" --apply | grep -q 'invalidated_now=0' || fail "重复 apply 不应再次失效"
# 人工重开：--approve 清除 INVALIDATED 并恢复 active
"$BIN" --state-dir "$S" --ledger "$S.ledger2" --approve aos-fix-goal-exec-fixme | grep -q 'reopened=1' || fail "重开应 reopened=1"
[ ! -e "$S/skills-drafts/aos-fix-goal-exec-fixme/INVALIDATED" ] || fail "重开后 INVALIDATED 未清除"
grep -q '^status: active$' "$S/skills-drafts/aos-fix-goal-exec-fixme/SKILL.md" || fail "重开后非 active"
ok "失败>1 自动失效（retired/INVALIDATED/经验降权/审计）→ 人工重开 active"

# 4) 规则删除 → rule_removed 失效 + 成功经验 retired
S=$W/removed
{
  row 1 goal.rule.gone 'sensor=uptime_s op=> threshold=0 for_s=0 cooldown_s=0 action=exec arg=exit 0' 'goald:rule-add'
  row 2 goal.event.gone 'fired sensor=uptime_s value=1 op=> threshold=0 action=exec exit=0 ok=1 fired=1' 'rule gone fired (value=1)' system
  row 3 goal.event.gone 'fired sensor=uptime_s value=1 op=> threshold=0 action=exec exit=0 ok=1 fired=2' 'rule gone fired (value=1)' system
  row 4 goal.event.gone 'fired sensor=uptime_s value=1 op=> threshold=0 action=exec exit=0 ok=1 fired=3' 'rule gone fired (value=1)' system
  row 5 goal.rule.gone 'removed' 'goald:rule-remove'
  row 6 goal.event.gone 'fired sensor=uptime_s value=1 op=> threshold=0 action=exec exit=4 ok=0 fired=4' 'rule gone fired (value=1)' system
} > "$S.ledger"
mkdir -p "$S"
OUT=$("$BIN" --state-dir "$S" --ledger "$S.ledger")
echo "$OUT" | grep -q 'SKILL name=aos-fix-goal-exec-gone .* status=retired .* will_invalidate=rule_removed' || fail "删除规则失效摘要不符: $OUT"
echo "$OUT" | grep -q 'EXPERIENCE .* kind=success subject=goal.exec.gone layer=insight lifecycle=retired' || fail "删除规则成功经验应 retired: $OUT"
"$BIN" --state-dir "$S" --ledger "$S.ledger" --apply >/dev/null
grep -q '^reason: rule_removed$' "$S/skills-drafts/aos-fix-goal-exec-gone/INVALIDATED" || fail "rule_removed 原因不符"
ok "规则删除 → rule_removed 失效（成功经验 retired）"

# 5) 通用点分路径：3 次成功 + 1 次回滚 → 主题技能草稿 + 回滚 pitfall
S=$W/generic
{
  row 1 theme.package 'Nord' 'user requested' agent
  row 2 theme.package 'Dracula' 'user requested' agent
  row 3 theme.package 'Gruvbox' 'user requested' agent
  row 4 theme.package 'Nord' 'rollback to generation 1' agent
} > "$S.ledger"
mkdir -p "$S"
OUT=$("$BIN" --state-dir "$S" --ledger "$S.ledger")
echo "$OUT" | grep -q 'DISTILL_SUMMARY .* experiences=2 skills=1' || fail "通用路径摘要不符: $OUT"
echo "$OUT" | grep -q 'EXPERIENCE .* kind=pitfall subject=theme.package layer=reflection lifecycle=candidate' || fail "缺回滚 pitfall: $OUT"
echo "$OUT" | grep -q 'SKILL name=aos-theme-package subject=theme.package status=draft risk=low success=3 failure=1 .* gate=hold:feedback' || fail "主题草稿门判定不符（有回滚→门①hold:feedback）: $OUT"
"$BIN" --state-dir "$S" --ledger "$S.ledger" --apply >/dev/null
grep -q '^trigger: \[换主题, 切换主题, 改主题, 主题, theme\]$' "$S/skills-drafts/aos-theme-package/SKILL.md" || fail "主题 trigger 不符"
grep -q '"verdict":"rollback"' "$S/mind/experiences.jsonl" || fail "缺 rollback 证据"
# 无回滚的干净路径：3 次成功 → 门② hold:attribution → 人工确认 → gate=pass active
S2=$W/clean
{ row 1 theme.package 'Nord' 'user requested' agent; row 2 theme.package 'Dracula' 'user requested' agent; row 3 theme.package 'Gruvbox' 'user requested' agent; } > "$S2.ledger"
mkdir -p "$S2"
OUT=$("$BIN" --state-dir "$S2" --ledger "$S2.ledger")
echo "$OUT" | grep -q 'SKILL name=aos-theme-package subject=theme.package status=draft risk=low success=3 failure=0 .* gate=hold:attribution approved=0' || fail "干净路径门判定不符: $OUT"
"$BIN" --state-dir "$S2" --ledger "$S2.ledger" --apply >/dev/null
"$BIN" --state-dir "$S2" --approve aos-theme-package >/dev/null
OUT=$("$BIN" --state-dir "$S2" --ledger "$S2.ledger")
echo "$OUT" | grep -q 'SKILL name=aos-theme-package .* status=active .* gate=pass approved=1' || fail "主题技能确认后 gate 不符: $OUT"
ok "通用路径 3 成功(+回滚 pitfall/门①；无回滚→门②→确认 gate=pass active)"

# 6) 高风险拒绝提升 + 人工 --invalidate
S=$W/risk
mkdir -p "$S/skills-drafts/risky"
printf -- '---\nname: risky\ndescription: x\nrisk: high\nstatus: draft\n---\n' > "$S/skills-drafts/risky/SKILL.md"
"$BIN" --state-dir "$S" --approve risky >/dev/null 2>&1 && fail "高风险技能不应允许 approve"
[ ! -e "$S/skills-drafts/risky/APPROVED" ] || fail "高风险拒绝后不应留下 APPROVED"
"$BIN" --state-dir "$S" --ledger "$W/empty.ledger" --apply >/dev/null 2>&1 || true
# 人工失效：对已有技能 --invalidate 写 INVALIDATED + retired + 审计
"$BIN" --state-dir "$W/clean" --invalidate aos-theme-package --why 'manual check' | grep -q 'DISTILL_INVALIDATE name=aos-theme-package status=retired why=manual check' || fail "手动 invalidate 输出不符"
grep -q '^status: retired$' "$W/clean/skills-drafts/aos-theme-package/SKILL.md" || fail "手动失效后非 retired"
grep -q '"event":"invalidate","name":"aos-theme-package","reason":"manual check"' "$W/clean/mind/distill.jsonl" || fail "distill.jsonl 缺手动失效审计"
ok "高风险拒绝提升 + 人工 --invalidate"

# 7) G4 服役回流：skill: WillPatch 归因服役计数；跨 60s 任务聚簇 → tasks=2 generalized=1
S=$W/svc
{
  row 1 theme.package 'Nord' 'user requested' agent
  row 2 theme.package 'Dracula' 'user requested' agent
  row 3 theme.package 'Gruvbox' 'user requested' agent
  row 10 theme.package 'Nord' 'skill:aos-theme-package' agent
  row 80 theme.package 'Dracula' 'skill:aos-theme-package' agent
} > "$S.ledger"
mkdir -p "$S"
"$BIN" --state-dir "$S" --ledger "$S.ledger" --apply >/dev/null
"$BIN" --state-dir "$S" --approve aos-theme-package >/dev/null
OUT=$("$BIN" --state-dir "$S" --ledger "$S.ledger" --apply)
echo "$OUT" | grep -q 'SKILL name=aos-theme-package .* status=active .* svc=2/0 tasks=2 gen=1' || fail "服役回流摘要不符: $OUT"
grep -q '^service_success: 2$' "$S/skills-drafts/aos-theme-package/SKILL.md" || fail "frontmatter 缺 service_success"
grep -q '^service_failure: 0$' "$S/skills-drafts/aos-theme-package/SKILL.md" || fail "frontmatter 缺 service_failure"
grep -q '^tasks: 2$' "$S/skills-drafts/aos-theme-package/SKILL.md" || fail "frontmatter 缺 tasks"
grep -q '^generalized: 1$' "$S/skills-drafts/aos-theme-package/SKILL.md" || fail "泛化标志未置位"
# 服役回流不得污染训练统计与经验（skillsvc subject 不生成草稿/经验）
OUT2=$("$BIN" --state-dir "$S" --ledger "$S.ledger")
echo "$OUT2" | grep -q 'skills=1' || fail "skillsvc subject 产生多余技能: $OUT2"
echo "$OUT2" | grep -q 'aos-skillsvc' && fail "skillsvc 泄漏为技能名"
ok "G4 服役回流：归因 2/0 tasks=2 generalized=1，训练统计无污染"

# 8) G4 服役降级/自愈：最近一次服役失败 → hold:service；再成功 → active + service_recovered 审计
{
  row 1 theme.package 'Nord' 'user requested' agent
  row 2 theme.package 'Dracula' 'user requested' agent
  row 3 theme.package 'Gruvbox' 'user requested' agent
  row 10 theme.package 'Nord' 'skill:aos-theme-package' agent
  row 11 theme.package 'Nord' 'rollback to generation 10' agent
} > "$S.ledger"
OUT=$("$BIN" --state-dir "$S" --ledger "$S.ledger" --apply)
echo "$OUT" | grep -q 'SKILL name=aos-theme-package .* status=hold:service .* svc=1/1' || fail "服役降级摘要不符: $OUT"
echo "$OUT" | grep -q 'DISTILL_APPLY .* held=1' || fail "服役降级 held 计数不符: $OUT"
grep -q '^status: hold:service$' "$S/skills-drafts/aos-theme-package/SKILL.md" || fail "SKILL.md 非 hold:service"
grep -q '"event":"service_degraded","name":"aos-theme-package"' "$S/mind/distill.jsonl" || fail "缺 service_degraded 审计"
# 幂等：hold:service 状态下重跑不重复审计
N1=$(grep -c 'service_degraded' "$S/mind/distill.jsonl")
"$BIN" --state-dir "$S" --ledger "$S.ledger" --apply >/dev/null
N2=$(grep -c 'service_degraded' "$S/mind/distill.jsonl")
[ "$N1" = "$N2" ] || fail "hold:service 重跑重复审计"
# 自愈：最近一次服役成功 → 回 active + service_recovered
row 20 theme.package 'Gruvbox' 'skill:aos-theme-package' agent >> "$S.ledger"
OUT=$("$BIN" --state-dir "$S" --ledger "$S.ledger" --apply)
echo "$OUT" | grep -q 'SKILL name=aos-theme-package .* status=active .* svc=2/1' || fail "服役自愈摘要不符: $OUT"
grep -q '"event":"service_recovered","name":"aos-theme-package"' "$S/mind/distill.jsonl" || fail "缺 service_recovered 审计"
ok "G4 服役降级 hold:service → 自愈 active（审计去重）"

echo "DISTILL_TEST_RESULT: PASS"

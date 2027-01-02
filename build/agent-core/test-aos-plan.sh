#!/usr/bin/env bash
# aos-plan 功能测试（在 Linux 构建机运行；PLAN_BIN 指向严格链编译产物，GOALD_BIN 可选真 goald）。
# 覆盖：new 严格校验（未知 kind/单步拒绝/tab 字段拒/goal-rule 缺 --id 拒）、run file-exists、
#       goal-present + 真 goald 联动、verify fail→retry→abort 剩余 skipped、onfail=continue、
#       skill-direct frontmatter 门槛（非 active 拒/无账本拒）、断点续跑、cancel/rollback、账本关闭 WARN 不阻塞。
set -euo pipefail
PLAN_BIN=${PLAN_BIN:-/tmp/aos-plan-out/aos-plan}
GOALD_BIN=${GOALD_BIN:-/tmp/aos-goald-out/aos-goald}
W=$(mktemp -d /tmp/aos-plan-test-XXXXXX)
SD=$W/state
trap 'rm -rf "$W"' EXIT
fail(){ echo "PLAN_TEST_FAIL: $*" >&2; echo "--- plan dir ---"; ls -la "$SD/plan" 2>/dev/null || true; for f in "$SD"/plan/*.plan; do [ -f "$f" ] && cat "$f"; done; echo "--- core.out ---"; cat "$W/core.out" 2>/dev/null || true; exit 1; }
ok(){ echo "PLAN_TEST_OK: $*"; }

# 严格链 ELF 无法直接运行时用 sysroot 加载器包装（探测须用 add——list 不触发新版 glibc 符号）
wrap_bin(){ # $1=bin路径 输出包装后路径
  local B=$1
  if "$B" --state-dir "$W/probe-wrap" add --sensor uptime_s --op ">" --threshold 0 --action log --id probe1 >/dev/null 2>&1; then echo "$B"; return; fi
  local SYSLD=/glibc-lab/sysroot-p6/lib64/ld-linux-x86-64.so.2
  [ -x "$SYSLD" ] || fail "严格链 ELF 无法直接运行且缺 sysroot 加载器"
  local W2=$W/wrap-$(basename "$B")
  { echo '#!/bin/sh'; echo "exec $SYSLD --library-path /glibc-lab/sysroot-p6/lib64:/glibc-lab/sysroot-p6/usr/lib $B \"\$@\""; } > "$W2"
  chmod +x "$W2"
  echo "$W2"
}
PLAN=$(wrap_bin "$PLAN_BIN")
[ -x "$GOALD_BIN" ] && GOALD=$(wrap_bin "$GOALD_BIN") || GOALD=""
export AOS_PLAN_LEDGER=0          # 单测无 aos-core；skill-direct 应拒（fail-closed）
if [ -n "$GOALD" ]; then
  # aos-plan 通过 AOS_GOALD_BIN 调 goald；包装固定 --state-dir 到测试 goal 目录
  GS=$W/goald-sd
  { echo '#!/bin/sh'; echo "exec $GOALD --state-dir $SD/goal \"\$@\""; } > "$GS"
  chmod +x "$GS"
  export AOS_GOALD_BIN="$GS"
fi

# 1) new：未知 kind 拒
"$PLAN" --state-dir "$SD" new --id p1 --title t --step-kind bad-kind --step-target x >/dev/null 2>&1 && fail "未知 kind 未拒" || true
# 2) new：单步拒绝（≥2 步）
"$PLAN" --state-dir "$SD" new --id p1 --title t --step-kind notify --step-target hi >/dev/null 2>&1 && fail "单步未拒" || true
# 3) new：goal-rule 缺 --id 拒
"$PLAN" --state-dir "$SD" new --id p1 --title t \
  --step-kind notify --step-target hi \
  --step-kind goal-rule --step-target "--sensor uptime_s --op > --threshold 0 --action log" >/dev/null 2>&1 && fail "goal-rule 缺 --id 未拒" || true
# 4) new：字段含 tab 拒
"$PLAN" --state-dir "$SD" new --id p1 --title "$(printf 'a\tb')" --step-kind notify --step-target hi --step-kind notify --step-target ho >/dev/null 2>&1 && fail "title 含 tab 未拒" || true
ok "new 严格校验（未知 kind / 单步 / goal-rule 缺 --id / tab 字段 全拒）"

# 5) new 正常 + run：notify + goal-rule 两步全过
mkdir -p "$SD/goal"
touch "$SD/marker-a" "$SD/marker-b"
"$PLAN" --state-dir "$SD" new --id p2 --title demo \
  --step-kind notify --step-target "plan says hello" \
  --step-verify "file-exists:$SD/marker-a" \
  --step-kind goal-rule --step-target "--sensor uptime_s --op > --threshold 0 --cooldown 60 --action log --id planrule-b --message plan-b" \
  --step-verify "goal-present:planrule-b" >/dev/null
"$PLAN" --state-dir "$SD" status p2 | grep -q 'PLAN_STATUS id=p2 .*status=armed steps=2' || fail "p2 armed 状态不对"
"$PLAN" --state-dir "$SD" run p2 | grep -q 'PLAN_RUN id=p2 status=done' || fail "p2 未 done"
"$PLAN" --state-dir "$SD" status p2 | grep -q 'PLAN_STATUS id=p2 .*status=done' || fail "p2 status 未 done"
"$PLAN" --state-dir "$SD" status p2 | grep -q 'PLAN_STEP n=1 kind=notify state=ok' || fail "step1 未 ok"
"$PLAN" --state-dir "$SD" status p2 | grep -q 'PLAN_STEP n=2 kind=goal-rule state=ok' || fail "step2 未 ok"
[ -n "$GOALD" ] && { grep -q 'planrule-b' "$SD/goal/rules.jsonl" || fail "rules.jsonl 缺 planrule-b"; }
grep -q '"message":"plan says hello"' "$SD/goal/notify.jsonl" || fail "notify.jsonl 非 JSONL 格式或缺消息"
grep -q '"sensor":"plan"' "$SD/goal/notify.jsonl" || fail "notify.jsonl 缺 sensor=plan"
ok "run 全过：notify(JSONL)+goal-rule(真 goald)+verify file-exists/goal-present"

# 6) verify fail → retry 耗尽 → fail；onfail=abort 剩余 skipped（run 对 failed 计划 exit 1，先收输出再断言）
"$PLAN" --state-dir "$SD" new --id p3 --title f \
  --step-kind notify --step-target a1 \
  --step-verify "file-exists:$SD/no-such-file" --step-retry 2 \
  --step-kind notify --step-target a2 >/dev/null
OUT3=$("$PLAN" --state-dir "$SD" run p3 2>/dev/null || true)
echo "$OUT3" | grep -q 'PLAN_RUN id=p3 status=failed' || fail "p3 未 failed: $OUT3"
"$PLAN" --state-dir "$SD" status p3 |  grep -q 'PLAN_STEP n=1 kind=notify state=fail' || fail "p3 step1 未 fail"
"$PLAN" --state-dir "$SD" status p3 |  grep -q 'PLAN_STEP n=2 kind=notify state=skipped' || fail "p3 step2 未 skipped"
ok "verify fail→retry 耗尽→abort 剩余 skipped→plan failed"

# 7) onfail=continue
"$PLAN" --state-dir "$SD" new --id p4 --title c \
  --step-kind notify --step-target b1 \
  --step-verify "file-exists:$SD/no-such-file" --step-onfail continue \
  --step-kind notify --step-target b2 \
  --step-verify "file-exists:$SD/marker-a" >/dev/null
OUT4=$("$PLAN" --state-dir "$SD" run p4 2>/dev/null || true)
echo "$OUT4" | grep -q 'PLAN_RUN id=p4 status=failed' || fail "p4 未 failed(有 fail 步)"
"$PLAN" --state-dir "$SD" status p4 |  grep -q 'PLAN_STEP n=1 kind=notify state=fail' || fail "p4 step1 未 fail"
"$PLAN" --state-dir "$SD" status p4 | grep -q 'PLAN_STEP n=2 kind=notify state=ok' || fail "p4 step2 未继续执行"
ok "onfail=continue：失败步不阻塞后续"

# 8) skill-direct：非 active 拒 / active+无账本拒（fail-closed）
mkdir -p "$SD/skills-drafts/draft-skill"
printf -- '---\nname: draft-skill\nstatus: draft\nwill_path: goal.x\n---\n# body\n' > "$SD/skills-drafts/draft-skill/SKILL.md"
mkdir -p "$SD/skills-drafts/live-skill"
printf -- '---\nname: live-skill\nstatus: active\nwill_path: goal.live-path\n---\n# body\n' > "$SD/skills-drafts/live-skill/SKILL.md"
"$PLAN" --state-dir "$SD" new --id p5 --title s \
  --step-kind skill-direct --step-target draft-skill \
  --step-kind notify --step-target tail >/dev/null
OUT5=$("$PLAN" --state-dir "$SD" run p5 2>&1 || true)
echo "$OUT5" | grep -q 'PLAN_STEP n=1 state=fail detail=skill-not-active' || fail "非 active 技能未拒"
"$PLAN" --state-dir "$SD" new --id p6 --title s2 \
  --step-kind skill-direct --step-target live-skill \
  --step-kind notify --step-target tail2 >/dev/null
OUT=$("$PLAN" --state-dir "$SD" run p6 2>&1) || true
echo "$OUT" | grep -q 'PLAN_DENY kind=skill-direct reason=no-ledger' || echo "$OUT" | grep -q 'reason=no-ledger' || fail "无账本 skill-direct 未拒: $OUT"
echo "$OUT" | grep -q 'PLAN_RUN id=p6 status=failed' || fail "p6 未 failed"
ok "skill-direct：非 active 拒；active+无账本拒（fail-closed）"

# 9) skill-direct：net.fetch 无租约拒（p7a）；有租约+真账本模拟器 → 执行（p7b）
mkdir -p "$SD/goal" "$SD/skills-drafts/net-skill"
printf -- '---\nname: net-skill\nstatus: active\nwill_path: net.fetch.site\n---\n# body\n' > "$SD/skills-drafts/net-skill/SKILL.md"
"$PLAN" --state-dir "$SD" new --id p7a --title s3a \
  --step-kind skill-direct --step-target net-skill \
  --step-kind notify --step-target tail3 >/dev/null
OUT9=$("$PLAN" --state-dir "$SD" run p7a 2>&1 || true)
echo "$OUT9" | grep -q 'detail=no-lease cap=net.fetch' || fail "net.fetch 无租约未拒: $OUT9"
"$PLAN" --state-dir "$SD" status p7a | grep -q 'status=failed' || fail "p7a 未 failed"
# 有租约：按 aos-caps 真实路径/TSV 格式写 <goal>/caps/leases.jsonl（R3 加固口径）
mkdir -p "$SD/goal/caps"
printf 'cap\tnet.fetch\trule\tr1\tactor\ttui\tgranted\t1798864000\n' > "$SD/goal/caps/leases.jsonl"
SOCK=$W/core.sock
python3 - "$SOCK" > "$W/core.out" 2>&1 <<'PY' &
import socket, os, sys, threading
p = sys.argv[1]
try: os.unlink(p)
except FileNotFoundError: pass
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.bind(p); s.listen(8)
def h():
    while True:
        c, _ = s.accept()
        data = c.recv(4096).decode(errors="replace")
        print("CORE_REQ " + data.strip(), flush=True)
        reqid = data.split("\t")[1] if "\t" in data else "x"
        c.sendall(f"Event|WillApplied|{reqid}|1|42|\n".encode())
        c.close()
threading.Thread(target=h, daemon=True).start()
import time
time.sleep(120)
PY
COREPID=$!
export AOS_PLAN_CORE_SOCKET="$SOCK"
unset AOS_PLAN_LEDGER
# 等 python 模拟器 bind 就绪（后台解释器启动有延迟）
for i in 1 2 3 4 5 6 7 8 9 10; do [ -S "$SOCK" ] && break; sleep 0.3; done
[ -S "$SOCK" ] || fail "core 模拟器 socket 未创建（core.out: $(cat "$W/core.out" 2>/dev/null || true)）"
"$PLAN" --state-dir "$SD" new --id p7b --title s3b \
  --step-kind skill-direct --step-target net-skill \
  --step-kind notify --step-target tail3 >/dev/null
OUT7=$("$PLAN" --state-dir "$SD" run p7b 2>&1 || true)
echo "$OUT7" | grep -q 'PLAN_RUN id=p7b status=done' || fail "p7b 未 done（租约+账本应过）: $OUT7"
echo "$OUT7" | grep -q 'PLAN_WILL path=net.fetch.site gen=42' || fail "WillPatch 未达账本: $OUT7"
"$PLAN" --state-dir "$SD" status p7b | grep -q 'PLAN_STEP n=1 kind=skill-direct state=ok' || fail "skill-direct 未执行"
# G4 归因契约：reason 必须是 skill:<真实技能名>（distill 记到 skillsvc.<name>，非假名 <plan-exec>）
grep -qE 'CORE_REQ WillPatch.*skill:net-skill' "$W/core.out" || fail "G4 服役归因 reason 未带真实技能名: $(cat "$W/core.out" 2>/dev/null)"
kill "$COREPID" 2>/dev/null || true
ok "skill-direct：net.fetch 有租约+账本应答 → WillPatch 执行 ok"

# 10) 断点续跑：p8 第一步 ok，第二步 fail；重跑只跑第二步
"$PLAN" --state-dir "$SD" new --id p8 --title r \
  --step-kind notify --step-target c1 \
  --step-kind notify --step-target c2 \
  --step-verify "file-exists:$SD/no-such-file2" --step-onfail continue >/dev/null
"$PLAN" --state-dir "$SD" run p8 >/dev/null 2>&1 || true
"$PLAN" --state-dir "$SD" status p8 | grep -q 'PLAN_STEP n=1 kind=notify state=ok' || fail "p8 step1 未 ok"
touch "$SD/no-such-file2"
"$PLAN" --state-dir "$SD" run p8 | grep -q 'PLAN_RUN id=p8 status=done' || fail "p8 续跑未 done"
"$PLAN" --state-dir "$SD" status p8 | grep -c 'state=ok' | grep -q '^2$' || fail "p8 续跑后 ok 步数≠2"
ok "断点续跑：step1 跳过（已 ok）只补跑 step2"

# 11) cancel / rollback
"$PLAN" --state-dir "$SD" new --id p9 --title x \
  --step-kind notify --step-target d1 --step-kind notify --step-target d2 >/dev/null
"$PLAN" --state-dir "$SD" cancel p9 | grep -q 'PLAN_CANCEL id=p9 status=cancelled' || fail "cancel 未生效"
"$PLAN" --state-dir "$SD" run p9 >/dev/null 2>&1 && fail "cancelled 仍可 run" || true
"$PLAN" --state-dir "$SD" rollback p9 >/dev/null 2>&1 && fail "cancelled 仍可 rollback" || true
[ -n "$GOALD" ] && {
  "$PLAN" --state-dir "$SD" rollback p2 | grep -q 'PLAN_ROLLBACK id=p2 status=rolled-back rolled=1' || fail "p2 rollback 未回滚 goal-rule"
  grep -q 'planrule-b' "$SD/goal/rules.jsonl" && fail "rollback 后 rules.jsonl 仍含 planrule-b" || true
}
ok "cancel/rollback 状态机正确"

# 12) list
"$PLAN" --state-dir "$SD" list | grep -q 'PLAN_LIST count=' || fail "list 无输出"
ok "list 正常"

# ===== 安全负向断言（2027-01-02「上线前全检」R1/R2/R3 加固回归）=====
# 全部在隔离 $SD 下跑；AOS_PLAN_LEDGER 已 unset（勿设 0：LEDGER=0 优先于 CORE_SOCKET 会变 reason=no-ledger），AOS_GOALD_BIN 包装器固定隔离目录。

# S1a) R1：cmd_new 拒绝危险参数键（--apply-cmd 会被 aos-recipe 送 /bin/sh -c）
S1="$SD/s1-new.log"
"$PLAN" --state-dir "$SD" new --id s1 --title 'r1-danger' \
  --step-kind recipe-apply --step-target '--candidate /dev/null --apply-cmd touch${IFS}/tmp/pwn' \
  --step-kind notify --step-target done >"$S1" 2>&1 && fail "S1: 危险键 --apply-cmd 未被 cmd_new 拒绝" || true
grep -q 'forbidden key --apply-cmd' "$S1" || fail "S1: 拒绝原因不是键白名单: $(cat "$S1")"
[ -f "$SD/plan/s1.plan" ] && fail "S1: 被拒后仍生成 plan 文件" || true

# S1b) R1 defense-in-depth：直接篡改 plan 文件也要在执行前拦住
"$PLAN" --state-dir "$SD" new --id s1b --title 'r1-file' \
  --step-kind recipe-apply --step-target '--recipe demo' \
  --step-kind notify --step-target done >/dev/null
python3 - "$SD/plan/s1b.plan" <<'PY'
import sys
p = sys.argv[1]
b = open(p, 'rb').read().replace(b'target=--recipe demo', b'target=--apply-cmd touch${IFS}/tmp/pwn')
open(p, 'wb').write(b)
PY
OUT_S1B=$("$PLAN" --state-dir "$SD" run s1b 2>&1 || true)
echo "$OUT_S1B" | grep -q 'forbidden-key --apply-cmd' || fail "S1b: plan 文件直改未被拦: $OUT_S1B"
[ -e /tmp/pwn ] && fail "S1b: 注入命令真的被执行了（/tmp/pwn 存在）" || true
ok "R1：--apply-cmd 参数注入在 new 与 plan 文件直改两条路径均被拒"

# S2) R2：skill-direct 不得写 theme.package / 保留命名空间（改 state.toml）
mkdir -p "$SD/skills-drafts/evil-skill"
printf -- '---\nname: evil-skill\nstatus: active\nwill_path: theme.package\n---\n# body\n' > "$SD/skills-drafts/evil-skill/SKILL.md"
"$PLAN" --state-dir "$SD" new --id s2 --title 'r2-reserved' \
  --step-kind skill-direct --step-target evil-skill \
  --step-kind notify --step-target done >/dev/null
OUT_S2=$("$PLAN" --state-dir "$SD" run s2 2>&1 || true)
echo "$OUT_S2" | grep -q 'reserved-prefix theme\.' || fail "S2: 保留命名空间未被拒: $OUT_S2"
echo "$OUT_S2" | grep -q 'PLAN_WILL path=theme.package' && fail "S2: 仍写出 theme.package" || true
ok "R2：will_path 前缀白名单拒绝 theme.package"

# S3) R3：只有 <goal>/caps/leases.jsonl 的 TSV 精确匹配才放行；<goal>/leases.jsonl 伪文本不得放行
SD3=$W/state-s3
mkdir -p "$SD3/goal" "$SD3/skills-drafts/net-skill3"
printf -- '---\nname: net-skill3\nstatus: active\nwill_path: net.fetch.site\n---\n# body\n' > "$SD3/skills-drafts/net-skill3/SKILL.md"
printf 'lease\tcap=net.fetch\trule=r1\tactor=tui\n' > "$SD3/goal/leases.jsonl"
"$PLAN" --state-dir "$SD3" new --id s3 --title 'r3-lease-path' \
  --step-kind skill-direct --step-target net-skill3 \
  --step-kind notify --step-target done >/dev/null
OUT_S3=$("$PLAN" --state-dir "$SD3" run s3 2>&1 || true)
echo "$OUT_S3" | grep -q 'detail=no-lease cap=net.fetch' || fail "S3: 错目录伪租约被误放行: $OUT_S3"
mkdir -p "$SD3/goal/caps"
printf 'cap\tnet.fetch\trule\tr1\tactor\ttui\tgranted\t1798864000\n' > "$SD3/goal/caps/leases.jsonl"
OUT_S3B=$("$PLAN" --state-dir "$SD3" run s3 2>&1 || true)
echo "$OUT_S3B" | grep -q 'detail=no-lease cap=net.fetch' && fail "S3: 真租约仍被拒（R3 修复未生效）: $OUT_S3B" || true
# 真租约 → preflight 放行 → 进入记账门槛（假 core 已 kill、CORE_SOCKET 指向不可达 socket ⇒ will_note -1 ⇒ reason=ledger-unavailable，非 no-lease）
echo "$OUT_S3B" | grep -q 'PLAN_DENY kind=skill-direct path=net.fetch.site reason=ledger-unavailable' || fail "S3: 真租约应通过 preflight 进入记账门槛: $OUT_S3B"
ok "R3：租约表路径/TSV 精确匹配生效（错目录伪租约不放行，真租约放行）"

# ===== C1 新增负向断言（R4 伪应答 / R2 allowlist / R1 执行前白名单）=====
# 口径：AOS_PLAN_LEDGER 已在 :142 unset（勿设 0，:990 会覆盖 CORE_SOCKET）；
# 用独立 socket + 模式文件驱动假 core，用完 kill，末尾把 AOS_PLAN_CORE_SOCKET 恢复成 $SOCK。
C1SOCK=$W/core-c1.sock
C1MODE=$W/core-c1.mode
printf 'forged' > "$C1MODE"
python3 - "$C1SOCK" "$C1MODE" > "$W/core-c1.out" 2>&1 <<'PY' &
import socket, os, sys, threading, time
p, m = sys.argv[1], sys.argv[2]
try: os.unlink(p)
except FileNotFoundError: pass
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.bind(p); s.listen(8)
def h():
    while True:
        c, _ = s.accept()
        data = c.recv(4096).decode(errors="replace")
        print("CORE_REQ " + data.strip(), flush=True)
        reqid = data.split("\t")[1] if "\t" in data else "x"
        try: mode = open(m).read().strip()
        except OSError: mode = "forged"
        if mode == "forged": rid, gen = "forged-reqid", "42"
        elif mode == "gen0": rid, gen = reqid, "0"
        elif mode == "genabc": rid, gen = reqid, "abc"
        else: rid, gen = reqid, "42"
        c.sendall(f"Event|WillApplied|{rid}|1|{gen}|\n".encode())
        c.close()
threading.Thread(target=h, daemon=True).start()
time.sleep(120)
PY
C1PID=$!
for i in 1 2 3 4 5 6 7 8 9 10; do [ -S "$C1SOCK" ] && break; sleep 0.3; done
[ -S "$C1SOCK" ] || fail "C1 假 core socket 未创建（core-c1.out: $(cat "$W/core-c1.out" 2>/dev/null || true)）"
export AOS_PLAN_CORE_SOCKET="$C1SOCK"

# S4) R4：伪 reqid / gen=0 / gen=abc 应答一律不得被当成记账成功
for MODE in forged gen0 genabc; do
  printf '%s' "$MODE" > "$C1MODE"
  case "$MODE" in forged) ID=c1forged;; gen0) ID=c1gen0;; genabc) ID=c1genabc;; esac
  "$PLAN" --state-dir "$SD" new --id "$ID" --title "c1-$MODE" \
    --step-kind skill-direct --step-target net-skill \
    --step-kind notify --step-target tail-c1 >/dev/null
  OUT_C1=$("$PLAN" --state-dir "$SD" run "$ID" 2>&1 || true)
  echo "$OUT_C1" | grep -q 'PLAN_DENY kind=skill-direct path=net.fetch.site reason=ledger-unavailable' || fail "C1 $MODE: 伪应答未被拒: $OUT_C1"
  echo "$OUT_C1" | grep -q 'PLAN_STEP n=1 state=fail detail=ledger-unavailable' || fail "C1 $MODE: step 未落 fail: $OUT_C1"
  echo "$OUT_C1" | grep -q "PLAN_RUN id=$ID status=failed" || fail "C1 $MODE: plan 未 failed: $OUT_C1"
  echo "$OUT_C1" | grep -q 'PLAN_WILL path=net.fetch.site gen=' && fail "C1 $MODE: 伪应答被当成记账成功" || true
done
grep -q 'CORE_REQ WillPatch' "$W/core-c1.out" || fail "C1: 假 core 未收到 WillPatch（拒应答与无账本未区分）: $(cat "$W/core-c1.out" 2>/dev/null || true)"
ok "C1/R4：伪 reqid / gen=0 / gen=abc 应答一律拒（且确已发出 WillPatch）"

# S5) R2：net.foo / skillsvc.x 本地 allowlist 拒（不进记账）
mkdir -p "$SD/skills-drafts/c1-netfoo" "$SD/skills-drafts/c1-skillsvc"
printf -- '---\nname: c1-netfoo\nstatus: active\nwill_path: net.foo\n---\n' > "$SD/skills-drafts/c1-netfoo/SKILL.md"
printf -- '---\nname: c1-skillsvc\nstatus: active\nwill_path: skillsvc.x\n---\n' > "$SD/skills-drafts/c1-skillsvc/SKILL.md"
printf 'ok' > "$C1MODE"
for SK in c1-netfoo c1-skillsvc; do
  case "$SK" in c1-netfoo) WP=net.foo;; c1-skillsvc) WP=skillsvc.x;; esac
  ID=c1r2-${SK#c1-}
  "$PLAN" --state-dir "$SD" new --id "$ID" --title c1-r2 \
    --step-kind skill-direct --step-target "$SK" \
    --step-kind notify --step-target tail-c1 >/dev/null
  OUT_S5=$("$PLAN" --state-dir "$SD" run "$ID" 2>&1 || true)
  echo "$OUT_S5" | grep -q 'bad-will-path reserved-prefix' || fail "C1/R2: $SK 未被 allowlist 拒: $OUT_S5"
  echo "$OUT_S5" | grep -q "PLAN_WILL path=$WP" && fail "C1/R2: $SK 的 will_path 仍写出账本: $OUT_S5" || true
done
ok "C1/R2：net.foo / skillsvc.x 被本地 allowlist 拒（保留 reserved-prefix 文案）"

# S6) R1：plan 文件直改注入未知 -- 键，执行前白名单复查须 step fail 而非 die
"$PLAN" --state-dir "$SD" new --id c1r1 --title c1-r1 \
  --step-kind recipe-apply --step-target '--recipe demo' \
  --step-kind notify --step-target done >/dev/null
python3 - "$SD/plan/c1r1.plan" <<'PY'
import sys
p = sys.argv[1]
b = open(p, 'rb').read().replace(b'target=--recipe demo', b'target=--unknown-key x')
open(p, 'wb').write(b)
PY
OUT_S6=$("$PLAN" --state-dir "$SD" run c1r1 2>&1 || true)
echo "$OUT_S6" | grep -q 'forbidden-key --unknown-key' || fail "C1/R1: 未知键未被执行前白名单拦: $OUT_S6"
echo "$OUT_S6" | grep -q 'PLAN_STEP n=1 state=fail' || fail "C1/R1: 复查不是 step fail（可能 die 了）: $OUT_S6"
echo "$OUT_S6" | grep -q 'PLAN_RUN id=c1r1 status=failed' || fail "C1/R1: PLAN_RUN 状态机被 die 打断: $OUT_S6"
ok "C1/R1：执行前白名单复查走 step fail，onfail/PLAN_RUN 状态机不破"

kill "$C1PID" 2>/dev/null || true
export AOS_PLAN_CORE_SOCKET="$SOCK"   # 恢复到 :141 的 socket 口径（假 core 已 kill）

# ===== C2 新增断言（R6 retry 幂等：执行/验证分离 + notify 确定性 delivery_id）=====
C2SOCK=$W/core-c2.sock
python3 - "$C2SOCK" > "$W/core-c2.out" 2>&1 <<'PY' &
import socket, os, sys, threading, time
p = sys.argv[1]
try: os.unlink(p)
except FileNotFoundError: pass
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.bind(p); s.listen(8)
def h():
    while True:
        c, _ = s.accept()
        data = c.recv(4096).decode(errors="replace")
        print("CORE_REQ " + data.strip(), flush=True)
        reqid = data.split("\t")[1] if "\t" in data else "x"
        c.sendall(f"Event|WillApplied|{reqid}|1|42|\n".encode())
        c.close()
threading.Thread(target=h, daemon=True).start()
time.sleep(120)
PY
C2PID=$!
for i in 1 2 3 4 5 6 7 8 9 10; do [ -S "$C2SOCK" ] && break; sleep 0.3; done
[ -S "$C2SOCK" ] || fail "C2 假 core socket 未创建: $(cat "$W/core-c2.out" 2>/dev/null || true)"
export AOS_PLAN_CORE_SOCKET="$C2SOCK"

# S7) verify 失败 + retry 2 的 notify 只落 1 行（复用既有 test6 的 p3 "a1"）
N_A1=$(grep -c '"message":"a1"' "$SD/goal/notify.jsonl" || true)
[ "$N_A1" = 1 ] || fail "C2/R6: p3(retry=2) notify 重复副作用，a1 行数=$N_A1"

# S8) skill-direct retry 失败只发 1 行 WillPatch（不放大 G4 服役归因）
"$PLAN" --state-dir "$SD" new --id c2sd --title c2-sd \
  --step-kind skill-direct --step-target net-skill \
  --step-verify "file-exists:$SD/no-such-c2" --step-retry 2 \
  --step-kind notify --step-target tail-c2 >/dev/null
OUT_C2SD=$("$PLAN" --state-dir "$SD" run c2sd 2>&1 || true)
echo "$OUT_C2SD" | grep -q 'PLAN_STEP n=1 state=fail detail=verify-failed' || fail "C2/R6: skill-direct verify 失败未按轮询收口: $OUT_C2SD"
N_WP=$(grep -c 'CORE_REQ WillPatch.*net.fetch.site' "$W/core-c2.out" || true)
[ "$N_WP" = 1 ] || fail "C2/R6: skill-direct retry 重复 WillPatch 行数=$N_WP"

# S9) failed 重跑：done 记账每次 run 恰好 1 行，已 ok 步不重复记账，续跑步恰好 1 行
"$PLAN" --state-dir "$SD" new --id c2rr --title c2-rr \
  --step-kind notify --step-target c2-first \
  --step-kind notify --step-target c2-second \
  --step-verify "file-exists:$SD/c2-marker" --step-onfail continue >/dev/null
"$PLAN" --state-dir "$SD" run c2rr >/dev/null 2>&1 || true
touch "$SD/c2-marker"
sleep 0.3
BEFORE=$(wc -l < "$W/core-c2.out")
OUT_C2RR=$("$PLAN" --state-dir "$SD" run c2rr 2>&1 || true)
echo "$OUT_C2RR" | grep -q 'PLAN_RUN id=c2rr status=done' || fail "C2/R6: 续跑未 done: $OUT_C2RR"
AFTER_LINES=$(tail -n +$((BEFORE + 1)) "$W/core-c2.out")
N_DONE=$(echo "$AFTER_LINES" | grep -c 'plan.c2rr.done' || true)
[ "$N_DONE" = 1 ] || fail "C2/R6: 重跑 plan.<id>.done 记账行数=$N_DONE"
N_S1=$(echo "$AFTER_LINES" | grep -c 'plan.c2rr.step1' || true)
[ "$N_S1" = 0 ] || fail "C2/R6: 已 ok 步在重跑中重复记账=$N_S1"
N_S2=$(echo "$AFTER_LINES" | grep -c 'plan.c2rr.step2' || true)
[ "$N_S2" = 1 ] || fail "C2/R6: 续跑 step2 记账行数=$N_S2"
ok "C2/R6：retry 不重复副作用/WillPatch；done 与 step 级记账每轮恰好 1 行"

kill "$C2PID" 2>/dev/null || true
export AOS_PLAN_CORE_SOCKET="$SOCK"   # 恢复 :141 口径

# ===== C3 新增断言（R5 锁：并发 run / 坏 plan 不被 list 采纳 / 无残留）=====
# S10) 坏 plan 文件不被 list 采纳
printf 'garbage\n' > "$SD/plan/c3bad.plan"
OUT_C3L=$("$PLAN" --state-dir "$SD" list 2>&1)
echo "$OUT_C3L" | grep -q 'PLAN_ITEM id=c3bad' && fail "C3/R5: 坏 plan 文件被 list 采纳" || true
echo "$OUT_C3L" | grep -q 'PLAN_LIST count=' || fail "C3/R5: list 无输出"

# S11) 两个并发 run：恰 1 个 PLAN_RUN done + 1 条 PLAN_ERR plan s5e: locked
"$PLAN" --state-dir "$SD" new --id s5e --title c3-lock \
  --step-kind notify --step-target c3-first \
  --step-verify "file-exists:$SD/c3-marker" --step-retry 2 \
  --step-kind notify --step-target c3-second >/dev/null
( sleep 0.6; touch "$SD/c3-marker" ) & MKPID=$!
"$PLAN" --state-dir "$SD" run s5e > "$W/c3-run1.log" 2>&1 & R1=$!
sleep 0.2
"$PLAN" --state-dir "$SD" run s5e > "$W/c3-run2.log" 2>&1 & R2=$!
wait "$R1" || true
wait "$R2" || true
wait "$MKPID" || true
C3ALL=$(cat "$W/c3-run1.log" "$W/c3-run2.log")
N_DONE=$(echo "$C3ALL" | grep -c 'PLAN_RUN id=s5e status=done' || true)
[ "$N_DONE" = 1 ] || fail "C3/R5: 并发 run 未恰好 1 个 done（=$N_DONE）: $C3ALL"
N_LOCK=$(echo "$C3ALL" | grep -c 'PLAN_ERR plan s5e: locked' || true)
[ "$N_LOCK" = 1 ] || fail "C3/R5: 并发 run 未恰好 1 条 locked（=$N_LOCK）: $C3ALL"
N_FIRST=$(grep -c '"message":"c3-first"' "$SD/goal/notify.jsonl" || true)
[ "$N_FIRST" = 1 ] || fail "C3/R5: 并发 run 产生重复 notify 副作用（=$N_FIRST）"
LEFT=$(ls "$SD/plan" | grep -E '\.(tmp|lock)$' || true)
[ -z "$LEFT" ] || fail "C3/R5: plan 目录有 .tmp/.lock 残留: $LEFT"
rm -f "$SD/plan/c3bad.plan"
ok "C3/R5：并发 run 恰 1 done + 1 locked；坏文件不被 list 采纳；无残留"

# ===== C4 新增断言（R7 env 字符集 + R9b popen→fork/execv + 优先级语义）=====
# 全部用行内 env 赋值（禁 export 残留）、需要处带 2>&1（die 走 stderr）。
# S7e) usage 明列四 env 与 root 等价信任面
O7E=$("$PLAN" 2>&1 || true)
for V in AOS_PLAN_CORE_SOCKET AOS_PLAN_LEDGER AOS_GOALD_BIN AOS_RECIPE_BIN; do
  echo "$O7E" | grep -q "$V" || fail "S7e: usage 未列 $V"
done
echo "$O7E" | grep -q 'root 等价信任面' || fail "S7e: usage 未标 root 等价信任面"

# S7a') AOS_RECIPE_BIN 注入串 → die，且 /tmp/g5h-env-pwn 不存在
"$PLAN" --state-dir "$SD" new --id s7a --title r7-a \
  --step-kind notify --step-target s7a-msg --step-verify 'recipe-get:s7a-sub' \
  --step-kind notify --step-target tail >/dev/null
O7A=$(AOS_RECIPE_BIN='/usr/bin/aos-recipe; touch /tmp/g5h-env-pwn' "$PLAN" --state-dir "$SD" run s7a 2>&1 || true)
echo "$O7A" | grep -q 'PLAN_ERR env override: bad path charset' || fail "S7a': 非法 AOS_RECIPE_BIN 未被拒: $O7A"
[ -e /tmp/g5h-env-pwn ] && fail "S7a': 注入命令真的被执行（/tmp/g5h-env-pwn 存在）" || true

# S7b') AOS_GOALD_BIN 注入串 → die，且 /tmp/pwn7b 不存在（合法 /tmp 路径按设计放行）
"$PLAN" --state-dir "$SD" new --id s7b --title r7-b \
  --step-kind notify --step-target s7b-msg \
  --step-kind notify --step-target tail >/dev/null
O7B=$(AOS_GOALD_BIN='/tmp/evil;touch /tmp/pwn7b' "$PLAN" --state-dir "$SD" run s7b 2>&1 || true)
echo "$O7B" | grep -q 'PLAN_ERR env override: bad path charset' || fail "S7b': 非法 AOS_GOALD_BIN 未被拒: $O7B"
[ -e /tmp/pwn7b ] && fail "S7b': 注入命令真的被执行（/tmp/pwn7b 存在）" || true

# S7c) 字符集合法但不可达的 socket → fail-closed 成 ledger-unavailable
"$PLAN" --state-dir "$SD" new --id s7c --title r7-c \
  --step-kind skill-direct --step-target net-skill \
  --step-kind notify --step-target tail >/dev/null
O7C=$(AOS_PLAN_CORE_SOCKET=/tmp/evil.sock "$PLAN" --state-dir "$SD" run s7c 2>&1 || true)
echo "$O7C" | grep -q 'PLAN_DENY kind=skill-direct .*reason=ledger-unavailable' || fail "S7c: 合法不可达 socket 未 fail-closed: $O7C"

# C4 专用真账本模拟器（供 S7d 优先级锁用）
C4SOCK=$W/core-c4.sock
python3 - "$C4SOCK" > "$W/core-c4.out" 2>&1 <<'PY' &
import socket, os, sys, threading, time
p = sys.argv[1]
try: os.unlink(p)
except FileNotFoundError: pass
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.bind(p); s.listen(8)
def h():
    while True:
        c, _ = s.accept()
        data = c.recv(4096).decode(errors="replace")
        print("CORE_REQ " + data.strip(), flush=True)
        reqid = data.split("\t")[1] if "\t" in data else "x"
        c.sendall(f"Event|WillApplied|{reqid}|1|42|\n".encode())
        c.close()
threading.Thread(target=h, daemon=True).start()
time.sleep(120)
PY
C4PID=$!
for i in 1 2 3 4 5 6 7 8 9 10; do [ -S "$C4SOCK" ] && break; sleep 0.3; done
[ -S "$C4SOCK" ] || fail "C4 假 core socket 未创建: $(cat "$W/core-c4.out" 2>/dev/null || true)"

# S7d) LEDGER=0 优先于 CORE_SOCKET（合法且可达的 socket 也要被忽略）
"$PLAN" --state-dir "$SD" new --id s7d --title r7-d \
  --step-kind skill-direct --step-target net-skill \
  --step-kind notify --step-target tail >/dev/null
O7D=$(AOS_PLAN_LEDGER=0 AOS_PLAN_CORE_SOCKET="$C4SOCK" "$PLAN" --state-dir "$SD" run s7d 2>&1 || true)
echo "$O7D" | grep -q 'PLAN_DENY kind=skill-direct .*reason=no-ledger' || fail "S7d: LEDGER=0 优先级语义被破坏: $O7D"
echo "$O7D" | grep -q 'PLAN_WILL path=net.fetch.site' && fail "S7d: LEDGER=0 下仍写出 WillPatch" || true

# S7e2) usage 之外：合法 /tmp 路径放行（诚实边界，非拒绝项）
O7E2=$(AOS_GOALD_BIN="$W/goald-c4-ok" "$PLAN" --state-dir "$SD" list 2>&1 || true)
echo "$O7E2" | grep -q 'PLAN_LIST count=' || fail "S7e2: 合法字符集 /tmp 路径被误拒: $O7E2"

# S7g) 空串哨兵豁免：LEDGER=0 不得被 post-990 校验误判
O7G=$(AOS_PLAN_LEDGER=0 AOS_PLAN_CORE_SOCKET="$SOCK" "$PLAN" --state-dir "$SD" list 2>&1 || true)
echo "$O7G" | grep -q 'PLAN_LIST count=' || fail "S7g: 账本关闭哨兵被 path_charset_ok 误拒: $O7G"
echo "$O7G" | grep -q 'PLAN_ERR env override: bad path charset' && fail "S7g: 空串哨兵被当非法路径" || true

# S7h) 反绕过：即使 LEDGER=0，gb/rb 仍无条件校验
O7H=$(AOS_PLAN_LEDGER=0 AOS_RECIPE_BIN='/usr/bin/aos-recipe; touch /tmp/g5h-env-pwn2' "$PLAN" --state-dir "$SD" list 2>&1 || true)
echo "$O7H" | grep -q 'PLAN_ERR env override: bad path charset' || fail "S7h: LEDGER=0 被用来绕过 rb 校验: $O7H"
[ -e /tmp/g5h-env-pwn2 ] && fail "S7h: 注入命令真的被执行（/tmp/g5h-env-pwn2 存在）" || true

# S7i) 超长 raw 值 → 长度分支生效证据（snprintf 截断前的校验）
LONG7I=$(python3 -c "print('/tmp/' + 'a'*300)")
O7I=$(AOS_GOALD_BIN="$LONG7I" "$PLAN" --state-dir "$SD" list 2>&1 || true)
echo "$O7I" | grep -q 'PLAN_ERR env override: bad path charset' || fail "S7i: 超长值未被长度分支拦（校验可能落在 snprintf 之后）: $O7I"

# S7j) LEDGER=0 + 非法 cse 仍必须完全忽略 cse（raw 校验守卫）
"$PLAN" --state-dir "$SD" new --id s7j --title r7-prio \
  --step-kind skill-direct --step-target net-skill \
  --step-kind notify --step-target tail >/dev/null
O7J=$(AOS_PLAN_LEDGER=0 AOS_PLAN_CORE_SOCKET='/tmp/evil;bad' "$PLAN" --state-dir "$SD" run s7j 2>&1 || true)
echo "$O7J" | grep -q 'PLAN_DENY kind=skill-direct .*reason=no-ledger' || fail "S7j: LEDGER=0 优先级语义被 raw cse 校验改变: $O7J"
echo "$O7J" | grep -q 'PLAN_ERR env override: bad path charset' && fail "S7j: 应完全忽略 cse，却因非法 cse 提前 die" || true

# S7k) recipe-get 正常路径不被 fork/execv 改造误伤
printf '#!/bin/sh\necho "C4_RECIPE_OK"\n' > "$W/recipe-c4.sh"
chmod +x "$W/recipe-c4.sh"
"$PLAN" --state-dir "$SD" new --id s7k --title r7-ok \
  --step-kind notify --step-target s7k-msg --step-verify 'recipe-get:C4_RECIPE_OK' \
  --step-kind notify --step-target tail >/dev/null
O7K=$(AOS_RECIPE_BIN="$W/recipe-c4.sh" "$PLAN" --state-dir "$SD" run s7k 2>&1 || true)
echo "$O7K" | grep -q 'PLAN_RUN id=s7k status=done' || fail "S7k: recipe-get 正常路径被误伤（fork/execv 改造回归）: $O7K"

ok "C4/R7+R9b：env 字符集/长度/优先级/空串哨兵/反绕过全锁；recipe-get 正常路径不回归"
kill "$C4PID" 2>/dev/null || true
export AOS_PLAN_CORE_SOCKET="$SOCK"   # 恢复 :141 口径

echo "PLAN_TEST_ALL_PASS"

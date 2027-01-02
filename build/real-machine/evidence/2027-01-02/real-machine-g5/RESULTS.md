# 包 G5 真机实证结果（2027-01-02，root@192.168.31.102 严格链）

## 原始诊断行（G5RM_*，三次远端检查脚本 stdout 原样）

G5RM_ELF=2c6ffc41f0b0a2f6858e4aac480f2fbd5d4a9e6a46d32a238aee9405aae94977  /usr/bin/aos-plan 72fe2dc311089beb7b6f23a7fca8c4326a007d1d7711bf68207903e3af1c5f04  /usr/bin/aos-core 3af4c57e641021a37e26075aca62045c0a0793658ccfae9984f5e6b1d01ea400  /usr/bin/aos-agent-chat 928e3f1cc257bd0d34ee855487b7bc85e704ab41711afa573de4799b6dadb56d  /usr/bin/aos-desktop 
G5RM_MANIFEST=LEDGER_VERIFY_PASS entries=21
G5RM_LIST_INIT=PLAN_LIST count=0 
G5RM_NEW=PLAN_NEW id=rmg5ok steps=2
G5RM_RUN=PLAN_WILL path=plan.rmg5ok.step1 gen=23 PLAN_STEP n=1 state=ok attempts=1 PLAN_WILL path=plan.rmg5ok.step2 gen=25 PLAN_STEP n=2 state=ok attempts=1 PLAN_WILL path=plan.rmg5ok.done gen=26 PLAN_RUN id=rmg5ok status=done 
G5RM_STATUS=PLAN_STATUS id=rmg5ok title=rmg5-ok status=done steps=2 PLAN_STEP n=1 kind=notify state=ok ts=1798863193 verify=file-exists:/var/lib/aos/will.jsonl onfail=abort PLAN_STEP n=2 kind=goal-rule state=ok ts=1798863193 verify=goal-present:rmg5rule onfail=abort 
G5RM_NOTIFY=1
G5RM_RULE=1
G5RM_BAD_RUN=PLAN_WILL path=plan.rmg5bad.step1 gen=28 PLAN_STEP n=1 state=ok attempts=1 PLAN_WILL path=plan.rmg5bad.step2 gen=29 PLAN_STEP n=2 state=fail detail=verify-failed verify=file-exists:/no/such/g5rm PLAN_WILL path=plan.rmg5bad.done gen=30 PLAN_RUN id=rmg5bad status=failed 
G5RM_BAD_STATUS=status=failed
G5RM_ROLLBACK=PLAN_ROLLBACK_STEP n=1 action=none (notify not reversible) PLAN_WILL path=plan.rmg5bad.rollback gen=31 PLAN_ROLLBACK id=rmg5bad status=rolled-back rolled=0 skipped=1 
G5RM_CANCEL=PLAN_WILL path=plan.rmg5can.cancel gen=33 PLAN_CANCEL id=rmg5can status=cancelled 
G5RM_SVC_RUN=PLAN_WILL path=plan.rmg5svc.probe gen=35 PLAN_WILL path=plan.rmg5svc.step1 gen=36 PLAN_STEP n=1 state=ok attempts=1 PLAN_WILL path=plan.rmg5svc.step2 gen=37 PLAN_STEP n=2 state=ok attempts=1 PLAN_WILL path=plan.rmg5svc.done gen=38 PLAN_RUN id=rmg5svc status=done 
G5RM_SVC_ROW=1
G5RM_LEDGER_ROWS=16
G5RM_LIST=PLAN_ITEM id=rmg5ok status=done steps=2 title=rmg5-ok PLAN_ITEM id=rmg5svc status=done steps=2 title=rmg5-svc PLAN_ITEM id=rmg5can status=cancelled steps=2 title=rmg5-cancel PLAN_ITEM id=rmg5bad status=rolled-back steps=3 title=rmg5-bad PLAN_LIST count=4 
G5RM_VERIFY=LEDGER_VERIFY_PASS entries=38
G5RM_DISTILL=SKILL name=aos-fix-goal-exec-rm-g4 subject=goal.exec.rm-g4 status=active risk=low success=3 failure=1 streak=3 gate=pass approved=1 invalidated=0 will_invalidate=none svc=4/1 tasks=2 gen=0 
G5RM_CHECK_DONE=1

G5RM_LEASES=CAP_LEASE cap=net.fetch rule=rm-g6-net actor=root granted=1798805704 
G5RM_HTTP=NET_DENY reason=no-lease cap=net.fetch rule=web actor=agent
G5RM_FETCH_BYTES=0
G5RM_SNAP1=163193ba2142ba45d88ad00970a56a157df519171380988d2ba548029076cb2a  /run/aos/desktop-snap.ppm 
G5RM_SNAP2=4017fc1936afc67c103a94c2d95db2468f323c16c4551e2aeb29b66fe7fb0c13  /run/aos/desktop-snap.ppm 
G5RM_DESKTOP_STATE=active
G5RM_VERIFY=LEDGER_VERIFY_PASS entries=40

G5RM_GRANT=CAP_GRANT cap=net.fetch rule=web actor=agent refcount=2 idempotent=0 
G5RM_HTTP=NET_FETCH ok=1 status=200 bytes=136829 truncated=0 ms=379 enc=gzip scheme=https
G5RM_FETCH_BYTES=136829
G5RM_VERIFY=LEDGER_VERIFY_PASS entries=42

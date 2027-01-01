# 包 G4 真机实证结果（2027-01-01，root@192.168.31.102 严格链）

G4RM_MANIFEST=LEDGER_VERIFY_PASS entries=5（初始）
ELF sha：aos-distill 6212de2b47fea89b… / aos-tui e884ecce3d00d253… /
aos-comp-headless c939e1451d40e14d… / aos-agent-chat 1e28d69bdfa38613…
清单自校：AOS_TUI_NETWORK_MANIFEST 45/45 ": OK" + AOS_STRICT_INFERENCE_MANIFEST 4/4 ": OK"
（busybox sha256sum -c）

训练：
G4RM_DRAFT=status=draft
G4RM_VERIFIED=success=3 failure=1 streak=3 gate=hold:attribution
DISTILL_APPROVE name=aos-fix-goal-exec-rm-g4 status=active approved=1 reopened=0
G4RM_FRONT_STATUS=active

服役回流（aos-tools willpatch，core sock /run/aos/aos-core.sock）：
G4RM_SVC1=WILLPATCH_PASS Event|WillApplied|rmsg4s1|1|13|
G4RM_ROW=1（账本 reason=skill:aos-fix-goal-exec-rm-g4 行数）
G4RM_SVC1_AT=svc=1/0 tasks=1 gen=0
G4RM_SVC2=WILLPATCH_PASS Event|WillApplied|rmsg4s2|1|14|（间隔 65s，跨任务）
G4RM_GEN=service_success: 2 service_failure: 0 tasks: 2 generalized: 1

降级/自愈：
G4RM_SVC3=WILLPATCH_PASS Event|WillApplied|rmsg4s3|1|15|
G4RM_ROLL=WILLROLLBACK_PASS Event|WillApplied|rmsg4rb2|1|16|（回滚至 gen15）
G4RM_DEGRADED=status=hold:service|hold:service
G4RM_DEG_AUDIT=1（service_degraded 审计）
G4RM_SVC4=WILLPATCH_PASS Event|WillApplied|rmsg4s4|1|17|
G4RM_RECOVER=status=active|active
G4RM_REC_AUDIT=1（service_recovered 审计）

账本与回归：
G4RM_VERIFY=LEDGER_VERIFY_PASS entries=19
CAP_GRANT cap=net.fetch rule=rm-g4 actor=agent refcount=1
G4RM_HTTP=NET_FETCH ok=1 status=200 bytes=145239 truncated=0 ms=132 enc=gzip scheme=https
桌面：SIGUSR1 两帧 /run/aos/desktop-snap*.ppm 各 12,288,017 B，sha 不同（自转）；
NIGHT ATLAS 全要素（见 g4-snap-2560x1600.png）

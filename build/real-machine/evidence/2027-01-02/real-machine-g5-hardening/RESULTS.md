# 包 G5 加固 T02 真机证据原始行（2027-01-02，严格链 192.168.31.102）

以下为多次 ssh 诊断命令的原始输出按执行顺序拼接；未改写数值，仅合并展示。
被测 ELF 基线在部署前后分别自证（上线版 `2c6ffc41…4977` / 加固版 `918f3b19…2ee0`）。

## [1] 部署前基线（旧件）

```
=== plan ===
-rwxr-xr-x    1 root     root         40528 Jan  2 04:12 /usr/bin/aos-plan
=== unit ===
18:ExecStart=/bin/sh -c '/usr/bin/aos-comp-headless --backend headless >>/var/log/aos/comp.log 2>&1 & CPID=$!; /usr/bin/aos-agent-chat >>/var/log/aos/chat.log 2>&1 & APID=$!; wait $CPID $APID'
=== manifest ===
-rw-r--r--    1 root     root          4495 Jan  2 04:12 /AOS_TUI_NETWORK_MANIFEST.txt
1d35c05f24e070021080dcae5faeb4c6f8fe77ef69960c851c2cc8b89a71ce37  usr/lib/systemd/system/aos-agent-runtime.service
2c6ffc41f0b0a2f6858e4aac480f2fbd5d4a9e6a46d32a238aee9405aae94977  usr/bin/aos-plan
=== service ===
active
=== 运行时进程 ===
729: /bin/sh -c /usr/bin/aos-comp-headless --backend headless >>/var/log/aos/comp.log 2>&1 & CPID=$!; /usr/bin/aos-agent-chat >>/var/log/aos/chat.log 2>&1 & APID=$!; wait $CPID $APID
730: /usr/bin/aos-comp-headless --backend headless
731: /usr/bin/aos-agent-chat
=== RestartSec/Type ===
Type=simple
Restart=always
RestartSec=2
```

## [2] 逐字节中转校验（构建机 → 本地 → 真机 /tmp）

```
918f3b19a6b036fe4e2f9b81dace779dfe5bb9b9f0520011a81cdc0aaae82ee0  /tmp/g5h-aos-plan
8c966a60724430f6a05fa8462e5c4e428b2524abfb3f0534c4b600ea005fb342  /tmp/new-agent-runtime.service
=== 暂存 sha ===
918f3b19a6b036fe4e2f9b81dace779dfe5bb9b9f0520011a81cdc0aaae82ee0  /tmp/g5h-aos-plan
8c966a60724430f6a05fa8462e5c4e428b2524abfb3f0534c4b600ea005fb342  /tmp/g5h-agent-runtime.service
=== 基线 sha（busybox） ===
2c6ffc41f0b0a2f6858e4aac480f2fbd5d4a9e6a46d32a238aee9405aae94977  /usr/bin/aos-plan
1d35c05f24e070021080dcae5faeb4c6f8fe77ef69960c851c2cc8b89a71ce37  /usr/lib/systemd/system/aos-agent-runtime.service
=== 清单行数 ===
       46 /AOS_TUI_NETWORK_MANIFEST.txt
       46 /AOS_TUI_NETWORK_PATHS.txt
        4 /AOS_STRICT_INFERENCE_MANIFEST.txt
```

## [3] 文件级增量部署 2 件 + 清单重算自校 + 重启

```
=== 0) 备份旧件 ===
2c6ffc41f0b0a2f6858e4aac480f2fbd5d4a9e6a46d32a238aee9405aae94977  /tmp/g5h-backup/aos-plan
1d35c05f24e070021080dcae5faeb4c6f8fe77ef69960c851c2cc8b89a71ce37  /tmp/g5h-backup/aos-agent-runtime.service
=== 1) 落位 2 件 ===
918f3b19a6b036fe4e2f9b81dace779dfe5bb9b9f0520011a81cdc0aaae82ee0  /usr/bin/aos-plan
8c966a60724430f6a05fa8462e5c4e428b2524abfb3f0534c4b600ea005fb342  /usr/lib/systemd/system/aos-agent-runtime.service
=== 2) 重算 46 项清单 ===
       46 /AOS_TUI_NETWORK_PATHS.txt
       46 /AOS_TUI_NETWORK_MANIFEST.txt
        4 /AOS_STRICT_INFERENCE_MANIFEST.txt
       96 total
=== 3) 自校 46/46 + 4/4 ===
46
usr/bin/aos-strict-inference: OK
usr/lib/systemd/system/aos-inference.service: OK
etc/aos/opencode-engine.json: OK
etc/aos/inference/model-manifest.json: OK
=== 4) 新 2 行 ===
8c966a60724430f6a05fa8462e5c4e428b2524abfb3f0534c4b600ea005fb342  usr/lib/systemd/system/aos-agent-runtime.service
918f3b19a6b036fe4e2f9b81dace779dfe5bb9b9f0520011a81cdc0aaae82ee0  usr/bin/aos-plan
=== 5) daemon-reload + restart ===
ACTIVE=active
MAINPID=5525
=== 6) 新进程对 ===
5525: /bin/sh -c /usr/bin/aos-comp-headless --backend headless >>/var/log/aos/comp.log 2>&1 & CPID=$!; /usr/bin/aos-agent-chat >>/var/log/aos/chat.log 2>&1 & APID=$!; while kill -0 $CPID 2>/dev/null && kill -0 $APID 2>/dev/null; do sleep 1; done; exit 1
5526: /usr/bin/aos-comp-headless --backend headless
5527: /usr/bin/aos-agent-chat
```

## [4] unit 双进程缺陷修复动态实证（T02 核心）

（进程行中 `...` 为省略 ExecStart 完整串，完整原文见 [3]「6) 新进程对」；其余行逐字原样。）

```
=== BEFORE ===
ACTIVE=active MAINPID=5525
  5525: /bin/sh -c ... while kill -0 $CPID 2>/dev/null && kill -0 $APID 2>/dev/null; do sleep 1; done; exit 1
  5526: /usr/bin/aos-comp-headless --backend headless
  5527: /usr/bin/aos-agent-chat
=== KILL chat 5527 ===
KILL_RC=0
=== T+1 ===
ACTIVE=activating MAINPID=0
=== T+5 ===
ACTIVE=active MAINPID=6059
  6059: /bin/sh -c ... while kill -0 $CPID 2>/dev/null && kill -0 $APID 2>/dev/null; do sleep 1; done; exit 1
  6061: /usr/bin/aos-comp-headless --backend headless
  6062: /usr/bin/aos-agent-chat
=== 断言 ===
NEW_MAIN=6059 NEW_CHAT=6062 NEW_HEAD=6061
UNIT_FIX_MAINPID_CHANGED=1
UNIT_FIX_CHAT_RESTARTED=1
UNIT_FIX_HEADLESS_RESTARTED=1
UNIT_ACTIVE_FINAL=active
=== journal 重启痕迹 ===
Jan 02 04:55:32 aos-base systemd[1]: aos-agent-runtime.service: Main process exited, code=exited, status=1/FAILURE
Jan 02 04:55:32 aos-base systemd[1]: aos-agent-runtime.service: Failed with result 'exit-code'.
Jan 02 04:55:34 aos-base systemd[1]: aos-agent-runtime.service: Scheduled restart job, restart counter is at 1.
Jan 02 04:55:34 aos-base systemd[1]: Starting AOS Agent runtime (headless IPC gateway + chat backend)...
Jan 02 04:55:34 aos-base systemd[1]: Started AOS Agent runtime (headless IPC gateway + chat backend).
```

## [5] 加固行为负向 + G5 全链不回归

```
=== 基线 ===
PROBE=-rwxr-xr-x    1 root     root         16632 Jan  2 04:27 /tmp/aos-ipc-probe
fc39e9298e6c99934913642ab1bc6d6abdc7f3ee3ca5460f387d153ef8bd2f21  /tmp/aos-ipc-probe
PLAN_LIST: PLAN_LIST count=5
PLAN_FILES=5
PLAN_ROWS=20
LEDGER=LEDGER_VERIFY_PASS entries=88
NOTIFY_PLAN=7
=== R1: cmd_new 拒 --apply-cmd ===
PLAN_ERR step target: forbidden key --apply-cmd (kind=recipe-apply)
R1_PLAN_FILE=0
R1_PWN=0
=== R2: reserved-prefix theme. 拒 ===
R2_RUN=reserved-prefix theme.
R2_STATUS=status=failed
R2_THEME_WILL_DELTA=5
=== R3: 真租约 TSV 放行（net.fetch.*） ===
R3_SVC_RUN=PLAN_WILL path=net.fetch.rmhskill gen=94 PLAN_WILL path=plan.rmhsvc.step1 gen=95 PLAN_STEP n=1 state=ok attempts=1 PLAN_WILL path=plan.rmhsvc.step2 gen=96 PLAN_STEP n=2 state=ok attempts=1 PLAN_WILL path=plan.rmhsvc.done gen=97 PLAN_RUN id=rmhsvc status=done
R3_SVC_ROW=1
=== G5 正例 2 步 ===
OK_NEW=PLAN_NEW id=rmhok steps=2
OK_RUN=PLAN_WILL path=plan.rmhok.step1 gen=99 PLAN_STEP n=1 state=ok attempts=1 PLAN_WILL path=plan.rmhok.step2 gen=101 PLAN_STEP n=2 state=ok attempts=1 PLAN_WILL path=plan.rmhok.done gen=102 PLAN_RUN id=rmhok status=done
=== G5 负例 retry→failed→rollback ===
BAD_RUN=PLAN_WILL path=plan.rmhbad.step1 gen=104 PLAN_STEP n=1 state=ok attempts=1 PLAN_WILL path=plan.rmhbad.step2 gen=105 PLAN_STEP n=2 state=fail detail=verify-failed verify=file-exists:/no/such/rmh PLAN_WILL path=plan.rmhbad.done gen=106 PLAN_RUN id=rmhbad status=failed
BAD_ROLLBACK=PLAN_ROLLBACK_STEP n=1 action=none (notify not reversible) PLAN_WILL path=plan.rmhbad.rollback gen=107 PLAN_ROLLBACK id=rmhbad status=rolled-back rolled=0 skipped=1
=== cancel ===
CANCEL=PLAN_ERR plan rmhcan not found   # 首轮 new 只给 1 步被 cmd_new 拒（>=2 步约束），错误被吞
=== 汇总 ===
PLAN_LIST=PLAN_LIST count=9
LEDGER=LEDGER_VERIFY_PASS entries=107
```

cancel 补正（2 步）：

```
=== cancel 补正（new 需 >=2 步）===
PLAN_NEW id=rmhcan steps=2
CANCEL=PLAN_CANCEL id=rmhcan status=cancelled
```

口径说明（如实记录，不作判据）：`R2_THEME_WILL_DELTA=5` 变量名带 DELTA 但取的是
`grep -c` 累计计数（历史 G4 段已有 5 行 `theme.package` 账本），R2 负例前后均为 5，
即**未新增**； QEMU/单测的 `PLAN_DENY … reserved-prefix theme.` 与 `status=failed`
才是 R2 的判据。`CANCEL=PLAN_ERR plan rmhcan not found` 是首轮 `new` 只给 1 步触发
`cmd_new` 的 `plan needs >= 2 steps` 约束、错误被 `/dev/null` 吞掉所致，已补正 2 步后 PASS。

## [6] 自然语言多步解析 E2E 不回归（aos-ipc-probe → NDJSON AgentPrompt）

```
=== E2E 基线 ===
E2E_BASE_LIST=PLAN_LIST count=10
E2E_BASE_LEDGER=LEDGER_VERIFY_PASS entries=110
E2E_BASE_NOTIFY=12
E2E_BASE_PLANROWS=38
=== IPC 注入 AgentPrompt（自然语言多步）===
PROBE_SENT {"type":"AgentPrompt","text":"先提醒我 加固巡检开始，然后提醒我 加固巡检完成"}
PROBE_EVENT {"type":"WillSnapshot","request_id":0,"generation":0,"theme_package":""}
PROBE_EVENT {"type":"AgentPrompt","text":"先提醒我 加固巡检开始，然后提醒我 加固巡检完成"}
PROBE_EVENT {"type":"AgentReply","text":"已生成多步计划「先提醒我 加固巡检开始，然后提醒我 加固巡检完成」（p280d022f）：2 步（notify → notify）；交由 aos-plan 逐项执行并验证，未调用模型。\nPLAN_WILL path=plan.p280d022f.step1 gen=112\nPLAN_STEP n=1 state=ok attempts=1\nPLAN_WILL path=plan.p280d022f.step2 gen=113\nPLAN_STEP n=2 state=ok attempts=1\nPLAN_WILL path=plan.p280d022f.done gen=114\nPLAN_RUN id=p280d022f status=done"}
PROBE_EVENT {"type":"CopilotState","mode":"idle","task":"","detail":"多步计划 2 步（未调用模型）"}
=== E2E 结果 ===
E2E_LIST=PLAN_LIST count=11
E2E_LEDGER=LEDGER_VERIFY_PASS entries=114
E2E_NOTIFY=14
E2E_PLANROWS=42
=== 新计划文件与回执 ===
total 44
-rw-r--r--    1 root     root           323 Jan  2 04:56 p280d022f.plan
-rw-r--r--    1 root     root           224 Jan  2 04:56 rmhcan.plan
-rw-r--r--    1 root     root           358 Jan  2 04:56 rmhbad.plan
NEW_PLAN_ROWS={"schema_version":2,"generation":111,...,"path":"plan.p280d022f.create",...,"reason":"plan-create",...}
{"schema_version":2,"generation":112,...,"path":"plan.p280d022f.step1",...,"reason":"plan-step",...}
{"schema_version":2,"generation":113,...,"path":"plan.p280d022f.step2",...,"reason":"plan-step",...}
{"schema_version":2,"generation":114,...,"path":"plan.p280d022f.done",...,"reason":"plan-done",...}
```

（`NEW_PLAN_ROWS` 四行原文含完整 body_id / prev_hash / hash，为节省篇幅以 `...` 省略中间字段；
四行 path 与 reason 为原样。）

## [7] 桌面自转快照

```
=== 触发自转快照 ===
-rw-r--r--    1 root     root      12288017 Jan  2 05:02 /run/aos/desktop-snap.ppm
4e8019d8b9571ef9affaf62a5fdb5568b410aaa7dd8658f187e284fb75f01115  /run/aos/desktop-snap.ppm
=== 拉取 PPM ===
-rw-r--r-- 1 amyyu12 wheel 12288017 2027-01-02 13:02 /tmp/g5h-snap.ppm
4e8019d8b9571ef9affaf62a5fdb5568b410aaa7dd8658f187e284fb75f01115  /tmp/g5h-snap.ppm
```

目视（2560×1600）：NIGHT ATLAS 全要素，HISTORY 区同时出现早期 E2E 计划回执
`p45fbd151`、`NOTIFY: 巡检开始/巡检完成`、`NOTIFY: svc done`（rmhsvc）、
`NOTIFY: 加固巡检开始 / bad ok / bad fail / 加固巡检开始 / 加固巡检完成`
（rmhok 的 goal-rule 步与 p280d022f 的两次 notify），`aos>` 输入行正常。

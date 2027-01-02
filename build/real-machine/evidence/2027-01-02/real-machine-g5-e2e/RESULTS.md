# 包 G5 自然语言多步解析真机端到端实证（2027-01-02，严格链 192.168.31.102）

原始诊断行，三次 ssh 采集拼接。探针 `aos-ipc-probe`（严格链纯 libc，NEEDED 仅 libc.so.6）向
`/run/aos/aos/ipc.sock` 发 NDJSON `{"type":"AgentPrompt",...}`，由 `aos-comp-headless` 广播
`Event::AgentPrompt` 给已订阅的 `aos-agent-chat`；不注入键盘、不调 LLM、不改 rootfs 清单。

## [1/3] 前置基线 + 首条正例（被 Pitfall 拦截）

```
PROBE_SHA=fc39e9298e6c99934913642ab1bc6d6abdc7f3ee3ca5460f387d153ef8bd2f21
=== BEFORE ===
PLAN_ITEM id=rmg5can status=cancelled steps=2 title=rmg5-cancel
PLAN_ITEM id=rmg5bad status=rolled-back steps=3 title=rmg5-bad
PLAN_LIST count=4
LEDGER_BEFORE=LEDGER_VERIFY_PASS entries=56
RULES_BEFORE=1
NOTIFY_BEFORE=5
CHATLOG_BEFORE=471

E2E_PROMPT=先设规则 --sensor uptime_s --op > --threshold 0 --action log --id e2eg5rule，然后提醒我 计划完成
PROBE_SENT {"type":"AgentPrompt","text":"先设规则 --sensor uptime_s --op > --threshold 0 --action log --id e2eg5rule，然后提醒我 计划完成"}
PROBE_EVENT {"type":"WillSnapshot","request_id":0,"generation":0,"theme_package":""}
PROBE_EVENT {"type":"AgentPrompt","text":"先设规则 --sensor uptime_s --op > --threshold 0 --action log --id e2eg5rule，然后提醒我 计划完成"}
PROBE_EVENT {"type":"AgentReply","text":"上次类似操作被回滚（generation 7）。先确认再执行。原因：目标规则 rm-g4 的 exec 动作失败（exit=3 ok=0）"}
PROBE_EVENT {"type":"CopilotState","mode":"error","task":"","detail":"命中已知坑，已拦截"}
=== AFTER PLAN ===
PLAN_ITEM id=rmg5ok status=done steps=2 title=rmg5-ok
PLAN_ITEM id=rmg5svc status=done steps=2 title=rmg5-svc
PLAN_ITEM id=rmg5can status=cancelled steps=2 title=rmg5-cancel
PLAN_ITEM id=rmg5bad status=rolled-back steps=3 title=rmg5-bad
PLAN_LIST count=4
=== PLAN FILES ===
total 24
drwxr-xr-x    2 root     root          4096 Jan  2 04:13 .
drwxr-xr-x   10 aostest  aostest       4096 Jan  2 04:13 ..
-rw-r--r--    1 root     root           368 Jan  2 04:13 rmg5bad.plan
-rw-r--r--    1 root     root           227 Jan  2 04:13 rmg5can.plan
-rw-r--r--    1 root     root           374 Jan  2 04:13 rmg5ok.plan
-rw-r--r--    1 root     root           248 Jan  2 04:13 rmg5svc.plan
=== AFTER LEDGER ===
LEDGER_VERIFY_PASS entries=57
E2E_PLAN_ROWS=0            ← 脚本内 grep 引号转义失效，不作判据（见 FACTS.md）
E2E_RULE=0
=== NOTIFY TAIL ===
{"ts":1798863193,"id":"plan-rmg5bad-2","message":"bad step","sensor":"plan","op":"=","threshold":0,"action":"notify","value":0,"channel":"local","delivery_id":"dlv-plan-809-2"}
{"ts":1798863193,"id":"plan-rmg5bad-2","message":"bad step","sensor":"plan","op":"=","threshold":0,"action":"notify","value":0,"channel":"local","delivery_id":"dlv-plan-809-3"}
{"ts":1798863193,"id":"plan-rmg5svc-2","message":"svc done","sensor":"plan","op":"=","threshold":0,"action":"notify","value":0,"channel":"local","delivery_id":"dlv-plan-825-1"}
=== CHATLOG TAIL ===
2027-01-01T12:02:59.015989Z  WARN aos_agent_chat::engine: SSE 重连退避 secs=1 attempt=0
2027-01-01T14:43:21.909562Z  WARN aos_agent_chat::engine: SSE 重连退避 secs=1 attempt=0
2027-01-02T04:09:06.913634Z  WARN aos_agent_chat::engine: SSE 重连退避 secs=1 attempt=0
```

补充核对（真机单独执行）：
```
=== plan.* 账本行 ===
16
=== mind/pitfall 文件 ===
-rw-r--r--    1 root     root           358 Jan  1 14:47 distill.jsonl
-rw-r--r--    1 root     root         12763 Jan  2 04:28 experiences.jsonl
=== experiences 含 pitfall ===
{"id":"2e683b34f4d90e99","layer":"reflection","kind":"pitfall","subject":"goal.exec.rm-g4","situation":"目标规则 rm-g4 的 exec 动作失败（exit=3 ok=0）","action":"sensor=uptime_s op=> threshold=0 for_s=0 cooldown_s=0 action=exec arg=exit 0",...,"evidence":[{"generation":7,...}]}
```

## [2/3] 正例：纯中文两步（端到端 PASS）

```
E2E2_PROMPT=先提醒我 巡检开始，然后提醒我 巡检完成
PROBE_SENT {"type":"AgentPrompt","text":"先提醒我 巡检开始，然后提醒我 巡检完成"}
PROBE_EVENT {"type":"WillSnapshot","request_id":0,"generation":0,"theme_package":""}
PROBE_EVENT {"type":"AgentPrompt","text":"先提醒我 巡检开始，然后提醒我 巡检完成"}
PROBE_EVENT {"type":"AgentReply","text":"已生成多步计划「先提醒我 巡检开始，然后提醒我 巡检完成」（p45fbd151）：2 步（notify → notify）；交由 aos-plan 逐项执行并验证，未调用模型。\nPLAN_WILL path=plan.p45fbd151.step1 gen=60\nPLAN_STEP n=1 state=ok attempts=1\nPLAN_WILL path=plan.p45fbd151.step2 gen=61\nPLAN_STEP n=2 state=ok attempts=1\nPLAN_WILL path=plan.p45fbd151.done gen=62\nPLAN_RUN id=p45fbd151 status=done"}
PROBE_EVENT {"type":"CopilotState","mode":"idle","task":"","detail":"多步计划 2 步（未调用模型）"}
=== PLAN LIST ===
PLAN_ITEM id=rmg5ok status=done steps=2 title=rmg5-ok
PLAN_ITEM id=p45fbd151 status=done steps=2 title=先提醒我 巡检开始，然后提醒我 巡检完成
PLAN_ITEM id=rmg5svc status=done steps=2 title=rmg5-svc
PLAN_ITEM id=rmg5can status=cancelled steps=2 title=rmg5-cancel
PLAN_ITEM id=rmg5bad status=rolled-back steps=3 title=rmg5-bad
PLAN_LIST count=5
=== PLAN FILES ===
total 28
drwxr-xr-x    2 root     root          4096 Jan  2 04:29 .
drwxr-xr-x   10 aostest  aostest       4096 Jan  2 04:13 ..
-rw-r--r--    1 root     root           299 Jan  2 04:29 p45fbd151.plan
-rw-r--r--    1 root     root           368 Jan  2 04:13 rmg5bad.plan
-rw-r--r--    1 root     root           227 Jan  2 04:13 rmg5can.plan
-rw-r--r--    1 root     root           374 Jan  2 04:13 rmg5ok.plan
-rw-r--r--    1 root     root           248 Jan  2 04:13 rmg5svc.plan
=== LEDGER ===
LEDGER_VERIFY_PASS entries=62
E2E2_PLAN_ROWS=0           ← 同上，grep 引号转义失效，不作判据
=== NEW PLAN LEDGER ROWS ===
{"schema_version":2,"generation":37,"ts":1798863193869,"ts_kind":"abs","body_id":"3563383038633132366438373630306331306438326231386332613962343133","actor":"plan","path":"plan.rmg5svc.step2","old":"","new":"ok","reason":"plan-step","prev_hash":"b3dc9ef71b6545b8","hash":"0d27882ef6213f90"}
{"schema_version":2,"generation":38,"ts":1798863193884,"ts_kind":"abs","body_id":"3563383038633132366438373630306331306438326231386332613962343133","actor":"plan","path":"plan.rmg5svc.done","old":"","new":"done","reason":"plan-done","prev_hash":"0d27882ef6213f90","hash":"410bc5c7e75b1d41"}
{"schema_version":2,"generation":59,"ts":1798864158689,"ts_kind":"abs","body_id":"3563383038633132366438373630306331306438326231386332613962343133","actor":"plan","path":"plan.p45fbd151.create","old":"","new":"create","reason":"plan-create","prev_hash":"09b9efa28009aee8","hash":"305ec3a68adbb319"}
{"schema_version":2,"generation":60,"ts":1798864158756,"ts_kind":"abs","body_id":"3563383038633132366438373630306331306438326231386332613962343133","actor":"plan","path":"plan.p45fbd151.step1","old":"","new":"ok","reason":"plan-step","prev_hash":"305ec3a68adbb319","hash":"f31d4fef7d638c09"}
{"schema_version":2,"generation":61,"ts":1798864158771,"ts_kind":"abs","body_id":"3563383038633132366438373630306331306438326231386332613962343133","actor":"plan","path":"plan.p45fbd151.step2","old":"","new":"ok","reason":"plan-step","prev_hash":"f31d4fef7d638c09","hash":"b0496043382a03f3"}
{"schema_version":2,"generation":62,"ts":1798864158786,"ts_kind":"abs","body_id":"3563383038633132366438373630306331306438326231386332613962343133","actor":"plan","path":"plan.p45fbd151.done","old":"","new":"done","reason":"plan-done","prev_hash":"b0496043382a03f3","hash":"87be13c14a67b1ed"}
=== NOTIFY TAIL ===
{"ts":1798863193,"id":"plan-rmg5bad-2","message":"bad step","sensor":"plan","op":"=","threshold":0,"action":"notify","value":0,"channel":"local","delivery_id":"dlv-plan-809-3"}
{"ts":1798863193,"id":"plan-rmg5svc-2","message":"svc done","sensor":"plan","op":"=","threshold":0,"action":"notify","value":0,"channel":"local","delivery_id":"dlv-plan-825-1"}
{"ts":1798864158,"id":"plan-p45fbd151-1","message":"巡检开始","sensor":"plan","op":"=","threshold":0,"action":"notify","value":0,"channel":"local","delivery_id":"dlv-plan-1989-1"}
{"ts":1798864158,"id":"plan-p45fbd151-2","message":"巡检完成","sensor":"plan","op":"=","threshold":0,"action":"notify","value":0,"channel":"local","delivery_id":"dlv-plan-1989-2"}
=== CHATLOG ===
2027-01-01T12:02:59.015989Z  WARN aos_agent_chat::engine: SSE 重连退避 secs=1 attempt=0
2027-01-01T14:43:21.909562Z  WARN aos_agent_chat::engine: SSE 重连退避 secs=1 attempt=0
2027-01-02T04:09:06.913634Z  WARN aos_agent_chat::engine: SSE 重连退避 secs=1 attempt=0
```

## [3/3] 负例 fail-closed + 桌面快照

```
=== NEG CASES ===
NEG_PROMPT=先打开应用 相机，然后关掉 蓝牙
PROBE_SENT {"type":"AgentPrompt","text":"先打开应用 相机，然后关掉 蓝牙"}
PROBE_EVENT {"type":"WillSnapshot","request_id":0,"generation":0,"theme_package":""}
PROBE_EVENT {"type":"AgentPrompt","text":"先打开应用 相机，然后关掉 蓝牙"}
PROBE_EVENT {"type":"CopilotState","mode":"busy","task":"先打开应用 相机，然后关掉 蓝牙","detail":"opencode 正在处理…"}
NEG_PLAN_COUNT=5
NEG_PROMPT=先提醒我 甲，然后提醒我 乙，再提醒我 丙，接着提醒我 丁，最后提醒我 戊
PROBE_SENT {"type":"AgentPrompt","text":"先提醒我 甲，然后提醒我 乙，再提醒我 丙，接着提醒我 丁，最后提醒我 戊"}
PROBE_EVENT {"type":"WillSnapshot","request_id":0,"generation":0,"theme_package":""}
PROBE_EVENT {"type":"AgentPrompt","text":"先提醒我 甲，然后提醒我 乙，再提醒我 丙，接着提醒我 丁，最后提醒我 戊"}
PROBE_EVENT {"type":"CopilotState","mode":"busy","task":"先打开应用 相机，然后关掉 蓝牙","detail":"队列 1 条"}
NEG_PLAN_COUNT=5
=== FINAL PLAN LIST ===
PLAN_ITEM id=rmg5can status=cancelled steps=2 title=rmg5-cancel
PLAN_ITEM id=rmg5bad status=rolled-back steps=3 title=rmg5-bad
PLAN_LIST count=5
=== PLAN FILES COUNT ===
5
=== NEW PLAN FILE CONTENT ===
plan	p45fbd151	title=先提醒我 巡检开始，然后提醒我 巡检完成	created=1798864158	status=done
step	1	kind=notify	target=巡检开始	verify=none	retry=0	onfail=abort	state=ok	ts=1798864158
step	2	kind=notify	target=巡检完成	verify=none	retry=0	onfail=abort	state=ok	ts=1798864158
=== DESKTOP STATUS ===
DESKTOP_STATUS view=result msgs=2 input_len=0 model=aos-strict/SmolLM2-360M-Instruct-Q3_K_M state=ready w=2560 h=1600 nonblack_pct=40 amber_px=5915 snap=1 know_exp=28 know_skills=3 know_skills_ok=2 caps_total=17 caps_avail=16 caps_leases=3 goals=1 ledger=62 rot_deg=65 t=1798864181 reader_page=0 reader_pages=1 reader_chars=0 reader_cjk=0 reader_links=0 reader_missing=0
=== SNAPSHOT ===
DPID=742
-rw-r--r--    1 root     root      12288017 Jan  2 04:29 /run/aos/desktop-snap.ppm
3e95a013de084f03fc22bb588db10bdb43b75a5f8e08fcfcc1acd6b44006a006  /run/aos/desktop-snap.ppm
=== LEDGER FINAL ===
LEDGER_VERIFY_PASS entries=62
```

桌面 PNG（PPM → PNG，2560×1600）目视：NIGHT ATLAS 全要素（青色海岸线世界地图 / 琥珀粒子环 /
极光弧珠链 / 37 城市光点 / 顶栏模型 READY 与时钟 04:29:41 / 底部字幕带 / `aos>` 输入行），
左侧历史区同时出现「已生成多步计划（p45fbd151）：2 步（notify → notify）… PLAN_RUN
id=p45fbd151 status=done」回执、`NOTIFY: 巡检开始`、`NOTIFY: 巡检完成`，以及首条正例的
Pitfall 拦截回执。

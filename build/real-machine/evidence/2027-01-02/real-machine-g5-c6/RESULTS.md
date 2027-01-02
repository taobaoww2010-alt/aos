# G5 加固 C6 统一真机同步 — 实证结果（2027-01-02，严格链 192.168.31.102）

**结论：PASS**。五个阶段提交（C1 `898a066` / C2 `5811f6e` / C3 `2390b48` / C4 `fc9e16a` / C5 `4061172`）全部提交并统一推送 `aa42e13..4061172` 后，本轮做**唯一一次**真机同步；C1–C5 期间真机保持 `918f3b19…2ee0` 不中断、未逐阶段部署。

真机登录：`root@192.168.31.102`，公钥 `~/.ssh/id_ed25519`；sha256sum 一律 `/usr/bin/busybox sha256sum`。

## [1] 现场读基线（禁止硬编码）

```
RM_OK
PLAN_SHA=918f3b19a6b036fe4e2f9b81dace779dfe5bb9b9f0520011a81cdc0aaae82ee0
UNIT_SHA=8c966a60724430f6a05fa8462e5c4e428b2524abfb3f0534c4b600ea005fb342
MAINPID=6059
ACTIVE=active
PLANROWS=42
NOTIFY=14
ENTRIES=LEDGER_VERIFY_PASS entries=282
LIST=PLAN_LIST count=11
```
记 `B_LIST=11` / `B_ENTRIES=282` / `B_PLANROWS=42` / `B_NOTIFY=14` / `B_MAINPID=6059` / `B_PLAN_SHA=918f3b19…2ee0` / `B_UNIT_SHA=8c966a60…342`。

## [2] 备份与文件级增量替换

```
=== BACKUP SHA ===
918f3b19a6b036fe4e2f9b81dace779dfe5bb9b9f0520011a81cdc0aaae82ee0  aos-plan.bak
a417e514fc8a6d96595c7b69c004f351944d1f69298c7be1058f22ae80b649ec  AOS_TUI_NETWORK_MANIFEST.txt.bak
=== BACKUP CHECK ===
aos-plan.bak: OK
AOS_TUI_NETWORK_MANIFEST.txt.bak: OK
```
备份点 `/tmp/g5r-backup/`（另有历史 `/tmp/g5h-backup/`、`/root/pre-g5-bak/`、构建机 `/tmp/aos-plan-bak/`）。本机中转 `ssh aos-builder 'cat /tmp/aos-plan-out/aos-plan' > /tmp/aos-c6-aos-plan` → `shasum -a 256` = `9dca31f8…c02f5b` / 45,360 B，逐字节中转校验通过。

```
REMOTE_PLAN_SHA=9dca31f8a90e5ef028cdf8b981070b17b2be9066b6b322ef1cb74f424ac02f5b
REMOTE_BYTES=45360
=== 清单文件 ===
-rw-r--r--    1 root     root           405 Jan  1 10:41 /AOS_STRICT_INFERENCE_MANIFEST.txt
-rw-r--r--    1 root     root          4495 Jan  2 04:55 /AOS_TUI_NETWORK_MANIFEST.txt
-rw-r--r--    1 root     root          1459 Jan  2 04:12 /AOS_TUI_NETWORK_PATHS.txt
```
仅替换 2 件：`/usr/bin/aos-plan` + 回算产物 `/AOS_TUI_NETWORK_MANIFEST.txt`；unit 未变（`8c966a60…342`），不作为换版件。

清单回算 `( cd / && /usr/bin/busybox sha256sum $(cat /AOS_TUI_NETWORK_PATHS.txt) ) > /AOS_TUI_NETWORK_MANIFEST.txt`：
```
N46=46
N4=4
PATHS_LINES=46
MANIFEST_LINES=46
MANIFEST_PLAN=9dca31f8a90e5ef028cdf8b981070b17b2be9066b6b322ef1cb74f424ac02f5b usr/bin/aos-plan
```
46/46 + 4/4 双清单自校 OK。

## [3] daemon-reload / restart 与 unit 双进程动态实证

```
ACTIVE=active
MAINPID=11910
UNIT SHA = 8c966a60724430f6a05fa8462e5c4e428b2524abfb3f0534c4b600ea005fb342
11910 root  /bin/sh -c ... while kill -0 $CPID ... ; exit 1
11911 root  /usr/bin/aos-comp-headless --backend headless
11912 root  /usr/bin/aos-agent-chat
```

第一次动态实证 `KILL_CHAT=11910` 是**误抓 sh 命令行**（含 `/usr/bin/aos-agent-chat` 字符串），实际杀的是 MainPID，结果虽符合预期但证据力不足，如实记录后按 `ps -o pid,comm` 精确 comm 匹配重做：
```
=== BEFORE ===
PID   PPID  COMMAND
11968 11965 aos-agent-chat
KILL_CHAT_EXACT=11968
T1_ACTIVE=activating
T1_MAINPID=0
T5_ACTIVE=active
T5_MAINPID=12006
=== T5 PROCS ===
PID   PPID  COMMAND
12009 12006 aos-agent-chat
=== JOURNAL TAIL ===
Jan 02 06:22:39 aos-base systemd[1]: aos-agent-runtime.service: Main process exited, code=exited, status=1/FAILURE
Jan 02 06:22:39 aos-base systemd[1]: aos-agent-runtime.service: Failed with result 'exit-code'.
Jan 02 06:22:42 aos-base systemd[1]: aos-agent-runtime.service: Scheduled restart job, restart counter is at 2.
Jan 02 06:22:42 aos-base systemd[1]: Starting AOS Agent runtime (headless IPC gateway + chat backend)...
Jan 02 06:22:42 aos-base systemd[1]: Started AOS Agent runtime (headless IPC gateway + chat backend).
```
单子进程死亡 → sh 主动 `exit 1` → `Restart=always` 整对重启，决定性证据成立（旧 `wait $CPID $APID` 语义下 unit 会恒 active 且留孤儿）。

## [4] R1 / R2 / R3 行为复测

```
=== 现有租约表 ===
cap	net.fetch	rule	rm-g6-net	actor	root	granted	1798805704
cap	web.read	rule	rm-g6-net	actor	root	granted	1798805704
cap	net.fetch	rule	web	actor	agent	granted	1798863241
=== R1: cmd_new 拒 --apply-cmd ===
PLAN_ERR step target: forbidden key --apply-cmd (kind=recipe-apply)
R1_PLAN_FILE=0
R1_PWN=0
=== R2: reserved-prefix theme. 拒 ===
PLAN_WILL path=plan.c6r2.create gen=287
PLAN_NEW id=c6r2 steps=2
R2_RUN=reserved-prefix theme.
R2_STATUS=status=failed
=== R3: 真租约 + net.fetch.* 放行 ===
PLAN_WILL path=plan.c6svc.create gen=291
PLAN_NEW id=c6svc steps=2
R3_SVC_RUN=PLAN_WILL path=net.fetch.c6svc gen=292 PLAN_WILL path=plan.c6svc.step1 gen=293 PLAN_STEP n=1 state=ok attempts=1 PLAN_WILL path=plan.c6svc.step2 gen=294 PLAN_STEP n=2 state=ok attempts=1 PLAN_WILL path=plan.c6svc.done gen=295 PLAN_RUN id=c6svc status=done
R3_SVC_ROW=1
```
R1 仍走 `cmd_new` die 文案（C1 的 `target_check_rc` step-fail 只作用于 plan 文件直改路径），R2 保留 `reserved-prefix theme.` 文案，R3 的 `"reason":"skill:c6skill"` 服役回流 1 行说明 G4 归因契约在 C1–C4 累计 ELF 上零改动复用。

## [5] G5 全生命周期不回归

```
=== G5 正例 c6ok ===
PLAN_WILL path=plan.c6ok.create gen=296
PLAN_NEW id=c6ok steps=2
OK_RUN=PLAN_WILL path=plan.c6ok.step1 gen=297 PLAN_STEP n=1 state=ok attempts=1 PLAN_WILL path=plan.c6ok.step2 gen=298 PLAN_STEP n=2 state=ok attempts=1 PLAN_WILL path=plan.c6ok.done gen=299 PLAN_RUN id=c6ok status=done
=== G5 负例 c6bad (verify 失败 → rollback) ===
PLAN_WILL path=plan.c6bad.create gen=300
PLAN_NEW id=c6bad steps=2
BAD_RUN=PLAN_WILL path=plan.c6bad.step1 gen=301 PLAN_STEP n=1 state=ok attempts=1 PLAN_WILL path=plan.c6bad.step2 gen=303 PLAN_STEP n=2 state=fail detail=verify-failed verify=file-exists:/no/such/c6 PLAN_WILL path=plan.c6bad.done gen=304 PLAN_RUN id=c6bad status=failed
BAD_ROLLBACK=PLAN_ROLLBACK_STEP n=1 action=none (notify not reversible) PLAN_WILL path=plan.c6bad.rollback gen=305 PLAN_ROLLBACK id=c6bad status=rolled-back rolled=0 skipped=1
=== G5 cancel c6can ===
PLAN_NEW id=c6can steps=2
CANCEL=PLAN_WILL path=plan.c6can.cancel gen=307 PLAN_CANCEL id=c6can status=cancelled
=== LIST ===
PLAN_LIST count=16
```

## [6] 自然语言多步解析 E2E（aos-ipc-probe → NDJSON AgentPrompt）

E2E 注入前**再次现场读基线**：
```
E2E_BASE_LIST=PLAN_LIST count=16
E2E_BASE_LEDGER=LEDGER_VERIFY_PASS entries=308
E2E_BASE_NOTIFY=18
E2E_BASE_PLANROWS=60
```
注入器 `/tmp/aos-ipc-probe` sha `fc39e9298e6c99934913642ab1bc6d6abdc7f3ee3ca5460f387d153ef8bd2f21`（不进 46 项清单）。话术按矩阵用纯 notify 避开 `Pitfall` 特征词：
```
PROBE_SENT {"type":"AgentPrompt","text":"先提醒我 统一同步巡检开始，然后提醒我 统一同步巡检完成"}
PROBE_EVENT {"type":"WillSnapshot","request_id":0,"generation":0,"theme_package":""}
PROBE_EVENT {"type":"AgentPrompt","text":"先提醒我 统一同步巡检开始，然后提醒我 统一同步巡检完成"}
PROBE_EVENT {"type":"AgentReply","text":"已生成多步计划「先提醒我 统一同步巡检开始，然后提醒我 统一同步巡检完成」（p6f319669）：2 步（notify → notify）；交由 aos-plan 逐项执行并验证，未调用模型。\nPLAN_WILL path=plan.p6f319669.step1 gen=310\nPLAN_STEP n=1 state=ok attempts=1\nPLAN_WILL path=plan.p6f319669.step2 gen=311\nPLAN_STEP n=2 state=ok attempts=1\nPLAN_WILL path=plan.p6f319669.done gen=312\nPLAN_RUN id=p6f319669 status=done"}
PROBE_EVENT {"type":"CopilotState","mode":"idle","task":"","detail":"多步计划 2 步（未调用模型）"}
=== E2E 后 ===
E2E_LIST=PLAN_LIST count=17
E2E_LEDGER=LEDGER_VERIFY_PASS entries=313
E2E_NOTIFY=20
E2E_PLANROWS=64
E2E_LAST_NOTIFY={"ts":1798871022,"id":"plan-p6f319669-1","message":"统一同步巡检开始","sensor":"plan","op":"=","threshold":0,"action":"notify","value":0,"channel":"local","delivery_id":"dlv-plan-p6f319669-1-1798871022"}
{"ts":1798871022,"id":"plan-p6f319669-2","message":"统一同步巡检完成","sensor":"plan","op":"=","threshold":0,"action":"notify","value":0,"channel":"local","delivery_id":"dlv-plan-p6f319669-2-1798871022"}
```
增量判据：`count` 16→17（+1）、`entries` 308→313（+5 ≥ +4）、`notify` 18→20（+2）、`plan.*` 60→64（+4）、`AgentReply` 含 `PLAN_RUN id=p6f319669 status=done`、`CopilotState mode=idle` —— **全部满足**。`delivery_id` 为 C2 的确定性值 `dlv-plan-<id>-<n>-<created>`，真机可见。

## [7] 负例 fail-closed

```
=== 负例 1：未知动词回退 LLM ===
PROBE_EVENT {"type":"AgentReply","text":"根据已沉淀的知识：\n先打开应用 相机，然后关掉 蓝牙：aos-fix-goal-exec-rm-g4: 修复目标规则 rm-g4 的 exec 动作失败…"}
PROBE_EVENT {"type":"CopilotState","mode":"idle","task":"","detail":"知识直达（已沉淀问答）"}
NEG1_COUNT=PLAN_LIST count=17
=== 负例 2：5 步超上限 ===
PROBE_EVENT {"type":"AgentStatus","state":"BUSY","detail":"引擎执行中"}
PROBE_EVENT {"type":"CopilotState","mode":"busy","task":"先提醒我 甲，然后提醒我 乙，再提醒我 丙，接着提醒我 丁，最后提醒我 戊","detail":"opencode 正在处理…"}
NEG2_COUNT=PLAN_LIST count=17
```
两条负例均**不生成计划**，`PLAN_LIST count` 不变。

## [8] 桌面自转快照

```
SIGUSR1_TO=742
=== SNAP AFTER ===
-rw-r--r--    1 root     root      12288017 Jan  2 06:24 /run/aos/desktop-snap.ppm
777ea010a1de0f7b9362ff56bfacc1700ce33334cbf4671c8f887450b1045255  /run/aos/desktop-snap.ppm
=== DESKTOP ACTIVE ===
active
```
PPM 拉回本机 sha 一致 `777ea010…4525`（旧快照 `4e8019d8…1115`，证明确已刷新），PIL 转 2560×1600 PNG sha `d81f6172…b0100`。目视：NIGHT ATLAS 全要素，HISTORY 区最下方出现 `NOTIFY: 统一同步巡检开始` / `NOTIFY: 统一同步巡检完成` 及 `c6-ok-1` / `c6-ok-2` / `bad-step` 本轮回执，`aos>` 输入行正常。

## [9] 终检

```
FINAL_PLAN_SHA=9dca31f8a90e5ef028cdf8b981070b17b2be9066b6b322ef1cb74f424ac02f5b
FINAL_UNIT_SHA=8c966a60724430f6a05fa8462e5c4e428b2524abfb3f0534c4b600ea005fb342
FINAL_ACTIVE=active
FINAL_MAINPID=12006
FINAL_N46=46
FINAL_N4=4
FINAL_LIST=PLAN_LIST count=17
FINAL_LEDGER=LEDGER_VERIFY_PASS entries=315
FINAL_PLANROWS=64
FINAL_NOTIFY=20
FINAL_BACKUPS=AOS_TUI_NETWORK_MANIFEST.txt.bak SHA256SUMS aos-plan.bak
```
`FINAL_LEDGER entries=315` 比 E2E 后 313 多 2，为期间其他运行写入的账本行（负例 LLM 路由等），`plan.*` 与 notify 计数不变，账本哈希链仍 `LEDGER_VERIFY_PASS`。

## 复现口径

```
# 构建机（源码/编译/单测 /home/ubuntu/aos；QEMU 门禁/打包链 /home/ubuntu/aos-p8）
cd /home/ubuntu/aos-p8/build/real-machine && AOS_ROOTFS=/tmp/aos-realmachine-l3-rootfs bash verify-strict-inference-qemu.sh
# 真机（root@192.168.31.102，公钥 ~/.ssh/id_ed25519）
cat /tmp/aos-c6-aos-plan | ssh root@192.168.31.102 'cat > /usr/bin/aos-plan'
( cd / && /usr/bin/busybox sha256sum $(cat /AOS_TUI_NETWORK_PATHS.txt) ) > /AOS_TUI_NETWORK_MANIFEST.txt
systemctl daemon-reload && systemctl restart aos-agent-runtime.service
# 回滚：/tmp/g5r-backup/ 的 aos-plan.bak 与 AOS_TUI_NETWORK_MANIFEST.txt.bak 逆向 cat >，清单回算 → 46/46 + 4/4 → daemon-reload && restart → §3 动态实证复测
```

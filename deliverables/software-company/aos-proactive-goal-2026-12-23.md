# AOS 主动目标闭环（aos-goald）— 设计说明与验收（2026-12-23）

> 对应 `docs/VISION.md`：G2 独立存在、G3 持续记忆、G5 自主行动（核心攻坚第一步）。
> 缺口：AOS 此前只在用户敲字时才有反应（TUI/agent-chat 被动响应），`will.jsonl`/`state.toml`
> 是静态文件，没有「长期目标 + 持续感知 + 触发执行 + 跨重启生效」的运行时。

## 1. 一句话

用户给一条长期目标（例：「磁盘剩余低于 200MB 提醒我」），由 OS 主体自己持续感知、
判断、执行、记账——**不依赖聊天窗口、不依赖大模型、重启后继续生效**。

## 2. 最小纵切（本期已落地）

| 组成 | 实现 | 说明 |
|---|---|---|
| 长期目标存储 | `/var/lib/aos/goal/rules.jsonl`（p7 持久目录） | 一行一条 JSON 规则：`id/sensor/op/threshold/for_s/cooldown_s/action/arg/message/enabled`，仅 root 可写（`add`/`remove`） |
| 感知（sensors） | `disk_free_mb`、`disk_used_pct`、`mem_avail_mb`、`load1_c`、`temp_c`、`procs`、`uptime_s` | 只读 `/proc`、`/sys/class/thermal`、`statvfs`，无外部依赖 |
| 判断 | 条件比较 + `for_s` 连续成立去抖 + `cooldown_s` 冷却 | 冷却与触发次数落 `state/<id>.state`，跨进程/跨重启保持 |
| 行动（actions） | `log` / `notify`（写 `notify.jsonl`）/ `exec`（`/bin/sh -c`，10s 超时，退出码入账） | 规则文件 root 持有 → `exec` 等价 root 授权 |
| 审计/记忆 | `events.jsonl` | 每次触发记录 时间/传感器值/阈值/动作/退出码/ok/fired 计数，append-only |
| 复用既有意志协议 | 未改 `aos_core.c`/`will.jsonl` 语义 | 后续把 `aos-goald` 通知/动作接入 `aos-core` 的 will 账本时保持同一套事件模型 |

## 3. 接口

```text
aos-goald [--state-dir DIR] add --sensor S --op OP --threshold N [--for S] [--cooldown S]
          --action log|notify|exec [--arg CMD] [--message TEXT] [--id ID]
aos-goald [--state-dir DIR] list | remove <id> | status
aos-goald [--state-dir DIR] run-once [--interval S]
aos-goald [--state-dir DIR] daemon [--interval S]
```

- 默认状态目录 `/var/lib/aos/goal`；daemon 每 tick 重读规则（改规则不重启）。
- 守护服务：`aos-goald.service`（`After=local-fs.target`、`Before=aos-agent-runtime.service`、`Restart=always`、`WantedBy=multi-user.target`）。
- 产物：严格链 `cross2 GCC 15.2.0 + sysroot-p6`，纯 libc（`NEEDED=libc.so.6`），ELF sha256 `1747c5dd…`（35,424 B）。

## 4. 验收（已通过）

1. **功能/持久化测试**（`build/agent-core/test-aos-goald.sh`，构建机 sysroot 加载器直跑严格链 ELF）：
   - `log` 触发 + cooldown；`notify` 写 `notify.jsonl`；`exec` 只执行一次且不重发；
   - `list`/`remove`、非法 sensor/op、exec 缺 arg、重复 id 拒绝、JSON 转义可被 python `json.loads` 解析；
   - `for_s=2` 连续成立 2 个 interval 才触发一次；
   - **daemon 常驻 + 跨重启 cooldown**：重启后不重复执行。
   - 结果：`GOALD_TEST_RESULT: PASS`（证据 `build/real-machine/evidence/2026-12-23/proactive-goal/goald-test.txt`）。
2. **QEMU 7.2 TCG 门禁**：含 `aos-goald` 的新 rootfs（tar sha256 `23bb28a6…`，87,080,960 B，双清单 28+4）冷启后 `QEMU_GOALD_STATE=active`、`run-once` 触发 `qemu-demo`、`events=1`；`STRICT_INF_QEMU_RESULT: OK`。
3. **真机严格链实证**（192.0.2.102，无 LLM / 无 TUI 交互）：
   - 部署 `aos-goald` + unit + 清单（28/28、5/5 OK），服务 `active`、`NRestarts=0`；
   - 守护进程在无任何输入下自动触发 `smoke-uptime` 规则（tick 5s），`events.jsonl`/`notify.jsonl` 各 1 条；
   - 移除自检规则后保留真实目标 `disk-low`（`disk_free_mb < 200`，`fired=0` 待触发，当前值 334MB）；
   - 六服务全 active（`aos-goald`、`aos-inference`、`aos-agent-runtime`、`aos-tui@tty1`、`dropbear`、`wpa_supplicant`）。证据 `evidence/2026-12-23/proactive-goal/realmachine.txt`。

## 4.5 自然语言 → 长期目标（2026-12-23 晚续，已真机实证）

TUI 直接说人话就能设立/更新/查询/取消长期目标，不经过 LLM（`Route::Goal` 直达路由）：

- 实现：`compositor/crates/aos-agent-chat/src/controller.rs` 新增 `GoalCommand` / `Route::Goal` 与 `extract_goal()`（意图词 + 7 类传感器短语 + 比较词 + 阈值单位换算 GB→MiB / 负载×100 / 分钟→秒 + `持续 N 秒` 去抖 + `每 N 分钟` 冷却 + ASCII id 提取）；`main.rs` 的 `handle_direct`/`offline_reply` 落到 `execute_goal()` → `aos-goald --state-dir /var/lib/aos/goal add|list|remove`（重复 id 自动「先 remove 再 add」= 幂等更新；离线/引擎未起同样可用）。id 规则：`goal-<sensor缩写>-<op词>-<阈值>`（如 `goal-disk-free-lt-200`）。
- 单测：`cargo test -p aos-agent-chat` 51 passed（新增 6 项：磁盘/内存/使用率/负载/运行时间单位换算、去抖/冷却解析、列表/取消意图、直达不依赖引擎、非目标话术不误触）。
- 真机实证（192.0.2.102，`aos-agent-chat` 换为 static-pie 新版 sha256 `4c88f1ab…`，5,001,184 B；清单 28/28 + 5/5 OK；六服务 active）：
  - TUI「提醒我：磁盘剩余少于 200MB 每小时通知我」→ 规则 `goal-disk-free-lt-200`（disk_free_mb < 200, for 0, cooldown 3600, notify）；
  - 再说「磁盘剩余少于 200MB 每 10 分钟提醒我」→ 同一 id 更新为 cooldown 600（不产生重复规则）；
  - 「运行时间超过 0 秒时通知我」→ 守护 5s tick 内自动触发，`events.jsonl`/`notify.jsonl` 各 +1、`fired=1`；
  - 「查看提醒列表」→ 回显当前规则（含实时传感器值）；「取消提醒 <id>」→ 规则与状态一并移除；最终真机仅保留既有 `disk-low`。
  - 证据：`build/real-machine/evidence/2026-12-23/proactive-goal/natural-language-goal.txt`。
- QEMU 7.2 TCG 门禁：`verify-strict-inference-qemu.sh` 增 `QEMU_NL_GOAL_REPLY=goal-mem-avail-lt-100` / `QEMU_NL_GOAL_LIST=1` 断言；含新版 agent-chat 的 rootfs（tar sha256 `9ad6c317…`，87,121,920 B）冷启 `STRICT_INF_QEMU_RESULT: OK`。`flash-tui-rootfs-to-realmachine.sh` `TAR_SHA` 已同步。

## 4.6 包 A：will 账本审计 + TUI 通知 + svc/http 传感器（2026-12-23 晚续 2，已真机实证）

- **will 账本**：`aos-core` 白名单增 `goal.rule.<id>` / `goal.event.<id>`（审计专用，不写 `state.toml`）；`aos-goald` 直连 `/run/aos/aos-core.sock` 写规则变更（actor/reason 记录；NL 为 `agent/nl-goal`）与触发事件（`system`）。真机终态 `LEDGER_VERIFY_PASS entries=13`；`goal.rule.*` 8 行、`goal.event.*` 3 行。
- **TUI 通知**：`aos-tui` 启动/每轮提示符前显示 `notify.jsonl` 未读行（游标 `.tui-notify-seen`），`:notify` 可手动查；输出 `[NOTIFY] id=… sensor=…=value op threshold … action=… t=… msg=…`。
- **新传感器**：`svc:<unit>`（cgroup v2 active 探测）、`http:<port><path>`（127.0.0.1 回环 GET 状态码，失败=0）；自然语言支持「推理服务状态」「推理健康/健康检查」「不等于/不是/不为」。真机保留两条真实长期目标：`goal-svc-infer-lt-1`（推理服务进程消失告警）与 `goal-infer-health-ne-200`（推理健康端点异常告警）。
- **门禁**：`test-aos-goald.sh` 11 项 PASS、`cargo test -p aos-agent-chat` 52 passed、QEMU 7.2 门禁增 8 项断言 `STRICT_INF_QEMU_RESULT: OK`（tar `c5be135b…` 87,142,400 B）。
- **证据**：`build/real-machine/evidence/2026-12-23/proactive-goal/packageA-will-ledger-tui-notify.txt`、`qemu-pkgA-RESULTS.txt`、`qemu-pkgA-serial-excerpt.txt`。

## 4.7 包 B：G4 经验沉淀 / 知识失效修正（2026-12-23 晚续 3，已真机实证）

- **归纳器**：`build/agent-core/aos-distill.c`（`build-distill.sh`，严格链 GCC 15.2.0 纯 libc，43,200 B，sha256 `583c4dab…`）；读 `will.jsonl` + `goal/events.jsonl`，不调 LLM；输出 `mind/experiences.jsonl`、`skills-drafts/<name>/SKILL.md`、`APPROVED`/`INVALIDATED`、`mind/distill.jsonl` 审计。Rust 契约同步：`aos-ipc` `Verdict` 增 `Failed` + 契约测试 `parses_aos_distill_outputs`（`cargo test -p aos-ipc` 57 passed）。
- **闭环**：exec 失败（`ok=0`）→ Pitfall 经验 + 修复技能草稿 `aos-fix-goal-exec-<id>`（`gate=hold:feedback`）→ 修复后连续 3 次成功 → `gate=hold:attribution` → 人工 `--approve`（或 TUI `:approve`，写 `APPROVED` + `status: active`）→ 回归失败（失败数 > 1）/ 规则删除 → 自动 `INVALIDATED` + `status: retired`（`parse_skill_md` 映射 Draft，不可执行）+ 成功经验 `downweighted`/`retired` + 审计；人工 `--approve` 可显式重开（`reopened=1`）。
- **TUI / 周期任务**：`aos-tui` 新增 `:mind`、`:approve <name>`（全 ASCII 输出）；`aos-distill.service` + `aos-distill.timer`（25s 首跑、15s 周期）；注入清单 28→31。
- **门禁**：`test-aos-distill.sh` 7 组 PASS；真机全生命周期实证 `LEDGER_VERIFY_PASS entries=24`（证据 `packageB-knowledge-lifecycle.txt`）；QEMU 7.2 增 12 项断言 `STRICT_INF_QEMU_RESULT: OK`（tar `662e27bd…` 87,377,920 B，`qemu-pkgB-*`）。

## 4.8 包 C：ESP32 最小身体（2026-12-23 晚续 4，已真机实证）

- **工具链**：`build/agent-core/build-riscv32-toolchain.sh` 从源码自建 `riscv32-unknown-elf`（binutils 2.44 + GCC 15.2.0 内嵌 gmp/mpfr/mpc/zlib + picolibc 1.8.6，`-march=rv32imc_zicsr -mabi=ilp32`），产物 `/tmp/aos-riscv32-toolchain` 约 1.6 GiB（不提交）。binutils 2.41 不识 GCC 15 的 `zca` 前缀 ISA 属性 → 换 2.44；picolibc 的 riscv crt0 需 zicsr → `rv32imc_zicsr`。
- **同一主体，不同身体**：`esp32_body.c` + `port_bare.c`（ABI 1 裸机端口，RAM 账本/内存回环/xorshift）+ 板级 HAL（`board_qemu_virt.c` UART 0x10000000/CLINT/虚拟温度；`board_host.c` stdout/CLOCK_MONOTONIC/读 `AOS_BODY_SENSOR_DIR`）；`aos_core.c` 不改一行，RV32 与 x86 两具身体都跑通 `aos_core_init` + `WillApplied` + 遥测输出。
- **桥与传感器**：`aos-body-bridge.c` 原子写 `/run/aos/body/{temp_c,hum_pct,sample,body,last_report}`；`aos-goald` 增 `body_temp_c`/`body_hum_pct`（缺失/非整数/mtime > 120s → `skipped_sensor`）；`aos-agent-chat` 增阳台/环境/室外/外部/空气/机身/传感器温度与湿度短语（53 passed，不劫持「温度」→`temp_c`）。
- **门禁**：`verify-body-rv32-qemu.sh`（qemu-system-riscv32 6.2 virt）`BODY_RV32_RESULT: OK`（40 帧遥测 38 帧 36℃）；`verify-strict-inference-qemu.sh` 增 12 项包 C 断言 `STRICT_INF_QEMU_RESULT: OK`；`cargo test -p aos-agent-chat` 53 passed。
- **真机实证**（192.0.2.102，增量部署；`aos-goald 4741778f…`、`aos-agent-chat ce86ebc9…`、`aos-body-sim bba83b83…`、`aos-body-bridge 1450c663…`，旧版 `.bak-pkgC`）：TUI「以后阳台温度超过 35℃，就通过手机提醒我」→ `goal-body-temp-gt-35`；31℃ 不触发；写 36℃/62% → 事件/通知/TUI `[NOTIFY] id=goal-body-temp-gt-35 body_temp_c=36>35`/will gen25 `goal.rule`+gen26 `goal.event`，`LEDGER_VERIFY_PASS entries=26`；关键实验 mask `aos-inference`+`aos-tui@tty1`、重启 `aos-goald` 后 `body-rise`(cooldown 5) 30℃ 不触发、37℃ 触发并写通知/账本（gen30）；清理恢复后 7 服务 active、`LEDGER_VERIFY_PASS entries=31`、4 条长期目标保留（含阳台目标 fired=1、当前值 31）、`state.toml` 仍仅 `theme.package = "Nord"`。证据：`build/real-machine/evidence/2026-12-23/proactive-goal/packageC-esp32-body-realmachine.txt`、`packageC-toolchain-rv32.txt`、`packageC-rv32-qemu-RESULTS.txt`、`qemu-pkgC-*`。

## 4.9 包 D：地基收尾 — 规则权限模型 + 严格链 `WillRollback` + `aos-recipe` 事务回滚（2026-12-23 晚续 6，真机增量实证）

- **规则权限模型（`aos-goald`，sha256 `bb1bf5fe…`）**：`<state-dir>/policy.conf` 配置 `exec_actor=` / `exec_prefix=`（可多次）、`max_exec_rules=8`、`max_rules_per_actor=32`、`max_exec_per_min=12`、`exec_retries=1`、`log_max_bytes=262144`。`root` 隐式允许 exec；非白名单 actor（如 `agent`）设 exec 规则被拒（rc=2 `GOALD_FAIL: actor 'agent' is not permitted to create exec rules (policy exec_actor)`），可设 notify/log 规则；`exec_prefix` 限制 exec 命令前缀；配额：总规则 64、per-actor、exec 总数；exec 子进程 rlimit（CPU 5s/NOFILE 64/AS 256MB）+ `setpgid` 超时杀进程组 + 最小环境；失败重试总尝试 `1+exec_retries`（上限 6），耗尽写 `dead.jsonl`（事件/账本行 `attempts=N dead=true`）；`dead [clear]`、`policy` 子命令；`events`/`notify`/`dead` 超阈值轮转 `.1`；`--priority`（-1000..1000）大者先评估；`exec.times` 60s 滑动窗口频率闸（`GOAL_RATE_LIMIT`、`skipped_rate`）；`list`/`GOAL_ADDED` 增 `priority/actor`，`GOALD_STATUS` 增 `dead`。`test-aos-goald.sh` 13 项 PASS。
- **严格链 C `aos-core` `WillRollback`（sha256 `d386b35d…`）**：新增 `WillRollback\t<reqid>\t<to_generation>\n`，取 `gen<=target` 的最后一条 `theme.package` 的 `new` 真恢复到 `state.toml`，账本追加 `actor=system path=theme.package reason="rollback to generation N"`，回执 `Event|WillApplied|reqid|1|gen|`；越界/无值 `unknown generation`（ok=0）；同时修复 load 逻辑仅 `theme.package` 影响主题。`aos-tools` 增 `willrollback <sock> <reqid> <to_generation>`（`9834b3df…`）并修回执字段解析；`build-tools-extended.sh` 四命令联调 `LEDGER_VERIFY_PASS entries=3`。
- **`aos-recipe` 事务回滚（#11，sha256 `9022cd8c…`）**：键白名单 `body.period_ms`（解析 100..600000、验证 100..5000）；`apply` 备份旧值→原子写 `recipe.conf`+`body.env`→生效（systemd 默认 `systemctl restart aos-body.service`）→验证（内置边界 + 扫 `/proc/*/cmdline` 确认 `aos-body-sim --period-ms <v>`）→失败自动恢复旧配方并重放（`restored_verify=ok`，rc=3）；`recipe.history.jsonl` 记 `applied`/`rolled_back`/`manual_rollback`；`rollback` 人工恢复 prev；`status/get/history`。`aos-body.service`（`6aebd0c1…`）改为 `EnvironmentFile=-/var/lib/aos/recipe/body.env` + `--period-ms "${AOS_BODY_PERIOD_MS}"`；`aos-body-sim` 随新 core 重编 `26c51fba…`（RV32 ELF `84ac5720…`）。
- **门禁**：QEMU 7.2 新增 `QEMU_D_*`/`QEMU_RB_*`/`QEMU_RECIPE_*`（`STRICT_INF_QEMU_RESULT: OK`，`QEMU_RB_VERIFY=LEDGER_VERIFY_PASS entries=33`）；RV32 `BODY_RV32_RESULT: OK`。
- **slim tar**：清单 35 项（新增 `usr/bin/aos-recipe`）+ 严格链 4 项；tar `606c0cf2…`（87,470,080 B）；`flash` `TAR_SHA` 与包 C/D 门卫已更新；真机重刷未做。
- **真机实证**（192.0.2.102，增量部署 + `.bak-pkgD`）：7 服务 active；`GOAL_POLICY … exec_actors=root exec_prefixes=* … exec_retries=1`；agent 设 exec 拒 rc=2；`exec_retries=2` 失败规则 `attempts=3 dead=true` + `dead.jsonl` + `dead clear`；账本 gen32 `PkgD-Rollback-Test` → gen33 rollback `Nord`（重启 `aos-core` 后仍 `Nord`，`entries=33` → 终态 `entries=35`）；recipe apply 500 生效（cmdline `--period-ms 500`）、人工回滚 1000、非法 99999/88888 自动回滚 rc=3、`history=4`。证据：`packageD-realmachine.txt`、`packageD-tar.txt`、`qemu-pkgD-*`、`packageD-rv32-*`。

## 4.10 包 E：能力发现与授权租约 + 通知出箱投递（QEMU/RV32 门禁 + C 单测，真机 BLOCKED）

- **目标与机制**：覆盖 `docs/VISION.md` §9 第 2/3/4/6 步 + G6 能力可塑 + G8 受控演进；主链「能力发现 → 授权租约 → 通知出箱投递 → 取消释放」，复用 `aos-goald` / `aos-core` will 账本 / `notify.jsonl` / `aos-recipe`，不另起状态库。
- **严格链 C `aos-caps`（`build/agent-core/aos-caps.c`，44,264 B，sha256 `3346da2a79e4bbe7d02eaffe71d1232ad95869897f83c97999327fb7513cdf0e`，`.comment=15.2.0`、`NEEDED=libc.so.6`）**：`discover` / `resolve` / `grant` / `grant-auto` / `release` / `status`；落盘 `manifest.jsonl`、`grants.jsonl`、`leases.jsonl`；`policy.conf` 增 `cap_actors` / `max_leases` 策略；`notify-lan.json` 仅允许回环或策略私网白名单（禁公网）；授权/释放写 `cap.grant.*` / `cap.release.*` WillPatch（审计-only，不写 `state.toml`，不影响 WillRollback）。
- **严格链 C `aos-notify-d`（`build/agent-core/aos-notify-d.c`，31,312 B，sha256 `92ea347cfeb265e5a5c2a387d232f84b696158fcab8f7ad6d61084eac3091846`，`.comment=15.2.0`、`NEEDED=libc.so.6`）**：以 `notify.outbox.seen` 字节游标消费 `notify.jsonl`，仅处理 `channel=phone-lan`；HTTP/1.0 POST JSON 到授权回环端点（5s 超时、仅 2xx 成功、不执行返回内容）；失败 3 次尝试后置 dead 并写 `dead.jsonl`；投递结果落 `delivery.jsonl` + WillPatch `notify.delivery.<id>`，以 `delivery_id` 去重保证幂等。`aos-notify-d.service`（231 B，sha256 `f6aa3812ade0bb76be0bda0265f6657789fa0a11f42b5c5b65eb73cfa9f8554f`）：`ExecStart=/usr/bin/aos-notify-d --daemon`，`After/Wants=aos-goald.service`，`Restart=always`。
- **重编 `aos-goald`（53,848 B，sha256 `4d81383c4fe750b3d4f94c8a271f7176673bd69518fab9843d7d8f9878733a5f`）与 `aos-core`（35,216 B，sha256 `9f05ce32cac928bfd9f013ec6b9227adab5caa324bf5dddf6c78644de74f09f3`）**：notify 行增 `channel` / `delivery_id`（`dlv-<epoch>-<seq>` 持久化计数），`rules.jsonl` 增 `notify_channel`；`cmd_add` 按 `--cap` / `--notify-channel phone-lan` 联动 `grant`，`cmd_remove` 联动 `release`（`AOS_CAPS_BIN` 缺失静默跳过）；`aos-core` WillPatch 白名单仅追加 `cap.grant.<cap>` / `cap.release.<cap>` / `notify.delivery.<id>`（`[A-Za-z0-9._-]` 1..48，审计-only，不写 `state.toml`，不影响 WillRollback）。
- **单测与 Rust 契约**：`test-aos-goald.sh` 13 组/16 项、`test-aos-caps.sh` 7 项、`test-aos-notify-d.sh` 5 项全 PASS；`cargo test -p aos-ipc` **60 passed**（`mind.rs` 新增 `CapsManifestEntry` + 3 项契约测试）。
- **QEMU 7.2 TCG 门禁**：`STRICT_INF_QEMU_RESULT: OK`，26 项 `QEMU_E_*` 全通过、无 degraded：`discover total=14 available=12`、`resolve` 正/负例、`grant leases=1` + `cap.grant.disk_free_mb` 入账 `LEDGER_VERIFY_PASS entries=34`、回环 HTTP CGI `127.0.0.1:18888` 实收 1 条且二次 `--once` 不重发、`release leases=0` + `cap.release.disk_free_mb` 入账 `LEDGER_VERIFY_PASS entries=36`。RV32 `BODY_RV32_RESULT: OK`（HOT_FRAMES=35、SAMPLE_MAX=37、ELF SHA `84ac5720…`）。
- **清单与 slim tar**：注入清单 35→**38 项**（+2 ELF +1 unit，`EXPECTED_PATHS=38` 计数门卫），严格链清单仍 4 项、零宿主 `192.0.2.160` 残留；slim tar **87,562,240 B**，sha256 `0ecaeac89673124ecf8eeeaf0c83c8eb5435993cf3ea4dd07e6f16af34a3a8ab`（解包复核 38/38 + 4/4 OK）；`flash-tui-rootfs-to-realmachine.sh` `TAR_SHA` 已同步并补包 E 可执行门卫，`BootCurrent=0004` 旧栈写盘门卫保留。
- **构建坑**：构建机 `/tmp/aos-core-out/aos-core` 原为包 D 旧件（sha `d386b35d…`），不含新白名单；已按 `build.sh strict` 重编并给 `inject-tui-network.sh` 显式传 `CORE_BIN=/tmp/aos-core-out/aos-core`；后续重打镜像必须先重编 `aos-core`。
- **证据**：`build/real-machine/evidence/2026-12-23/proactive-goal/` 下 `packageE-qemu-RESULTS.txt`、`packageE-qemu-serial-excerpt.txt`、`packageE-rv32.txt`、`packageE-tar.txt`、`packageE-c-tests.txt`、`EVIDENCE.SHA256SUMS`（5/5 SHA 自校 OK）。
- **诚实边界（BLOCKED / UNVERIFIED，不得写成 PASS）**：真机增量验证 **BLOCKED**（缺 `AOS_REALMACHINE_ROOT_PW`，未登录/未部署/未伪造真机证据）；「手机提醒」为受控本机回环 HTTP 通道，非真实手机推送网关；真实 ESP32-C3 硅片/ESP-IDF/物理传感器未验证；actor 非内核级隔离；无多小时长稳；真机 p7 全量重刷待授权（旧栈 `BootCurrent=0004` + 新 `TAR_SHA`）；凭据轮换仍未做。

## 5. 诚实边界（不得写成 PASS）

- 规则仍由 root 写（CLI 或 TUI 自然语言解析后调 CLI）；自然语言解析是**确定性规则解析**（关键词+数字+单位），复杂/歧义表达会回退 LLM 或不被识别；
- `goal.*` 账本为追加审计（不回滚规则文件）；通知仍以 TUI 文本展示为主（无桌面弹窗/声音/真实手机推送；包 E 新增的受控本机回环 HTTP 出箱投递见 §4.10，仅 QEMU 门禁通过、真机 BLOCKED）；`svc:` 以 cgroup 进程存在为判据；`http:` 仅回环地址；
- `notify.jsonl` 尚未在桌面 UI 中展示（TUI 已展示）；`notify.delivery.*` / `cap.grant.*` / `cap.release.*` 为审计-only 账本行，不写 `state.toml`；
- 感知含本地 7 传感器 + `svc:`/`http:` + 包 C 外部身体 `body_temp_c`/`body_hum_pct`（VISION §9「阳台温度 > 35℃ 提醒」已真机闭环，但身体是**同一固件源码的 x86_64 宿主仿真板**：虚拟传感器输入，**无真实 ESP32-C3 硅片/ESP-IDF Wi-Fi 协议栈/物理传感器/flash 持久化验证**）；"手机提醒"落 TUI `[NOTIFY]`，无手机推送网关；
- 动作仅 `log/notify/exec`；包 E 已补能力发现 → 授权租约 → 通知出箱投递（见 §4.10），但没有能力安装/自动下载；权限模型已补（`policy.conf` 的 exec actor/前缀白名单、配额、频率闸、重试死信、优先级、日志轮转），但 `actor` 是 CLI 声明身份（真实权限边界仍由状态目录/服务属主决定），非内核级隔离；未做多小时长稳运行；
- 真机 p7 rootfs 重刷未做（当前运行严格链、`BootCurrent` 非旧栈 0004，写盘门禁要求旧栈）：slim tar `606c0cf2…` 与门卫已就绪，待用户明确授权回旧栈 + 重启后执行 `flash-tui-rootfs-to-realmachine.sh` 并全链回归；当前真机为等价增量部署 + `.bak-pkgD` 回退；`aos-recipe` 的「重编」在真机为配方落盘 + 重启服务；两套 will 账本并存（Rust 网关 `/var/lib/aos/will` 空目录 vs 严格链 `aos-core` `/var/lib/aos/will.jsonl`）；
- `aos-distill` 为确定性账本归纳（不调用 LLM），阈值固定（修复技能失败≥1、成功≥3 且失败≤1）；人工 `--approve` 与 Rust `promote` 同口径只校验 `APPROVED`+`risk=low`，未过门①的草稿也可被人工放行（门状态仅展示）；`aos-agentd` Rust distill 未替换、未部署（同一契约双实现，真机只跑 C 路径）；Active 技能尚未被 Agent 回复路径消费（仅 `:mind` 可读）；真机为增量部署，尚未用包 B tar 重刷（包 D）。

## 6. 下一步

1. ~~自然语言 → 规则~~（已完成，见 §4.5）；
2. ~~目标增删改/触发事件入 `aos-core` will 账本 + TUI 通知展示 + svc/http 传感器~~（已完成，见 §4.6）；
3. ~~经验沉淀（G4）：exec 失败事件 → `Experience` 草稿 → 人工确认成修复技能 + 失效修正~~（已完成，见 §4.7）；
4. ~~ESP32 最小身体上报（包 C，VISION §9 终局场景）~~（已完成，见 §4.8）；
5. ~~包 D 地基收尾：规则权限模型 + 严格链 `WillRollback` + `aos-recipe` 事务回滚 + slim tar 重打~~（已完成，见 §4.9）。**唯一遗留**：真机 p7 重刷（需用户授权回旧栈 `BootCurrent=0004` 后执行写盘 + 全链回归）；新增/修改目标用 `aos-goald add --actor <name>`，需要 exec 的自动化须在 `policy.conf` 显式列入 `exec_actor=`。
6. **包 E 真机增量实证 + 后续真实手机通道 / 能力自动发现**：包 E 能力发现/授权租约/通知出箱投递已完成 QEMU/RV32 门禁 + C 单测（见 §4.10），但**真机增量验证 BLOCKED**（缺 `AOS_REALMACHINE_ROOT_PW`，未登录/未部署/未伪造真机证据）；待凭据到位后增量部署并复验 `QEMU_E_*` 对应真机链 + 新 tar 38 项清单，随后再推进真实手机推送网关与基于 manifest 的能力自动发现/安装（当前仅回环 HTTP 通道 + 显式授权租约）；真机 p7 全量重刷仍待授权。

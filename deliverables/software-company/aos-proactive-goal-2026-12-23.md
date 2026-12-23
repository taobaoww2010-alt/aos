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

## 5. 诚实边界（不得写成 PASS）

- 本期是**规则引擎**纵切：规则由 CLI/root 写入，尚未由自然语言（TUI/LLM）解析生成；
- `notify.jsonl` 尚未在 TUI/桌面 UI 中展示，也尚未写入 `aos-core` will 账本；
- 感知只有上述 7 个本地传感器；无 ESP32/温度传感器真机、无手机通知通道（VISION §9 终局场景未闭环）；
- 动作仅 `log/notify/exec`，没有能力发现/安装、无权限分级提示；
- 未做长稳（多小时）运行与 exec 失败重试策略。

## 6. 下一步

1. 自然语言 → 规则：`aos-agent-chat` controller 增「提醒/监测」路由（TUI 说「磁盘少于 200MB 提醒我」→ 生成 `aos-goald add` 并经 will 账本审计）；
2. 把触发事件接入 `aos-core` will 账本 + TUI 通知栏显示；
3. 经验沉淀（G4）：`exec` 动作失败事件 → `Experience` 草稿 → 人工确认后成为修复技能；
4. 传感器扩展（服务健康、HTTP 探针、外接传感器）与多终端（ESP32 最小身体上报）。

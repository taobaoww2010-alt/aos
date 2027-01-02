# v7「智能体真融合」真机实证结果（2027-01-02，aos-base）

## PROVENANCE

- 基线 HEAD：`c3cab98`；本轮提交 `429ea06`（含本目录与本轮源码/脚本改动）
- 真机：`root@192.168.31.102`（aos-base，内核 6.18.67，x86_64，2560×1600 fbdev 桌面）
- 部署方式：`ssh root@192.168.31.102 'cat > /tmp/…' < 本地` 推送 + 停服后原子 `mv`（真机无 sftp-server / `scp`）
- 时间戳均为真机 UTC（2027-01-02）
- 所有 `sha256sum` 为真机 `busybox sha256sum` 现场实测

## 1. 部署件（真机现存，已回读 sha）

| 路径 | 字节 | sha256 |
|---|---|---|
| `/usr/bin/aos-comp-headless` | 3,960,264 | `a42192e6953bb3ef3b20d4f3c3f15bf1e66d4ff02919ddcc919f158ca5aa620d` |
| `/usr/bin/aos-agent-chat` | 5,098,696 | `830607154f8632a59d2935abc4fff93e9186be02755103aec79cec70398e2735` |
| `/usr/bin/aos-desktop` | 5,987,320 | `d35b43763d30be2174411039a48e05c2b2afbcfbef98b066bdd3f6c92d487b5a` |
| `/usr/bin/aos-strict-inference` | 8,741,360 | `e29d7edd5fd2d4b80fd044e49f9f61e4f9925cb96a701d447cff50513154ca30` |
| `/usr/lib/systemd/system/aos-agent-runtime.service` | 1,941 | `2968709b604faa8a4ea42bffd45c9ca1e7e6bced21258150bf71bb89ac000034` |
| `/etc/aos/opencode-engine.json` | 417 | `2b941ef7d8e02c6f2c9ef0e1283b9423fa0c7ab40e459ffc99f2964c29f00568` |
| `/etc/aos/inference/model-manifest.json` | 489 | `e274483836572d58223b201125464e31acfd933fa2e406a49fb8b8be0fd50f66` |
| `/aos/models/Qwen3-0.6B-Q3_K_M.gguf` | 347,127,488 | `30bb9f9222cf58c076277879881a24e7127a10be32076d76d8c70f8defc01f5d` |
| `/AOS_TUI_NETWORK_MANIFEST.txt` | 4,495 | `38336685ebd835b26c48fb3ec4fc7fb7ffadf2bc0d66a952777d08cdaeb1e99c` |
| `/AOS_STRICT_INFERENCE_MANIFEST.txt` | 405 | `fe4e09cfec01dd5b9c21f0114f73ab2901cc1aa5b536337394690d95f1179dbb` |

- 旧模型 `SmolLM2-360M-Instruct-Q3_K_M.gguf`（234,686,880 B）已从 `/aos/models/` 删除；
- 真机保留件（未覆盖，清单行按真机实际回算）：`/etc/wpa_supplicant/wpa_supplicant.conf`
  `4afed9232072598a512840e20ce4cb9af2069a06f428c60efe54cbad597e0cb7`（含现场 Wi-Fi PSK）、
  `/etc/systemd/network/25-wlan.network` `f156196bdbeae801fdb256fd8ebc8ae7468b1d66b2fe090cf4bbcc4becd956fe`；
- 真机根分区剩余 86 MB / 973 MB（91%）。

## 2. 清单自校（真机 `/` 下 `busybox sha256sum -c`）

- `/AOS_TUI_NETWORK_MANIFEST.txt`：46 行全部 OK（无失败行输出）
- `/AOS_STRICT_INFERENCE_MANIFEST.txt`：4 行全部 OK

## 3. 服务与日志

- `aos-core` / `aos-inference` / `aos-agent-runtime` / `aos-desktop@tty1` / `aos-goald` / `aos-body`：均 `active`；
- `aos-agent-runtime.service` 已为权威账本接入版（`AOS_WILL_DIR=/var/lib/aos`、`AOS_KNOWLEDGE_DIR=/var/lib/aos`、
  `AOS_CORE_SOCKET=/run/aos/aos-core.sock`、`After/Wants aos-core.service`）；
- `/var/log/aos/inference.log` 末行：`AOS_STRICT_INFERENCE_READY model=aos-strict/Qwen3-0.6B-Q3_K_M listen=127.0.0.1:4096 ctx=2048 threads=8`；
- `/var/log/aos/comp.log`、`/var/log/aos/chat.log` 部署后无新增 error；旧 `unknown variant AgentStatusQuery` WARN 为历史行（15:23，早于本轮）。

## 4. 权威账本与心智投影

- `/usr/bin/aos-tools ledger-verify /var/lib/aos`：`LEDGER_VERIFY_PASS entries=1679`（行数 1679 与链校验一致）；
  部署前后连续多次 `LEDGER_VERIFY_PASS`（1604→…→1653→1654→1679），C 端 v2 哈希链未断；
- `/var/lib/aos/mind/current.json`（1,105 B，mtime 16:44）：`theme="Nord"`、`generation=1679`、
  `system.model="aos-strict/Qwen3-0.6B-Q3_K_M"`、`system.services=[aos-comp-headless, aos-agent-chat,
  aos-strict-inference, aos-goald, aos-desktop]`、`mem_total_mb=15727 / mem_avail_mb≈14000`、`disk_used_pct≈91`、
  `goals=3 / plans=17 / skills_active=6 / skills_draft=1 / experiences=60 / caps_total=17 / caps_avail=16`（实采值随采样时刻小幅变化）；
- 旧影子 `/var/lib/aos/agent/aos/mind/current.json`（482 B）mtime 停在 06:22（仍是 `theme="" generation=0` 的旧缺陷快照），
  部署后不再更新；`/var/lib/aos/will/` 仍为空目录，无本地 v1 行写入。

## 5. IPC 实测（经 `/tmp/rm-ipc.sock` → 真机 `/run/aos/aos/ipc.sock`）

### 5.1 直答（无模型，0.1–0.2 s）

| 输入 | AgentReply |
|---|---|
| `你是谁` | `当前 identity=atlas（generation 1618）` |
| `内存还剩多少` | `内存：可用 14041 MB / 共 15727 MB（已用 11%）（generation 1652）`（修正版去掉了 `memory=` 前缀） |
| `磁盘还剩多少空间` | 去前缀修正版：真机未重测该句，单测 `system_metrics_queries_answer_from_real_snapshot` 断言无原始字段名；旧前缀样张见 `desktop-snap-pre-reconnect-2560x1600.png` |
| `机器状态怎么样` | `当前机器状态：theme=Nord…` + 运行态汇总（主机/内核/已运行/负载/内存/磁盘/进程/在跑服务/模型） |
| `主机名是什么` | `主机名：aos-base（generation 1657/1678）` |

### 5.2 自然语言改系统（经 aos-core 落账）

- 输入 `换成 Tokyo Night`（0.2 s，未调模型）：`已按内置能力「theme.set」直接执行：theme.package → Tokyo Night（未调用模型）`
  - `/var/lib/aos/will.jsonl` 1652 → 1653 行新增 v2 行：
    `{"schema_version":2,"generation":1653,…,"actor":"agent","path":"theme.package","old":"Nord","new":"Tokyo Night","reason":"skill:theme.set","prev_hash":"cbd769b2300b8ad7","hash":"814c5b866a1b5541"}`
  - `state.toml` → `theme.package = "Tokyo Night"`；`mind/current.json` theme → `Tokyo Night`；`LEDGER_VERIFY_PASS entries=1653`
- 输入 `换成 Nord`（0.17 s）：事件流 `WillChanged{generation:1654, actor:"agent", path:"theme.package", reason:"skill:theme.set"}`
  → `AgentReply「已按内置能力…→ Nord」` → `AgentReply「:: 已生效（generation 1654）」`；
  `state.toml` 回 `Nord`，`LEDGER_VERIFY_PASS entries=1654`
- 佐证：此前同一句话在旧版（`skills-drafts` 无 theme 技能）会掉进 LLM 兜底并被 0.6B 闲聊吞掉，账本零变化。
  本轮在 `controller.rs` 增加「能力表即内置技能来源」的直达分支（尊重草稿门：存在同主题 draft skill 时不绕过），
  单测 `builtin_theme_capability_direct_executes_without_distilled_skill`、`builtin_theme_does_not_bypass_draft_skill_gate`。

### 5.3 LLM 链路（system 独立字段 + Qwen3-0.6B + 多轮历史）

- `你好，请用一句中文介绍你自己`（4.2 s）→ `我是AOS操作系统，一个基于Linux的智能体，专注于AI和云计算领域。`
- `记住：我的名字叫小明。只回复：好的。` → `好的。`；随后 `我叫什么名字？` → `我的名字叫小明。`（多轮历史生效）
- 推理服务 `/session/<id>` 可见 `messages:[{role,content}…]`、`tokens`、`status:"idle"`；
- 已知局限（Qwen3-0.6B 级别）：紧随记忆类指令之后的无关指令（如「换成 X」在未命中直达路由的旧版）可能被模型复读成上一轮答案；
  算术偶有错（隔离测试 `1+1→1`、`2+2→2`、`3+3→3`；`12+34→46`、`2+3→5` 正确）。本报告不据此宣称模型质量达标，
  只记录链路已打通；能确定执行的话术已优先走无模型直达。

## 6. 桌面端

- 新 `aos-desktop`（`d35b4376…7b5a`）修复：对端（`aos-comp-headless`）重启后 `IpcClient::is_closed()` 置位而旧代码不重连，
  面板会挂死在死 socket 上。现在断开即丢弃连接并按 2 s 节拍重连（`IPC closed by peer, will reconnect` → `IPC connected`）。
- 实测：
  - 16:43:29 重启桌面后 `DESKTOP_STATUS … msgs=0 model=aos-strict/Qwen3-0.6B-Q3_K_M state=ready ledger=1678`；
  - 发 `主机名是什么` → `msgs=1`，面板出现 `主机名：aos-base（generation 1678）`；
  - 16:43:37 `systemctl restart aos-agent-runtime` → 桌面日志 `IPC closed by peer, will reconnect` + `IPC connected`，
    `msgs=2`（agent-chat 启动回执 `:: 已恢复上次会话`）；
  - 再发 `内存还剩多少` → `msgs=3`，面板新增 `内存：可用 14031 MB / 共 15727 MB（已用 11%）（generation 1679）`。
- 快照：`desktop-snap-2560x1600.png`（重启+重连后，HISTORY 三条中文回复、右上 `aos-strict/Qwen3-0.6B-Q3_K_M [ready]`、
  底部中文输入占位「交给主体一个任务，或输入 :help 查看命令」）；`desktop-snap-pre-reconnect-2560x1600.png`（修复前历史样张）。

## 7. 未覆盖 / 遗留

- `verify-strict-inference-qemu.sh` line 354/383 旧注释仍称 QEMU 内 agent-chat SSE 引擎不可用：本轮未改门禁覆盖范围，
  LLM/DirectSkill 证据来自真机实测而非 QEMU。
- `aos-tui`、`aos-agent-panel` 等其它 `IpcClient` 调用方同样未检查 `is_closed()`；当前真机桌面栈（aos-desktop）已修，其余未动。
- 真机 `/tmp` 旧备份/样张若干（非运行依赖）；`/var/lib/aos/agent/aos/` 旧影子目录仅留档未删。

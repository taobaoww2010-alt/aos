# 包 G5 端到端实证事实（2027-01-02，严格链 192.168.31.102）

## 目标与结论

补齐 G5 唯一实质性诚实边界：**自然语言多步解析真机端到端未单独实测**（此前仅 Rust 四 crate
294 PASS 覆盖解析/执行器接线，QEMU 与真机 T05 均直接驱动 `aos-plan` CLI）。本轮通过 IPC 注入
`AgentPrompt` 完成端到端实证，**结论：PASS**（确定性路由不依赖 SSE 引擎、不调 LLM、不注入键盘）。

| 环节 | 实证 |
|---|---|
| 注入 | `aos-ipc-probe` → `/run/aos/aos/ipc.sock` NDJSON `{"type":"AgentPrompt","text":"…"}` |
| 广播 | `aos-comp-headless` 收到 `Request::AgentPrompt` → 广播 `Event::AgentPrompt`（`ipc_bridge_headless.rs:151`，有回归单测）；探针订阅后收到 `PROBE_EVENT {"type":"AgentPrompt",...}` |
| 解析 | `controller::classify` → `extract_plan()` → `Route::PlanRun`（`p45fbd151`，2 步 notify→notify） |
| 执行 | `execute_plan()` → `aos-plan new` → `run`；回执含 `PLAN_WILL …step1/.step2/.done` 与 `PLAN_RUN id=p45fbd151 status=done` |
| 回执 | `AgentReply` 含「已生成多步计划…未调用模型」+ ASCII 结果行；`CopilotState mode=idle detail=多步计划 2 步（未调用模型）` |
| 账本 | 新增 `plan.p45fbd151.create/.step1/.step2/.done` 4 行，`LEDGER_VERIFY_PASS entries=56→62` |
| 状态 | `/var/lib/aos/plan/p45fbd151.plan` 299 B（tab 严格格式，中文 title，两 step `state=ok`）；`PLAN_LIST count=4→5` |
| 通知 | `goal/notify.jsonl` 新增 `"sensor":"plan"` 两条：`巡检开始` / `巡检完成` |
| 桌面 | 2560×1600 快照目视历史区同时出现计划回执与两条 `NOTIFY`，NIGHT ATLAS 全要素；`desktop-status` `ledger=62` |
| 引擎 | `chat.log` 无新增 SSE 重连退避（仍是三条启动期 WARN），证明确定性路由与 SSE 解耦 |

## 方法与可复现口径

- 真机严格链无 `/dev/uinput`、busybox `nc` 无 `-U`，故用**严格链同源工具链编译最小 C 注入器**：
  `build/agent-core/aos-ipc-probe.c` + `build/agent-core/build-ipc-probe.sh`（cross2 GCC 15.2.0 +
  sysroot-p6，ELF64 / `.comment=15.2.0` / NEEDED 仅 `libc.so.6`）。探针只在测试时上传 `/tmp`，
  **不进 rootfs 清单**（46 项与 `EXPECTED_PATHS` 不变）。
- 实测用探针二进制 sha256 `fc39e9298e6c99934913642ab1bc6d6abdc7f3ee3ca5460f387d153ef8bd2f21`
  （16,632 B，构建机 `/tmp/aos-ipc-probe`，由无注释头首版 C 源码编译）；仓库固化版
  `build-ipc-probe.sh` 重编产物 sha256 `8ab1548cf06c298b52bfd858db98a8cd336cae4c376a5f091682ca093c4beabf`
  （仅增加注释头，逻辑逐字一致）。两者差异如实记录，不混用一个 sha。
- 帧格式来自 `aos-ipc/src/lib.rs`（NDJSON，一行一个 JSON，`type` 区分类型）与
  `client.rs::send`（`serde_json::to_vec` + `\n`）；默认 socket `$XDG_RUNTIME_DIR/aos/ipc.sock`，
  真机 `XDG_RUNTIME_DIR=/run/aos` → `/run/aos/aos/ipc.sock`。**注意与 `/run/aos/aos-core.sock`
  不是同一套协议**（后者是 `aos_core.c` 的 `|` 分隔文本协议：`Ping`/`Subscribe`/`WillPatch`…），
  `aos-tools` 只连后者，不能用来发 `AgentPrompt`。
- 复现命令（构建机 → 本机 → 真机）：
  `bash build-ipc-probe.sh` → `ssh aos-builder 'cat …' > /tmp/aos-ipc-probe` →
  `cat … | ssh root@.102 'cat > /tmp/aos-ipc-probe'` →
  `ssh root@.102 '/tmp/aos-ipc-probe /run/aos/aos/ipc.sock "{\"type\":\"AgentPrompt\",\"text\":\"先提醒我 巡检开始，然后提醒我 巡检完成\"}" 5'` →
  `aos-plan list` / `aos-tools ledger-verify /var/lib/aos` / `grep '"path":"plan\.' will.jsonl` /
  `tail goal/notify.jsonl` / `kill -USR1 <aos-desktop pid>`。

## 负例（fail-closed）

| 输入 | 期望 | 实证 |
|---|---|---|
| `先打开应用 相机，然后关掉 蓝牙`（未知动词） | 不生成计划，回退 LLM | `CopilotState mode=busy detail=opencode 正在处理…`；`PLAN_ITEM`=5 不变 |
| `先提醒我 甲，然后…最后提醒我 戊`（5 步 > 上限 4） | 不生成计划，回退 | `CopilotState busy 队列 1 条`；`PLAN_ITEM`=5 不变 |
| plan 文件数 | 不增 | 5（新增仅 `p45fbd151.plan`） |

回退 LLM 后任务停在 busy/队列（QEMU 内 4096 未监听的既有环境问题的表现），不影响 G5 判定。

## 新发现：Pitfall 路由优先级会拦截合法多步计划

首条正例 `先设规则 --sensor uptime_s --op > --threshold 0 --action log --id e2eg5rule，然后提醒我 计划完成`
**未进入 `extract_plan`**，被 `Route::Pitfall` 拦截：
`上次类似操作被回滚（generation 7）。先确认再执行。原因：目标规则 rm-g4 的 exec 动作失败（exit=3 ok=0）`
+ `CopilotState mode=error detail=命中已知坑，已拦截`。

- 根因：`controller.rs::classify_with_known` 顺序为「3) 已知坑 `knowledge.match_pitfall`」→
  「3b) `extract_plan`」，设计文档 §2.3 即如此（不是回归）。
- `mind.rs::match_pitfall` 用字符 bigram 重叠率 ≥ `MATCH_THRESHOLD=0.25` 判定
  （`overlap()` + `normalise()`），haystack = subject + subject_keywords + situation + action。
  真机 pitfall `goal.exec.rm-g4` 的 action 含 `sensor=uptime_s op=> threshold=0 …`，与话术里的
  `uptime_s`/`threshold 0` 大量重合，故命中。
- **影响**：含历史坑特征词的多步话术会被静默拦截、不生成计划（Pitfall 优先于 PlanRun）。
  这是新的诚实边界；是否调整路由优先级需单独评审，本轮不改代码。

## 「上线前全检」专家结论（本轮并行，只读）

### 根因调查（investigator）
- **既有缺陷 A（QEMU 内 SSE 引擎不可用）不是协议不匹配**：`aos-agent-chat/src/engine.rs` 的
  11 个端点与 `build/real-machine/strict-inference/aos-strict-inference.cpp:929-1040` 逐条对应
  （`/event` 长连接 `text/event-stream`、`data: ` 帧、15s `: ping` 心跳）。真因是
  `verify-tui-network-qemu.sh` 只 `cp -a $ROOTFS $QROOT`、**从不拷 `/aos/models`**，致
  `startup_self_check()` 模型 SHA fail-closed 退出 1、`Restart=always` 无限重启；而
  `verify-strict-inference-qemu.sh:201-205` 显式拷模型故门禁通过。
- `attempt=0 只打印一条`：SSE 在独立线程无限重连、每读到合法事件归零 attempt；4096 可达时
  `/event` 长连接使 `reader.lines()` 永久停住，故每次进程启动只在首次失败打一条 WARN；
  真机三条 = 三次启动/重启（启动时序噪声，无需修复）。`RUST_LOG=warn` 掩盖了
  `engine.rs:217` 的 debug 连接失败原因。
- **既有缺陷 B**：`wait $CPID $APID` 带多 pid 时等**全部**并返回**最后一个** pid 的退出码；
  `Type=simple` 只跟踪 MainPID=sh，`Restart=always` 只对主进程生效 → 单个子进程死 unit 仍 active。
- **不阻塞确定性路由**：SSE 在独立 OS 线程；主循环全非阻塞（`client.rs` `set_nonblocking`、
  `try_recv`、150ms `sleep`）；`Event::AgentPrompt` 先 `classify` → `is_direct()` →
  `handle_direct`，`Route::PlanRun`/`offline_reply` 不碰 HTTP。与本轮实证一致。
- 最小修复建议：缺陷 B 改 `inject-tui-network.sh:380` 一行为
  `… & CPID=$!; … & APID=$!; while kill -0 $CPID 2>/dev/null && kill -0 $APID 2>/dev/null; do sleep 1; done; exit 1`
  （任一子进程退出 → sh 退出 → Restart=always 整对重启；46 项清单与静态断言不变，仅重算 unit SHA 行）；
  缺陷 A 在 `verify-tui-network-qemu.sh` 补拷模型 + 提升日志级别。

### 安全审计（security-officer）：本轮**未修**，列为加固包待办
- **[严重 R1]** `recipe-apply` 的 `--step-target` 经 `run_tool` 按空格切 argv，允许 `--apply-cmd`
  等参数，而 `aos-recipe.c` 的 `--apply-cmd` 无策略直入 `execl("/bin/sh","sh","-c",cmd)` →
  参数注入可致任意命令执行（`${IFS}` 绕空格分词）。
- **[严重 R2]** `skill-direct` 的 `will_path` 前置校验只查字符集/无`/`/≤48，**不查前缀**：
  可写 `theme.package`（`aos_core.c:652` 单独放行 → 改 `state.toml`）或 `cap.`/`goal.`/`net.`/`plan.`
  保留命名空间，且 reason 仍 `skill:<name>` 污染 G4 归因。
- **[高 R3]** `lease_present` 读 `<state>/goal/leases.jsonl`，生产租约表实为
  `<goal>/caps/leases.jsonl`（`aos-caps.c`/`aos-net.c`/`state.rs`）；且仅 `strstr` 弱匹配、
  只在 will_path 含 `net.fetch`/`web.read` 时才查 → 生产真租约永不被认可、伪文件可放行。
- 另有 R4（伪 core 应答可伪造「记账成功」）、R5（plan 文件无完整性/锁/字符集复核）、
  R6（retry 重复副作用与重复记账）、R7（环境变量信任面）、R8（注释与实现不一致）、
  R9（解析层细节）等中高风险。
- 已核实成立的纪律：`field_check` 禁 tab/nl/cr/`|`、未知 kind/谓词拒绝、`run_tool` 是
  `fork+execv` 不经 shell、白名单 `plan.` 的 rest 强制 `[A-Za-z0-9._-]` 1..48、
  账本 path 统一 `plan.<id>.<event>` 无前导斜杠、状态机终态不可重跑、哈希链由 core 独占维护。

## 事实与边界（诚实）

- 本轮**没有改任何 rootfs 文件**：探针在 `/tmp`，46/46 + 4/4 清单不变、pkgG5 tar pins 不变、
  `aos-plan` 仍为 `2c6ffc41…4977`。因此此前 T05 真机证据与 QEMU R3 门禁结论不受影响。
- 注入路径用 IPC 而非物理键盘：严格链无 `/dev/uinput`，`aos>` 输入行未被真人按键驱动；
  桌面 PLAN 行（`PLANS (n)` / `PLAN <id> <status> <ok>/<total>`）仍只在知识视图可见，
  本轮快照为默认 `view=result`，故该行仍由 `aos-desktop` 单测覆盖，**不写成真机已实证**。
- 首条正例被 Pitfall 拦截；两条负例回退 LLM 后停在 busy/队列（既有 SSE 环境缺陷表现）。
- `E2E_PLAN_ROWS=0` / `E2E2_PLAN_ROWS=0` 两行是脚本内 `sh` 引号嵌套写法导致 grep 模式失效，
  **不作判据**；实际 `plan.*` 账本行由直接 `grep '"path":"plan\.'` 输出（新增 4 行）与
  `LEDGER_VERIFY_PASS entries=62` 佐证，另单独核对 `grep -c "plan\." will.jsonl` = 16（注入前）。
- QEMU 门禁：`STRICT_INF_QEMU_RESULT: OK`（见 `../qemu-g5/`）；真机 T05 见 `../real-machine-g5/`。

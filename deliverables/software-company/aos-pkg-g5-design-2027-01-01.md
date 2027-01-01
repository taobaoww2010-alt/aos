# 包 G5 · 目标执行器（多步计划：解析 → 授权 → 逐步执行 → 验证 → 回流）设计评审

- 日期：2027-01-01
- 路线：主体能力路线（功能冻结后）第三步——①G6 能力热插拔 ✅（§4.20）→ ②G4 知识服役回流/泛化 ✅（§4.21）→ **③G5 目标执行器（本包）**
- 对应 VISION：G-5「自主行动——在用户授权范围内持续感知、决策、执行与验证」
- 命名说明：主体能力路线沿用冻结路线编号 G5；与 2026-12-24 桌面重设计「包 G5（NIGHT ATLAS）」编号撞名但不是同一包（桌面 G5 已闭环，见 §4.15）。

## 1. 问题定义（诚实盘点现状）

| 环节 | 现状 | 缺口 |
|---|---|---|
| 目标解析 | agent-chat `extract_goal` 单步规则（「磁盘少于 200MB 提醒我」→ `aos-goald add`）、`extract_cap` 授权话术 | 「先…再…然后…」多步话术无法解析，LLM 兜底只会聊天 |
| 执行 | 单技能直达（DirectSkill，命中已激活低风险 skill）+ 单事件规则触发 | **无多步有序执行**；一步失败后续全断；无步间验证门 |
| 验证 | 规则触发即 notify；skill 执行 WillPatch 归因 | 计划级「整体成功/失败」无人判定；无重试/降级/回滚策略 |
| 回流 | G4 服役归因 `reason="skill:<name>"` | 计划执行不产生可归因事件（G4 地基已就位，G5 直接复用） |
| 审计 | will 账本 `goal.rule.*` / `net.fetch.*` / `cap.registry.*` | 无 `plan.*` 前缀；计划状态不持久 |

## 2. 设计要点

### 2.1 新严格链 C 工具 `aos-plan`（执行器核心，纯 libc）
- **plan 文件**（`/var/lib/aos/plan/<id>.plan`，TSV 严格格式，无 JSON 依赖）：
  ```
  plan <id> title=<...> created=<ts> status=armed|running|done|failed|rolled-back
  step <n> kind=goal-rule|skill-direct|recipe-apply|notify target=<...> verify=<pred> retry=<k> onfail=abort|continue
  ```
  - `verify=<pred>`：步后验证谓词，首批三种——`file-exists <path>`、`goal-present <rule>`、`recipe-status <want>`；谓词不满足按 `onfail` 处理。
- **子命令**：`new`（fail-closed 解析参数生成 plan 文件）/ `run`（逐步执行：执行 → 验证 → 记账 → 下一步）/ `status` / `list` / `rollback`（复用 `aos-recipe` 与 `WillRollback` 回退已执行步骤）/ `cancel`。
- **fail-closed 原则**：任一步执行前核对能力租约（复用 `aos-caps resolve`）；`skill-direct` 步只允许 `SkillStatus::Active` 且低风险技能（与 agent-chat 直达同门槛）；`hold:service`/草稿/retired 一律拒绝。

### 2.2 账本与回流（复用 G4 地基）
- 新账本前缀 `plan.create.` / `plan.step.ok` / `plan.step.fail` / `plan.done` / `plan.rollback`（`aos-core` 白名单扩版，格式同 G4 版本升级）。
- `skill-direct` 步执行写 `reason="skill:<name>"` WillPatch —— G4 的 `aos-distill` 服役归因**零改动**自动记账：计划里的技能执行同样计入服役/泛化（跨上下文复利的关键闭环）。

### 2.3 agent-chat 多步解析（确定性，fail-closed）
- 新 `Route::PlanRun { steps, reply }` + `extract_plan()`：识别「先/然后/再/最后 + 动作词」序列，解析为 ≥2 个步骤时才走 Plan 路径（单步仍走原路径，不抢直达/LLM）；歧义 >4 步或含未知动词 → 回退 LLM。
- 动词→步骤映射首批四类（与 aos-plan kind 一一对应）：设规则（goal-rule）、执行技能（skill-direct）、改配方（recipe-apply）、提醒我（notify）。

### 2.4 mind.rs 契约（aos-ipc）
- `PlanSummary { id, title, status, steps_total, steps_ok, steps_fail }` + chat 桌面 `plan` 视图行（`PLAN <id> <status> <ok>/<total>`）；serde 全 default 向后兼容。

## 3. 诚实边界（先行声明）
1. 首批步骤 kind 只有 4 种；「打开应用/操作 GUI」等不在范围（无 /dev/uinput）。
2. 解析是确定性规则（中文语序枚举），非 LLM 理解；歧义 fail-closed 回退。
3. `verify` 谓词首批 3 种；条件表达式不求值。
4. 回滚覆盖 recipe/goal-rule/skill-direct（willpatch 可回滚）；notify 步不可回滚（发出去就是发出去了）。
5. 真机未实证不写 PASS；QEMU 门禁 + 单测先行。

## 4. 任务分解
- **T01**：`aos-plan.c`（new/run/status/list/rollback/cancel + plan 文件解析 + verify 谓词 + 租约核对）+ `test-aos-plan.sh` 单测。
- **T02**：`aos-core` 白名单扩 `plan.*` 前缀（版本升级）+ `aos-ipc` PlanSummary 契约。
- **T03**：agent-chat `extract_plan()` + Route::PlanRun 执行（调 `aos-plan new`→`run`）+ 桌面 plan 行 + 单测。
- **T04**：打包（inject 清单 45→46）+ pkgG5 tar pins + QEMU 门禁 G 段（多步计划全链：解析→授权→执行→验证→失败回滚→账本）。
- **T05**：真机增量部署（ELF 文件级替换，沿用 G4 办法）+ 全生命周期实证 + 证据自校 + 文档同步。

## 5. 评审结论
- 状态机与账本前缀设计沿用 G6/G4 已验证模式（fail-closed + 白名单扩版 + 审计只记真实迁移）。
- G4 归因接口零改动复用是本包最大杠杆：计划执行直接喂服役/泛化闭环。
- 风险点：`extract_plan` 中文语序覆盖面（单测穷举枚举）；`aos-plan run` 长时执行与 `sh -c '…& wait'` unit 缺陷（G4 记录的既有缺陷，范围外，若影响真机再修）。

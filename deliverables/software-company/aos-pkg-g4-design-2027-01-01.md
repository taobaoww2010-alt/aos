# 包 G4 设计评审：知识服役回流与泛化（2027-01-01）

## 1. 问题定义

冻结路线 G6 ✅ → **G4 知识泛化** → G5 目标执行器。G6 已把「能力」做成可安装/启停/校验的一等公民；G4 要回答的是**知识侧的对称问题**：自沉淀技能（包 B 产物）在激活之后，如何在服役中证明自己、失效时自动退出？

包 B（commit f6ab7e1）已闭环**训练期**管线：

```
账本/事件 → aos-distill → experiences.jsonl + skills-drafts/*/SKILL.md
           → 修复验证（3 连成功）→ hold:attribution → 人审 --approve → active
           → 训练回归（失败>1）→ retired + INVALIDATED
```

**缺口（本包目标）**：技能 `active` 之后的**服役期**没有任何回流——

1. `aos-agent-chat` DirectSkill 路由执行技能时发 WillPatch（`reason="skill:<name>"`），该事件入账本，但 `aos-distill` 的 `analyze()` 对普通路径一律按 `path` 建 subject，`reason` 前缀被忽略 → **技能服役的成功/失败无处归因**；
2. SKILL.md frontmatter 只有训练期 `success/failure`，无服役计数 → 门④「effect_score>0 且跨≥2 个新任务受益」（可塑层 §6.3.3）无法判定；
3. 服役劣化（active 技能直达执行频繁失败）无自动降级，劣技能会永久霸占直达路由。

## 2. 设计要点

### 2.1 服役归因（T01，aos-distill.c）

- `analyze()` 账本解析：`reason` 以 `"skill:"` 开头 → 提取技能名，建/查 `skill.<name>` 服役 subject（复用 `struct subject`，`is_exec=0`）：
  - 非 rollback → `subject_add_ev(ok=1)`；
  - `rollback to generation` → `ok=0` + `subject_add_fail`（pitfall 素材）。
- 训练期与服役期**分离记账**：frontmatter 原 `success/failure` 语义不变（训练期修复验证）；新增：
  - `service_success` / `service_failure`：active 后直达执行成败计数；
  - `tasks`：跨任务受益数——服役成功事件按 ts 排序，与前次间隔 ≥60s 记一个新任务（精简口径，无 request_id 依赖）；
  - `generalized`：`tasks≥2 && service_failure==0` → 1（门④判定素材）。

### 2.2 服役降级与自愈（T01）

- 状态机口径（修正后）：`status=active` 且**最近一次服役事件失败**（回滚归因）→ 降级 `hold:service`（直达路由因 status 非 active 自动停止消费劣技能）；**最近一次服役成功 → 自愈回 active**（不需人审——服役数据本身即评审）；无服役事件保持 active。
  （评审修正：失败仅能经「成功→回滚」窗口归因，failure≤success 恒成立，`f>s` 条件不可触发；改用 last_ok 口径，与训练期 hold:feedback 一致。）
- `--invalidate NAME --why` 人工兜底不变；审计 `service_degraded`/`service_recovered` 只记录真实迁移。

### 2.3 消费端同步（T02，Rust）

- `aos-ipc/mind.rs`：`DistilledSkill` 增 `service_success/service_failure/tasks/generalized: u32`（缺省 0，向后兼容旧 SKILL.md）；契约测试补 `parses_service_fields`。
- `aos-tui :mind`：技能行追加服役计数展示（`svc=3/1 tasks=2`）。

### 2.4 门禁与实证（T03/T04）

- QEMU：verify 脚本增 G4 段——注入含 `skill:` reason 的账本序列 → `distill --apply` → 断言 service 字段、`generalized:1`、注入失败回流后 `hold:service`、恢复回流后回 `active`。
- 真机：重建严格链 aos-distill + Rust TUI → inject → tar → flash → 实证：TUI 直达执行（skill: WillPatch）→ distill 轮转 → SKILL.md service 计数与泛化标志；账本 `LEDGER_VERIFY_PASS` 不回归；桌面/网络回归。

## 3. 分解

| 任务 | 内容 | 门 |
|---|---|---|
| T01 | aos-distill 服役归因+frontmatter 扩展+降级自愈；单测增服役组 | 30+ 组全 PASS |
| T02 | mind.rs 字段+契约测试；TUI :mind 展示 | cargo test PASS |
| T03 | QEMU G4 断言段 | `STRICT_INF_QEMU_RESULT: OK` |
| T04 | 打包/flash/真机实证/证据/文档 | 真机实测，未实证不写 PASS |

## 4. 诚实边界（预期）

- `tasks` 用 60s 时间聚簇近似「任务」口径，非严格 request_id 去重；
- DirectSkill 直达执行不改 `effect_score`（经验级评分仍由训练期事件驱动）；
- 服役失败 pitfall 仅记录不自动生成新技能草稿（G5 目标执行器衔接点）。

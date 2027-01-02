# 包 G5 QEMU 门禁事实（2027-01-02，builder 实测）

## 门禁
- 命令：`cd /home/ubuntu/aos-p8/build/real-machine && AOS_ROOTFS=/tmp/aos-realmachine-l3-rootfs bash verify-strict-inference-qemu.sh`
- 结果：`STRICT_INF_QEMU_RESULT: OK`（R3，EXIT=0；R1/R2 为断言口径迭代：
  R1 挂在「notify not reversible」断言——负例计划当时无 ok 步，rollback 自然不打印该提示，
  改为负例带 1 个成功 notify 步后实证边界；R2 挂在 G6 期硬编码「清单 45 行」host 断言，
  同步为 46 行 + `usr/bin/aos-plan` 检查）。G5 数据链自 R1 起即全 PASS。
- tar pin：100,853,760 B / 1297 成员 / sha256 `5b90e42667def5ded50b9c51f00d2c4d722e3c1cac2841b2136ff40af88af829`
  （双清单 **46 项 + 4 项**；`QEMU_H2_MANIFEST_46=1`、`QEMU_H2_PKG_TAR_OK=1`、host 侧 `H2_CORE_SHA=72fe2dc3…5f04`、
  `H2_CAPS_SHA=e29a3f3e…efec`、能力基线 16 项不变、严格链清单仍 4 项）。

## G5 段实测（serial 摘录见 qemu-pkgG5-G5-excerpt.txt）
- **正例 2 步**：`aos-plan new --id g5ok`（notify + goal-rule；verify=file-exists:/var/lib/aos/will.jsonl、
  goal-present:g5rule）→ `run` 逐步执行（逐步写 `plan.g5ok.step1/.step2` 账本）→ `PLAN_RUN id=g5ok status=done`；
  `QEMU_G5_NOTIFY=1`（goal/notify.jsonl 的 `"sensor":"plan"` JSONL 行）、`QEMU_G5_RULE=1`（aos-goald 落 g5rule）。
- **负例 3 步**：notify ok → notify verify 失败（retry 耗尽 `detail=verify-failed`）→ 余步 skipped →
  `PLAN_RUN id=g5bad status=failed` → `rollback` 打印 `PLAN_ROLLBACK_STEP n=1 action=none (notify not reversible)`、
  `PLAN_ROLLBACK id=g5bad status=rolled-back rolled=0 skipped=1`（诚实边界实证）。
- **G4 复用（skill-direct）**：现场造 `skills-drafts/g5skill/SKILL.md`（status=active、will_path=plan.g5svc.probe）→
  `g5svc` 计划 skill-direct 步执行 → 账本 `QEMU_G5_SVC_ROW=1` 即 `"reason":"skill:g5skill"` 行
  （与 DirectSkill 同一归因契约，G4 段自 run8 起已实证该格式 reason 的服役/泛化链）；
  `PLAN_RUN id=g5svc status=done`。
- **账本**：`QEMU_G5_LEDGER_ROWS=14`（`"path":"plan.` 前缀）、`PLAN_LIST count=3`、
  `QEMU_G5_VERIFY=LEDGER_VERIFY_PASS entries=49`；R3 的 G4/H2/H15 等既有段断言全过（含新 core sha pin）。

## 换版件（G5）
- `usr/bin/aos-plan` 新增 40,528 B `2c6ffc41f0b0a2f6858e4aac480f2fbd5d4a9e6a46d32a238aee9405aae94977`
  （cross2 GCC 15.2.0 + sysroot-p6，NEEDED 仅 libc.so.6）
- `usr/bin/aos-core` 72fe2dc3…5f04（aos_core.c 白名单扩 `plan.`；build.sh strict STRICT_TARGET_PASS）
- `usr/bin/aos-agent-chat` 5,052,424 B `3af4c57e…d400`（static-pie；extract_plan + execute_plan）
- `usr/bin/aos-desktop` 5,999,424 B `928e3f1c…3b6d`（动态；NEEDED {libgcc_s,libm,libc,ld-linux}；plan 视图行）
- `usr/bin/aos-comp-headless` 保持 G4 `c939e145…`；aos-tui/aos-distill/aos-caps/aos-net 等保持 G4 基线。

## 诚实边界（本包 QEMU 门禁）
1. G5 段直接驱动 `aos-plan` CLI 与同契约账本；**自然语言多步解析（extract_plan）与桌面 plan 视图行由 Rust 单测覆盖**
   （agent-chat 64 / aos-ipc 62 / aos-desktop 129+2 / aos-agentd 37 = 294 PASS），QEMU 内 agent-chat 的 SSE 引擎
   在包 B 前即不可用（包 B 前既有缺陷，G4 已记录，范围外）。
2. 步骤 kind 首批 4 类、verify 谓词 3 类、确定性中文语序解析（2..=4 步，歧义/未知动词回退 LLM）。
3. notify 步不可回滚；skill-direct 步回滚只标记 + 审计（需人工 willrollback）。
4. 真机未实证不写 PASS（T05 另行）。

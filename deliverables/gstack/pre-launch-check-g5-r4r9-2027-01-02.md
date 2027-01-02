# G5 加固剩余项「上线前检查」汇编报告 — 分阶段提交 → 统一同步真机

**日期**：2027-01-02
**场景**：上线前检查（安全审计 + 质量门禁 + 根因调查）
**参与成员**：安全卫士（gstack-security-officer）+ 质量门神（gstack-qa-lead）+ 排障手（gstack-investigator）
**基线**：HEAD `aa42e13`，`build/agent-core/aos-plan.c` 1015 行、`test-aos-plan.sh` 12 组 PASS、真机运行 `918f3b19…2ee0`、pkgG5-hardening tar `479323db…dd6a`（100,853,760 B / 1297 成员 / 46+4 清单）

---

## 📌 TL;DR（执行摘要）

- 整体结论：🟡 **有条件通过** —— 安全审计 R4–R7/R9 与 T01 残留差异中，9 类修复可安全落地；4 类必须单独评审。
- 阻塞项数量：**0 个产品阻塞**，但有 1 个准入门（C5 的 `STRICT_INF_QEMU_RESULT: OK`）与 1 个明确不修项（R5 seal）。
- 执行顺序（用户拍板）：**C1→C5 每阶段一个提交，全部提交完成后才做 C6 统一真机同步**；C1–C5 期间真机保持现状不中断。
- 下一步：按 C1–C4 实施源码与单测（每阶段重编 + 12 组门禁），C5 一次性重打 tar/重 pin/跑唯一一次 7 分钟 QEMU，C6 现场读基线后统一部署。

---

## 🎯 核心结论卡片

| 项目 | 内容 |
|------|------|
| Go / No-Go | 🟡 **条件 Go**：C5 QEMU 门禁 OK 后方可进入 C6 真机统一同步 |
| 严重度分布 | 🔴 0（R1/R2/R3 已修） / 🟠 4（R4 伪应答、R6 重复副作用、R7 env 信任面、R9b popen 注入） / 🟡 5（R5 锁与读侧、R9a 解析层、T01 三残留） / 🟢 10 项既有 `QEMU_G5H_*` 断言保持 |
| 关键行动项 | 6 条（C1–C5 提交 + C6 同步），每阶段独立可 revert |
| 建议负责人 | 主理人汇编/收口；安全卫士 C1–C4 实施；质量门神 C5 打包链与门禁；主理人 C6 真机同步 |

---

## 1. 各成员核心结论

### 🛡️ 安全卫士（OWASP+STRIDE 审计）
- 核心判断：R4/R9a/R1 执行前白名单/R2 allowlist/R3 精确前缀/R6 retry 幂等/R5 锁/R7 统一字符集/R9b popen 改造**均可安全修**，判据是「不改现有 12 组断言字符串、不改 `QEMU_G5H_*` 十项语义、不改真机 E2E 四增量」。关键洞察：`will_note()` 只比对 `Event|WillApplied|` 前缀、跳过 reqid 不比对、用 `atoll` 接受任意 generation，伪 core 可绕过 fail-closed 门槛。
- 关键建议：**不放宽 R2 保留前缀重新允许 `plan.*`**；`net.`/`web.` 加入 reserved 会让合法集合变空、直接打断 G5 skill-direct 能力，正确做法是在保留既有拒绝文案后追加最终 allowlist{`net.fetch.`,`web.read.`}。R5 的 seal 完整性行因真机 9~11 个无 seal 存量 `.plan` 与 S1b 篡改用例冲突，**拆出本轮单独评审**。

### ✅ 质量门神（QA 测试与发布）
- 核心判断：C1–C4 每阶段只需「构建机重编 + 12 组单测 + 本阶段新增负向断言」，**QEMU 只在 C5 跑 1 次**（约 7 分钟），本轮不触发 `cargo check`/Rust 四 crate。给出断言字符串速查表、真机统一同步回归清单（现场读基线、增量判据、桌面快照）与完整回滚预案。
- 关键建议：C5 失败按断言定位到具体 revert 阶段（决策树），禁止放宽断言把红变绿；E2E 话术必须用纯 notify 避开 `Pitfall` 特征词；基线数字（count/entries/gen/plan 行/notify 数/PPM sha）一律现场读。

### 🔧 排障手（调试与根因）
- 核心判断：`getenv` 全文件只有 4 处、全在 `main():982-985`，覆盖顺序为 gb→rb→cse→`AOS_PLAN_LEDGER=0` 最后清空 socket（优先级最高）；`AOS_PLAN_STATE_DIR` 只存在于 Rust 侧并转成 `--state-dir`。注入 env 需 systemd drop-in/`systemctl set-environment`，真机 tty1 root autologin + dropbear root 也是 root 等价 → **不构成非特权提权**，真正根因是「环境值未经校验即进入 shell/exec/socket」+ 信任边界未文档化。
- 关键建议：R7 以**统一字符集校验** `[A-Za-z0-9._/-]` 为主（root 与非 root 都成立、harness 零改动），euid 门控降为备选；legacy `verify-tui-network-qemu.sh` 的 SSE 故障是不拷 `/aos/models` 且缺 5~6 处 QEMU 参数对齐，属环境/门禁修，不进本轮阶段提交链。

> 产品官与设计师本次未上场。

---

## 2. 综合审查发现（去重合并后按严重度排序）

| # | 严重度 | 类别 | 位置 | 问题描述 | 建议 | 来源成员 |
|---|--------|------|------|---------|------|---------|
| 1 | 🟠 | 安全 | `aos-plan.c:208-215 will_note()` | WillApplied 无 reqid 回显比对、gen 用 `atoll` 接受任意文本/0/负数、不核尾部 err，伪 core 可伪造记账成功绕过 skill-direct fail-closed | 严格 6 字段解析 + reqid 比对 + `parse_u64_strict` 且 >0；拒绝原因复用 `ledger-unavailable` | 安全卫士 |
| 2 | 🟠 | 安全 | `aos-plan.c:635-649 step_run()` | retry 每轮都先 `step_exec_once` 再 `verify_run`，verify 失败也重复 notify/goald add/recipe apply/WillPatch，放大 G4 服役归因 | 拆「执行阶段/验证阶段」：执行成功但 verify 不过只轮询 verify；notify 用确定性 `delivery_id` 幂等 | 安全卫士 |
| 3 | 🟠 | 安全 | `aos-plan.c:982-990 main()` | 四 env 未校验即进 `execv`/`popen`/socket；`verify_run():455` 的 `recipe-get` 走 `/bin/sh -c` 是真实注入面 | 统一 `path_charset_ok()` 字符集校验 + `popen`→`fork/execv`；文档化为 root 等价信任面 | 安全卫士 / 排障手 |
| 4 | 🟡 | 安全 | `aos-plan.c:329-383 plan_read()` | `pl->id` 未与文件名比对且未查 `/`（路径穿越）、`atol(strchr(...)+1)` 无 NULL 保护、未知/重复 kv 静默吞、>1024 长行拆成幻影 step、第 17 步越界、解析值不过 `field_check` | 加 `plan_id_check` + 严格 tab 分词 + 已知键集合 + 长行拒 + 序号校验 + 每值 `field_check_v` | 安全卫士 |
| 5 | 🟡 | 安全 | `aos-plan.c:302-319 / 857-891` | plan 文件 tmp+rename 无锁/无完整性复核，可并发 run 或直改（S1b 已实证路径存在） | `fcntl(F_SETLK)` 锁 + 读侧严格复核；**seal 完整性行拆出单独评审** | 安全卫士 |
| 6 | 🟡 | 安全 | `aos-plan.c:531-544 / 668-697` | R2 reserved 未含 `net./web./skillsvc.`；R3 用 `strstr` 子串匹配；R1 执行前只是 danger 黑名单 | 保留 reserved 文案后追加 allowlist{`net.fetch.`,`web.read.`}；R3 精确前缀映射租约；R1 抽无副作用 `target_check_rc` 且**保持 step fail 而非 die** | 安全卫士 |
| 7 | 🟡 | 门禁 | `verify-strict-inference-qemu.sh:2281 / :138`、`flash:287` | 任何 C 改动都改 ELF sha，级联 3 处硬编码 pin + tar；C1–C4 中间态门禁必然失败属预期 | C5 一次性重 pin + 重打 tar + 跑唯一一次 QEMU，提交说明写明中间态 | 安全卫士 / 质量门神 |
| 8 | 🟢 | 环境 | `verify-tui-network-qemu.sh` | legacy 门禁不拷 `/aos/models` + QEMU 参数未对齐，SSE 4096 未监听 | **已标注退役（2027-01-02 收官评审，docs-only，见执行状态段）**：脚本头加退役注释、执行行未改；模型/SSE/4096/推理服务由 strict-inf 独家覆盖，其余断言由 `verify-dropbear-e2e-qemu.sh` 与 flash 写盘门卫/既有真机证据委托覆盖（不得写「完全覆盖」）；C5 QEMU 失败不得往此方向排查 | 排障手 |

**明确不修 / 单独评审**：R5 seal 完整性行（存量 plan 迁移 + S1b 语义冲突）、R4 generation 严格单调与 will.jsonl 尾行复核、R2 是否放宽重新允许 `plan.*`、Rust 侧 `AOS_PLAN_BIN`/`AOS_PLAN_STATE_DIR`、`run_tool` 的 `access(X_OK)` TOCTOU 严格化、`Pitfall` 路由优先级。

**收官评审裁定（2027-01-02，三位成员对齐；基线 `d23174a`）**：6 项产品件代码改动 **全部 No-Go / 待前置材料，不得写 PASS**；**唯一 Go 是「Rust 侧两 env 的纯文档边界补齐」**（不动 `main.rs`）。逐项理由：
1. **R5 seal**（🟡/实施回归 🔴，No-Go）：`aos-creg.c:228-338` 已有纯 C SHA-256 原语、实现成本低于初估，但 seal 必须可选（真机存量 `.plan` 无 seal 为历史区间估算，`S1b:197-210` 与 `C1/R1 S6:309-323` 直接改写文件字节后必须走到 `forbidden-key --apply-cmd`/`--unknown-key` 的 step-fail 状态机，`fopen_guard_plan()` 须继续把无 seal 计入 `PLAN_LIST count`）⇒ 删行即旁路；无 keyed MAC、能直改 `<state>/plan/` 者已 root 等价。前置：存量清单与迁移策略、seal 缺失 fail-open/fail-closed 裁定、哈希原语与密钥来源、不破 S1b/S6 的负例设计。
2. **R4 generation 严格单调 + `will.jsonl` 尾行复核**（🟡/实施回归 🔴，No-Go 打包）：`g_generation` 是进程内静态、每次 CLI 归零；`aos-plan.c` 有 7 个 `ledger_note()` 文件级调用点，一次 2 步 skill-direct `run` 实际 4 次，假 core 固定 `|1|42|` ⇒ 加 `gen > g_generation` 后**从同一次 run 的第二次记账起** `will_note` 返 -1：`will_note()` 先 `send()`(:308) 再 `recv`+应答校验(:320-335)，故 WillPatch 已发到假 core、`CORE_REQ …` 已记录，`S8 N_WP=1` / `S9 N_DONE=1` 等字面行数/失败原因断言**不必然变红**；真实变化是 `PLAN_WILL_WARN … rc=-1` 取代 `PLAN_WILL … gen=42`（对 skill-direct 是 `PLAN_DENY … reason=ledger-unavailable`），`g_generation` 不再更新，`ok` 文案「done 与 step 级记账每轮恰好 1 行」从「成功记账 1 行」退化为「发出 1 行但多数被判失败」——污染的是记账成功/行数断言的**语义**与 `PLAN_WILL` 输出契约，非断言必然变红；`aos_core.c:389-392` 取 max(行数, 行内 generation) + C6 `RESULTS:106` `292→295` 证明真账本天然全局单调 ⇒ 收益极窄、成本是全套 K。尾行复核所需 harness 真账本写入器、缺文件策略、与 reqid 的相关性判据均缺。**此项中的「尾行复核」是唯一有实质安全增益方向（C4 诚实边界允许 `AOS_PLAN_CORE_SOCKET=/tmp/rogue.sock`），列后续 P1 优先评审**，需专门设计材料后重开 C1'–C5' 式阶段提交。
3. **R2 放宽 `plan.*`**（🟢/若放宽 🟠，No-Go 不得放宽）：技能可写 `plan.<id>.done` 且带 `reason=skill:<name>` ⇒ 伪造 G4 服役归因、抬高门④ `generalized`；C6 E2E 与 QEMU `QEMU_G5_LEDGER_ROWS` 的 `plan.*` 增量判据失去确定性（假绿）；`aos-caps.c` 全文 0 处 `plan.` ⇒ 放宽须新造 cap 或免租约（＝无能力授予即可写保留命名空间）；并推翻 C1 `898a066` 的冻结口径。
4. **Rust 侧 `AOS_PLAN_BIN`/`AOS_PLAN_STATE_DIR`**（🟡 文档缺口 / 🔴 代码实施回归）：**文档半 Go**（本笔落地），代码半 No-Go。`main.rs:753-761` 的 `plan_state_dir()`/`plan_bin()` 无字符集校验，`run_plan():763-779` 直接 `Command::new`；C 侧 `--state-dir`（`aos-plan.c` `main()` `optval` → `snprintf` 进 `g_state_dir[384]`）**不在 C4 `path_charset_ok()` 的四个 raw `getenv` 范围内**。改 `main.rs` ⇒ 重编 `usr/bin/aos-agent-chat`（46 项清单内）⇒ 全套 K + cargo 四 crate 294 PASS（agent-chat 全 crate 64：`bridge` 7 / `controller` 38 / `engine` 2 / `learn` 3 / `main` 14 / `settings` 0；无 crate 反向依赖但发布门禁口径仍须跑全套），与「本轮未改 Rust」纪律冲突。
5. **`run_tool`/`verify_run` `access(X_OK)` TOCTOU**（🟡 理论，置信度 5/10 / 🟠 实施回归，No-Go）：`run_tool():381`→`:396`、`verify_run():648`→`:663` 两处同型须同改；理论链为管理员把 `AOS_GOALD_BIN` 指到 `/tmp` 下非 root 自有可执行文件后在 `access`/`execv` 间替换（本轮未跑 PoC、标为理论，不作已复现漏洞上报）。严格化 `open(O_PATH|O_CLOEXEC)` + `fexecve`/`execveat` 与 harness 的 shebang 包装器（`wrap_bin()`/`$GS`/`recipe-c4.sh`）存在已知失败路径，威胁 18 组中至少 5 组；且 `execv` 失败 `_exit(127)` 已 fail-closed、能替换路径者已 root 等价。
6. **`Pitfall` 路由优先级**（🟢 设计既定安全门 / 🟠 实施回归，No-Go 不得换序）：`controller.rs:920` 3) `match_pitfall` → `:938` 3b) `extract_plan` 是有意设计（`:935-937` 注释），换序把「已知坑 → 警告并引用账本证据、先确认再执行」的人审门降级；`mind.rs:27 MATCH_THRESHOLD=0.25` 同供 `match_skill`/`match_pitfall`，调阈值波及 294 PASS 中 `aos-ipc` 62 与 agent-chat 64；E2E 纯 notify 话术、四增量判据与快照 `NOTIFY` 判据须重定稿。

**级联代价 K（任一 C/Rust 产品件改动）**：ELF sha → 46/46 + 4/4 清单回算 → `tar --format=ustar` 重打并实测字节/成员/sha（C5「不变」是 10240 B 阻塞因子填充吸收的本次实测、非必然）→ 3 处 pin（`verify:143 H2_TAR_SHA` / `verify:2308 QEMU_G5H_PLAN_SHA` / `flash:293 TAR_SHA`）与 `H2_TAR_BYTES`/`H2_TAR_MEMBERS` 复核 → 唯一一次全量 QEMU（10 既有 + 6 项 C5 新增 `QEMU_G5H_*` + 14 条 `QEMU_G5_*`）→ 唯一一次统一真机同步。Rust 改动额外 cargo/294 PASS 与新 `aos-agent-chat` ELF。**故本轮不夹带任何产品件改动**：零产物变化 ⇒ 不重打 tar / 不重 pin / 不跑 QEMU / 不跑 cargo / 不跑 18 组 / 无真机同步对象（同步次数 0，不是「跳过待补」）。

---

## ✅ 行动清单

| # | 行动 | 负责方 | 紧急度 | 期望完成 |
|---|------|--------|--------|---------|
| 1 | **C1**：R4 reqid+gen、R9a 解析复核、R1 执行前白名单（保持 step fail 文案）、R2 allowlist、R3 精确前缀；新增伪 reqid / `net.foo` 本地拒断言；重编 + 12 组 + 1 commit | 安全卫士 | P0 | 本轮 |
| 2 | **C2**：R6 retry 执行/验证分离 + notify 确定性 delivery_id；新增副作用计数断言；1 commit | 安全卫士 | P0 | 本轮 |
| 3 | **C3**：R5 fcntl 锁 + 读侧严格复核（不含 seal）；新增并发锁/`.lock` 清理断言；1 commit | 安全卫士 | P1 | 本轮 |
| 4 | **C4**：R7 生效值统一 `path_charset_ok()`（raw getenv 前移 + post-990 defense-in-depth + `g_core_socket` 空串哨兵豁免）+ R9b popen→`access`+`fork/execv` + usage/README/ARCHITECTURE 明列四 env 为 root 等价信任面；新增 S7a'/S7b'/S7c/d/e/g/h/i 断言；1 commit | 安全卫士 | P0 | 本轮 |
| 5 | **C5**：最终 ELF → rootfs 文件级替换 → 46/46+4/4 自校 → 重打 tar → 3 处重 pin → 新增 `QEMU_G5H_ENV_CHARSET`/`QEMU_G5H_ENV_PWN` 断言 → 唯一一次 `STRICT_INF_QEMU_RESULT: OK` → 1 commit | 质量门神 | P0 | 本轮 |
| 6 | **C6**（非提交）：全部提交完成后统一真机同步（现场读基线 → 文件级替换 → 双清单 → unit 动态实证 → R1/R2/R3 与 G5/E2E 复测 → 桌面快照 → 证据 4 文件 + 文档同步） | 主理人 | P0 | C5 通过后 |

---

## 🔧 矩阵修订与实施期约束（v2.1 / v3 / v3.1 / v3.2 / v3.3 / v3.4 / v3.5 汇编）

三位成员在汇编报告落盘后又做了八轮只读修订，主理人逐条采纳并合并为最终实施口径（覆盖上文原始 C4 描述）：

1. **R7 定案**：不采用 `geteuid()` 门控 / `AOS_PLAN_TEST_MODE=1`（能注入 env 者已 root 等价，euid 门语义倒置），改用生效值统一 `path_charset_ok()`：绝对路径 + 仅 `[A-Za-z0-9._/-]` + 长度 < cap，否则 `die("env override: bad path charset")`（`die()` 自带 `PLAN_ERR ` 前缀到 **stderr** 且 exit 2）。
2. **【P0】空串哨兵豁免**：`aos-plan.c:990` 的 `AOS_PLAN_LEDGER=0` 会把 `g_core_socket` 置空，而 `will_note():177` 正靠空串返回 -2 → `reason=no-ledger`；`test-aos-plan.sh:28` 全程 `export AOS_PLAN_LEDGER=0`、到 `:142` 才 unset ⇒ 前 8 组 + S1/S1b/S2/S3 全带空串启动。无条件 absolute+charset 会让 `PLAN_TEST_ALL_PASS` 整批假红。实现式固定为：
   ```c
   if (!path_charset_ok(g_goald_bin, …) || !path_charset_ok(g_recipe_bin, …) ||
       (g_core_socket[0] != '\0' && !path_charset_ok(g_core_socket, …)))
       die("env override: bad path charset");
   ```
   空串**豁免且不归一化**成默认路径；`gb/rb` 无条件校验（S7h 反绕过断言锁定）。
3. **长度分支前移**：`:987-989` 用 `snprintf` 写固定 256 缓冲会静默截断，若只查生效值则 `strlen < cap` 恒真、长度分支成死代码；须对 **raw getenv 值** `gb/rb/cse`（`:982-985`）在 snprintf 之前校验（S7i 超长断言锁定）。`AOS_PLAN_STATE_DIR` 不在 C 侧（Rust 侧转 `--state-dir`），不触发 cargo / 四 crate 单测。
4. **断言改名与撤回**：撤回 `export AOS_PLAN_TEST_MODE=1` harness 行、C4 三态门控断言、`QEMU_G5H_R7_ENV_IGNORED=1`（字符集方案下 `AOS_PLAN_LEDGER=0` 仍正常执行清 socket，输出 `PLAN_WILL_WARN … core=off`）；新增 `QEMU_G5H_ENV_CHARSET` / `QEMU_G5H_ENV_PWN=0`，S7b 由「非白名单路径被拒」改为「非法字符被拒」（`/tmp/evil-goald` 合法路径按设计放行，写入诚实边界）。
5. **C5 QEMU 接线四条硬约束**：① guest emit 必须 `2>&1`；② **必须行内 env 赋值、禁止 export 残留**（`aos-qemu-inf-check.sh` 是一次性脚本，`:379-432` 还有 20+ 次 `$P` 调用，残留会级联打挂 `:2266-2290` 一整串 host 断言）；③ guest emit 插 `verify-strict-inference-qemu.sh:416-433`、host assert 插 `:2281-2290`、`:3025` dump 正则已含 `QEMU_G5H_` 无需改；④ 负面标记 `/tmp/g5h-env-pwn` 与 R1 的 `/tmp/g5h-pwn` 区分，S7h 用 `/tmp/g5h-env-pwn2`。
6. **失败归因决策树修正**：`QEMU_G5H_R4_*`/`QEMU_G5_SVC_RUN`/`QEMU_G5_VERIFY`/`QEMU_G4_SVC_ROW`/`QEMU_G5H_R1`/`QEMU_G5H_R2` 挂 → **C1**；`QEMU_G5H_ENV_CHARSET`/`ENV_PWN` 挂 → **C4**；`QEMU_G5_BAD_RUN`/`QEMU_G5H_R6_DUP` 挂 → **C2**；`QEMU_G5_LIST`/`PLAN_ERR` 类 → **C3**；tar/清单/pin 类 → C5 自身口径。若出现「大面积 host 断言失败」，第一嫌疑是 ② 的 env 残留，先查 guest 脚本接线，**不得**据此 revert C1–C4 产品阶段，也不往 legacy SSE/模型方向排查。
7. **实施环境实测修正（双路径口径）**：源码/编译/单测口径为 **`/home/ubuntu/aos`**（该文件树持 `build/agent-core/{aos-plan.c,test-aos-plan.sh,build-plan.sh}`，sha 与本地基线一致、基线重编 + 12 组 `PLAN_TEST_ALL_PASS` 通过）；QEMU 门禁/打包链/rootfs 资产口径为 **`/home/ubuntu/aos-p8`**（唯一存在 `verify-strict-inference-qemu.sh` 的位置，sha `0849d5c4…a30b` 与本地逐字一致，历史 `qemu-g5-hardening/FACTS.md` 亦用此路径）。`/home/ubuntu/aos/build/real-machine` 不存在、无需新建；C5 跑门禁命令为 `cd /home/ubuntu/aos-p8/build/real-machine && AOS_ROOTFS=/tmp/aos-realmachine-l3-rootfs bash verify-strict-inference-qemu.sh`。两者用途不同，不矛盾，也**不要**用 `sync-to-builder.sh` 全量同步去「统一」它们。
8. **口径锁定**：C1 执行前复查是无副作用 `target_check_rc()` → **step fail 而非 die**，`forbidden-key --apply-cmd` 文案零改动；C3 读侧 `field_check_v()` 与 R8 同款字节级规则（禁 `<0x20`/0x7f/`|`，**不得禁 ≥0x80**，否则中文 title 的 NL E2E 话术被误拒），`fopen_guard_plan()` 用 warn-and-skip 变体保证无 seal 存量 `.plan` 仍计入 `PLAN_LIST count`；R4 本轮只做 reqid 比对 + gen 全数字且 >0，不改 `test-aos-plan.sh:134` 固定 `|1|42|`。
9. **【v3.2】S7j 锁 `LEDGER=0` 优先级语义**：`AOS_PLAN_LEDGER=0` 时现行语义是**完全忽略** `AOS_PLAN_CORE_SOCKET`；若 raw `cse` 校验无条件前移，`AOS_PLAN_LEDGER=0` + 非法 socket 组合会从 `reason=no-ledger` 变成 `PLAN_ERR env override: bad path charset`（未申报口径变更）。实现把 raw `cse` 检查放进该分支内或加 `!(ledger_off && strcmp(ledger_off,"0")==0)` 守卫；`gb/rb` 仍无条件校验。断言 `PLAN_DENY kind=skill-direct .*reason=no-ledger` 且不得出现 `PLAN_ERR`。若选择不加守卫须记为有意口径变更并同步 S7d/S7j + CHANGELOG/本报告，禁止让断言迁就实现。
10. **【v3.2】行号基线**：v1–v3.1 全部 `aos-plan.c` 行号基于 HEAD `aa42e13`（1015 行）；实施期文件已增长，按**函数名/结构体**定位。S7i 长度分支有备选 B（`snprintf` 返回 `>= cap` 即 die），输出同一文案。两类失败层级不得混写：`AOS_PLAN_CORE_SOCKET` 长度 [108,255] 且字符集合法 → raw 放行 → `will_note():178` 返 -1 → skill-direct `reason=ledger-unavailable`；≥256 才是 `PLAN_ERR env override: bad path charset`。
11. **【v3.3】S7j 用例可落地性更正**：C1 的 `skill_direct_preflight()` 已有显式 allowlist（仅 `net.fetch.*`/`web.read.*`，且必然要真租约），`demo.s7j` 之类会被 `bad-will-path reserved-prefix …` 在 preflight 拒掉、根本到不了 `ledger_note()` ⇒ 拿不到 `reason=no-ledger`，属「用例没跑起来」型假绿。正确口径：复用 `test-aos-plan.sh:109-110` 的 `net-skill`（`net.fetch.site`）+ `:119` 的 8 字段 TSV 真租约，`new --id s7j … --step-kind skill-direct --step-target net-skill --step-kind notify …`（2 步）后 `AOS_PLAN_LEDGER=0 AOS_PLAN_CORE_SOCKET='/tmp/evil;bad' … run s7j 2>&1`。QEMU guest 需重建 `printf 'cap\tnet.fetch\trule\tg5svc\tactor\ttui\tgranted\t<ts>\n'` 租约并跑完 `rm -f`，三条显式反证标记 `QEMU_G5H_ENV_PRIO` / `QEMU_G5H_ENV_PRIO_ERR=0` / `QEMU_G5H_PRIO_CLEAN=1` 插 `:2281-2290`。预算无新增压力：`LEDGER=0` 时空串返 -2 不发 WillPatch，`cmd_new` 只打 `PLAN_WILL_WARN … core=off`，`QEMU_G5_LIST/LEDGER_ROWS/VERIFY` 均在 `:433` 之前 emit ⇒ `count=[3-9]`/`[1-9]` 零影响。
12. **【v3.4】S7j 单次捕获硬约束**：`QEMU_G5H_ENV_PRIO` 与 `QEMU_G5H_ENV_PRIO_ERR` 必须共用**一次** `S7J=$(… run s7j 2>&1)` 捕获，不得各跑一次 `run`。理由与 C2 的「retry 重复副作用/重复记账」同类：门禁断言自身不得引入重复执行（`cmd_run` 允许 failed 计划重跑，第二次会重写 plan 文件并多一次 `ledger_note` WARN 噪声，且两个标记不再覆盖同一份输出，失败时分不清是产品件还是 harness）。双基线行号留档：矩阵正文行号基于 HEAD `aa42e13`（`aos-plan.c` 1015 行 / `verify-strict-inference-qemu.sh` 3028 行），实施期按函数名定位，两套行号不混用。
13. **【v3.5】组数口径**：C1 后 15 组、C2 后 16 组，C3/C4 落地后还会再增；**C5 的四文档同步（PROGRESS §4.22/§7、README 边界、CHANGELOG 顶部、ARCHITECTURE / §5 环境表）与本报告须写最终实际组数，不得沿用「12 组」**，且要与各阶段 commit message 的组数一致。另确认 S7j 单次捕获在 C2 之后仍必要（C2 只消除「同一次 run 内 retry 的重复副作用」，消不掉 harness 重复调 `run`：failed 步仍会重跑）；C6 增量判据（`notify +2` / `plan.* +4` / `count +1` / `entries 递增` / `AgentReply`）不受 `delivery_id` 确定性化影响；QEMU 仍只在 C5 跑一次。

---

## ⚠️ 待完善 / 已知局限

- 本报告为**只读静态核验 + 现有证据交叉比对**，未跑 PoC、未连 QEMU/真机、未重编 ELF；R4/R9b 的「可伪造/可注入」由代码路径与 S1b/R3 实证推得。
- 每阶段 commit 独立可 `git revert`；C5 失败按断言定位到 C1/C2/C3/C4 具体阶段，禁止放宽断言或延长 sleep 把红变绿。
- C1–C5 期间真机保持 `918f3b19…2ee0` 不中断，**不逐阶段部署**；C6 是唯一真机同步点。
- 已知坑：`AOS_PLAN_LEDGER=0` 优先级高于 `AOS_PLAN_CORE_SOCKET`（新断言须放 `test-aos-plan.sh:142` unset 之后），且空串是 `will_note()` 的合法关账本哨兵（C4 字符集校验必须豁免）；真机/guest `sha256sum` 只能是 `/usr/bin/busybox sha256sum`；两条 socket 契约不混用；勿跑完整 `inject-tui-network.sh`；`sync-to-builder.sh` 带 `--delete`；构建机双路径：编译/单测用 `/home/ubuntu/aos`、QEMU 门禁/打包链用 `/home/ubuntu/aos-p8`（勿混）；`die()` 输出在 stderr 所以 guest/单测断言须 `2>&1`；env 用例一律行内赋值禁止 export 残留。
- 基线数字（count/entries/gen/plan 行/notify 数/PPM sha）必须现场读；`E2E_PLAN_ROWS=0`、`R2_THEME_WILL_DELTA=5` 是口径坑，不作判据。

---

## 📚 成员产出索引

- gstack-security-officer（安全卫士）原始产出：R4–R9 最小修复/风险评级/T01 三问/阶段划分全评估 + R7 修订（字符集校验替代 euid 门控）+ 【P0】空串哨兵豁免实施式 + 构建机路径实测修正（`/home/ubuntu/aos`）
- gstack-qa-lead（质量门神）原始产出：门禁/验收矩阵 v1（命令、python 假 core 口径、期望字符串速查、真机清单与回滚 / 13 条坑）+ v2（按 C1–C6 重排、失败归因决策树）+ v2.1（C4 字符集方案断言替换、P0 空串哨兵、决策树归属修正）+ v3（空串豁免实现式、S7h 反绕过）+ v3.1（C5 接线四条、S7i 长度分支、级联失败诊断分叉）+ v3.2（S7j LEDGER=0 优先级语义锁定、S7i 备选 B、行号基线、失败分层）+ v3.3（S7j 落地口径更正、预算修正、三条显式反证标记）+ v3.4（S7j 单次捕获硬约束、双基线行号）+ v3.5（C1/C2 提交实况、最终组数口径、单次捕获在 C2 后仍必要）
- gstack-investigator（排障手）原始产出：env 信任面根因、legacy QEMU 门禁与 `Pitfall` 优先级结论 + 实现级修正（`snprintf` 截断致长度分支死代码、C4/C5 门禁接线要点、C5 重 pin 级联清单与历史证据不回改）+ v3.2 三点残余细节

> 最终交付矩阵 = v1 + v2 + v2.1 + v3 + v3.1 + v3.2 + v3.3 + v3.4 + v3.5 合并，与本报告「矩阵修订与实施期约束」一节口径一致。

---

## ✅ 执行状态更新（2027-01-02 收官）

本报告为 C1–C5 阶段开工前的只读汇编，上述「C6 待做 / 准入门」描述记录的是当时状态。实际执行结果：

- C1 `898a066` / C2 `5811f6e` / C3 `2390b48` / C4 `fc9e16a` / C5 `4061172` 五个阶段提交全部完成并统一推送 `aa42e13..4061172`，18 组 `PLAN_TEST_ALL_PASS`，最终 ELF `9dca31f8…c02f5b`。
- C5 唯一一次 QEMU 门禁 `STRICT_INF_QEMU_RESULT: OK`，6 项新 `QEMU_G5H_*` 全符合；tar `ca2ff324…be99`（100,853,760 B / 1297 成员实测不变），4 处 pin 一致。
- **C6 统一真机同步 ✅ PASS**：2 件文件级增量替换、46/46+4/4、unit 双进程动态实证、R1/R2/R3 与 G5 全链复测、自然语言 E2E `p6f319669 done` 四增量判据全满足、负例 fail-closed、`LEDGER_VERIFY_PASS`、2560×1600 桌面快照与证据 4 文件自校 3/3。详见 `build/real-machine/evidence/2027-01-02/real-machine-g5-c6/`。
- 「明确不修 / 单独评审」清单与全部诚实边界仍然有效（见上节）。

## ✅ 收官评审裁定（2027-01-02，三成员对齐；本节为纯文档收尾依据）

C6 收官后，主理人组建 `gstack-g5-finale` 对本报告第 61 行「明确不修 / 单独评审」6 项 + 第 8 行 legacy 门禁做收口评审；三份只读结论逐条对齐，**6 项产品件代码改动全部 No-Go / 待前置材料，不得写 PASS**；**唯一 Go 是「Rust 侧 `AOS_PLAN_BIN`/`AOS_PLAN_STATE_DIR` 的纯文档边界补齐」**（`main.rs` 逐字不动）。逐项裁定、级联代价 K、后续 P1 优先评审方向（`will.jsonl` 尾行复核）与「零产物变化 ⇒ 不重打 tar / 不重 pin / 不跑 QEMU / 不跑 cargo / 不跑 18 组 / 无真机同步对象」的论证见上文「收官评审裁定」段。

- 本笔为 **`docs` 类 1 个独立 commit**，范围恰好 4 个 `.md`：`README.md`、`docs/ARCHITECTURE.md`、`CHANGELOG.md`、本报告；显式 `git add`，不带入 5 个既有 untracked（3 个 `.miora` + 2 个 H2.5 文档）。
- 门禁/验收矩阵 v4（质量门神）分支 A：A1 范围自校（`git diff --cached --name-only` 恰好 4 个 `.md`，`git diff --exit-code -- build/ compositor/ VERSION`）、A2 零产物变化正向证明（pins / 18 组 / `PLAN_TEST_ALL_PASS:525` / 脚本 sha `11c8bde4…31f7`、`aos-plan.c` `3d3ce40b…dc22c`、`test-aos-plan.sh` `4b69475c…610616`）、A3 文档内部一致性（4 文件均出现两个 env 名 + `--state-dir 未过 path_charset_ok`；**不得出现本轮新增的** QEMU/真机/单测 PASS 声明）、A4 提交卫生。
- 纪律：「先阶段提交、全部提交完成后才统一真机同步」在本分支自动满足——**同步次数 = 0**（无换版件、同步对象集合为空），不是「跳过一次待补」；`build/real-machine/evidence/2027-01-02/real-machine-g5-c6/` 仍是最后且唯一一次真机同步记录。
- 分支 B（R4 `will.jsonl` 尾行复核专门设计材料 + C1'–C5' + S'）为**下一轮候选，本轮不实施、不得写 PASS**；准入门四项（威胁模型判据、harness 假 core 递增 gen 的有意口径变更、guest/host 落点与预算、级联清单与唯一一次 QEMU/真机同步承诺）缺一不可。
- `PROGRESS-REPORT.md:410/:433` 的「C6 未做 / 真机仍 T02 加固版」状态漂移由质量门神登记（矩阵 v4 §8），**不在 4 文件 commit `0814957` 内夹带**，已由**另笔 `docs(legacy-gate)` 独立提交**收口（同时修 `:433` 的「SSE 待修」「legacy 属环境/门禁修」两处措辞）。
- 该另笔同时完成 **legacy `verify-tui-network-qemu.sh` 标注退役**（脚本头退役注释块、执行行未改）、`PROGRESS-REPORT.md` §7 新增 `0h9`、`docs/ARCHITECTURE.md` **v1.10 → v1.11** 与 §5.4.10 退役条目、README 边界段与 CHANGELOG 顶部条目同步；仍为纯文档/注释行、零产物变化，不触发 K/QEMU/真机/cargo/18 组。

> 本报告由软件工坊 AI 协作生成，关键决策请由工程负责人复核。

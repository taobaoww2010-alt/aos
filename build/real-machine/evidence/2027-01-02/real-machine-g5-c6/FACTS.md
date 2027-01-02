# 包 G5 加固 C6 统一真机同步 — 事实与诚实边界（2027-01-02）

## 目标与结论

用户拍板顺序「**先按照阶段提交，然后再同步真机**」：C1–C5 五个阶段提交全部完成并统一推送 `aa42e13..4061172` 后，本轮做**唯一一次**真机同步与全链实证。C1–C5 期间真机保持 T02 加固版不中断、不逐阶段部署。

**结论：PASS**。

| 环节 | 实证 |
|---|---|
| 打包链（C5） | 最终 ELF `9dca31f8…c02f5b` 进 rootfs、46/46 + 4/4 自校、重打 tar `479323db…dd6a` → `ca2ff324…be99`（100,853,760 B / 1297 成员实测不变）、4 处 pin 一致、唯一一次 `STRICT_INF_QEMU_RESULT: OK`（约 6m47s） |
| 统一推送 | `aa42e13..4061172`，五个阶段提交一次性上线，未逐阶段 push |
| 真机部署 | 文件级增量替换 2 件（`/usr/bin/aos-plan` + `/AOS_TUI_NETWORK_MANIFEST.txt`）、备份 `/tmp/g5r-backup/` 3 文件自校、清单回算 46/46 + 4/4、`daemon-reload` + `restart` |
| unit 双进程 | 精确 kill chat `11968` → T+1 `activating MAINPID=0` → T+5 `active MAINPID=12006` / 新 chat `12009`；journal `status=1/FAILURE` → `Scheduled restart job, restart counter is at 2` → `Started` |
| R1 | `PLAN_ERR step target: forbidden key --apply-cmd (kind=recipe-apply)`，无 plan 文件、`/tmp/c6-r1-pwn` 不存在 |
| R2 | `reserved-prefix theme.` → `PLAN_DENY`、`status=failed` |
| R3 | 真 TSV 租约放行 `PLAN_WILL path=net.fetch.c6svc gen=292`、`"reason":"skill:c6skill"` 1 行、`c6svc status=done` |
| G5 全链不回归 | 正例 `c6ok done`、负例 `c6bad` verify-failed→failed→rolled-back（notify 不可回滚）、`c6can cancelled`、`PLAN_LIST count=16` |
| 自然语言 E2E | `p6f319669 status=done`，`AgentReply` 含 `PLAN_RUN`、`CopilotState idle`；count 16→17、entries 308→313、notify 18→20、plan 行 60→64 |
| 负例 fail-closed | 未知动词走知识直达、5 步超上限走 LLM busy，`PLAN_LIST count` 均不变 |
| 账本 | `LEDGER_VERIFY_PASS entries=313`（E2E 后）→ `315`（终检），哈希链全程有效 |
| 桌面 | 2560×1600 自转快照目视 NIGHT ATLAS 全要素，HISTORY 含 `NOTIFY: 统一同步巡检开始/完成` 与本轮用例回执 |

## 被测基线必须分版（现场读，不硬编码）

| 项 | 部署前（T02 加固版） | 部署后（C1–C4 累计最终版） |
|---|---|---|
| `/usr/bin/aos-plan` | `918f3b19…2ee0`，40,632 B | `9dca31f8…c02f5b`，45,360 B |
| `/AOS_TUI_NETWORK_MANIFEST.txt` | `a417e514…9aec` | 回算，含 `usr/bin/aos-plan` = `9dca31f8…c02f5b` |
| `aos-agent-runtime.service` | `8c966a60…342` | **不变**（本轮无 unit 改动） |
| pkgG5 tar | `479323db…dd6a` | `ca2ff324…be99`（C5 重打，字节/成员数实测不变） |
| 单测组数 | 12 | **18 组 `PLAN_TEST_ALL_PASS`** |

现场基线：`B_LIST=11` / `B_ENTRIES=282` / `B_PLANROWS=42` / `B_NOTIFY=14` / `B_MAINPID=6059`；E2E 注入前二次基线 `LIST=16` / `entries=308` / `notify=18` / `planrows=60`。历史证据里的 110→114 / 38→42 / gen=94 只是示例，不作判据。

## 五个阶段提交（按用户顺序，先提交后同步）

| 阶段 | commit | 内容 | 组数 |
|---|---|---|---|
| C1 | `898a066` | R4 reqid/gen 严格应答、R9a 解析复核、R1 执行前白名单（step fail 不 die）、R2 allowlist、R3 精确前缀租约 | 15 |
| C2 | `5811f6e` | R6 retry 执行/验证分离 + notify 确定性 `delivery_id` 幂等 | 16 |
| C3 | `2390b48` | R5 `fcntl` 运行锁 + 读侧严格复核（不含 seal） | 17 |
| C4 | `fc9e16a` | R7 raw `getenv` 字符集/长度/优先级守卫 + 空串哨兵豁免 + R9b `popen`→`fork/execv` | 18 |
| C5 | `4061172` | 打包链统一重 pin + 唯一一次 QEMU 门禁 + 证据 + 四文档 + 汇编报告 | 18 |
| C6 | 非阶段提交 | 全部提交完成后统一真机同步（本文件） | — |

## C4/C5 门禁口径（与汇编报告 v3.5 一致）

- R7 不采用 euid 门控 / `AOS_PLAN_TEST_MODE`（能注入 env 者已 root 等价）；用 `path_charset_ok()` 对 **raw getenv 值**在 `snprintf` 截断前校验（避免长度分支死代码），post-990 defense-in-depth 且豁免 `g_core_socket` 空串哨兵，`ledger_disabled` 守卫保住 `AOS_PLAN_LEDGER=0` 覆盖 `AOS_PLAN_CORE_SOCKET` 的优先级（S7j）。
- C5 新增 6 项 `QEMU_G5H_*` 断言实测：`ENV_CHARSET=env override: bad path charset`、`ENV_PWN=0`、`ENV_PRIO=PLAN_DENY … reason=no-ledger`、`ENV_PRIO_ERR=0`、`PRIO_CLEAN=1`、`R6_DUP=1`；10 项既有断言不动，`QEMU_G5_LIST … count=3` / `LEDGER_ROWS=13` / `QEMU_G5_VERIFY=LEDGER_VERIFY_PASS entries=50` 全过。
- 接线四条硬约束：`die()` 走 stderr 故 emit 带 `2>&1`；行内 env 赋值禁 `export` 残留；emit 落 G5 基线 emit 之后、host assert 落断言簇；负面标记 `/tmp/g5h-env-pwn` 与 R1 的 `/tmp/g5h-pwn` 区分，S7j 两个标记共用一次 `run` 捕获。
- `QEMU_G5H_R4_FORGED` 为条件项，guest 无现成假 core 故**未加**，已在 C5 FACTS 如实记录；R4 由 18 组单测 `C1/R4：伪 reqid / gen=0 / gen=abc 应答一律拒` 覆盖，不伪造证据。
- 构建机双路径：源码/编译/单测 `/home/ubuntu/aos`；QEMU 门禁/打包链/rootfs `/home/ubuntu/aos-p8`。勿用带 `--delete` 的 `sync-to-builder.sh` 去「统一」。
- `H2_TAR_BYTES` 校正：最终 ELF +4,728 B 确改变文件头长度，但 `tar --format=ustar` 10240 B 阻塞因子尾部填充吸收 4,608 B ⇒ 本次实测字节/成员数不变，故 `100853760` / `1297` 保持；verify 注释已勘误为「不是必然不变、是本次实测不变」。

## 诚实边界 / 已知局限

- **R5 seal 完整性行未进本轮**（真机 9~11 个无 seal 存量 `.plan` 与 S1b 篡改用例冲突），单独评审；R4 generation 严格单调、`will.jsonl` 尾行复核、R2 放宽重新允许 `plan.*`、Rust 侧 `AOS_PLAN_BIN`/`AOS_PLAN_STATE_DIR`、`run_tool` TOCTOU 严格化、`Pitfall` 路由优先级调整均列为单独评审。
- 四 env（`AOS_GOALD_BIN`/`AOS_RECIPE_BIN`/`AOS_PLAN_CORE_SOCKET`/`AOS_PLAN_STATE_DIR` 相关）为 **root 等价信任面**：字符集校验只防「非法字符/超长值进入 shell/exec/socket」，合法但非白名单路径按设计放行，不构成非特权提权防护。
- `Pitfall` / 知识直达优先于 `extract_plan` 当前实现未改，故 E2E 话术必须用纯 notify；含 `--sensor uptime_s` 的 goal-rule 话术会被 `match_pitfall` 命中 → `Route::Pitfall`，不生成计划。
- 桌面 `PLAN` 行仍只在知识视图 `:caps` 可见；严格链无 `/dev/uinput`，本轮未驱动交互键，快照由 SIGUSR1 触发自转，属目视证据而非交互实证。
- 动态实证第一次 `KILL_CHAT=11910` 误抓 sh 命令行，实际杀 MainPID；已如实记录并按 `ps -o pid,comm` 精确匹配重做，决定性证据以第二次为准。
- `E2E_PLAN_ROWS=0` / `E2E2_PLAN_ROWS=0` 是脚本引号嵌套导致 grep 失效、`R2_THEME_WILL_DELTA=5` 是累计计数，三者**不作判据**；本轮用直接 `grep -c '"path":"plan\.'` 与 entries/count/notify 增量判。
- 两条 socket 契约不混用：`/run/aos/aos/ipc.sock` 为 Rust `aos-ipc` NDJSON（`AgentPrompt`），`/run/aos/aos-core.sock` 为 C `aos-core` 的 `|` 分隔账本协议；`aos-ipc-probe` 不进 46 项清单。
- 真机/guest `sha256sum` 只能是 `/usr/bin/busybox sha256sum`；勿跑完整 `inject-tui-network.sh`（PSK/regdb/wpa 重建）。

## 回滚预案

`/tmp/g5r-backup/` 内 `aos-plan.bak` + `AOS_TUI_NETWORK_MANIFEST.txt.bak` + `SHA256SUMS`（3/3 OK）→ 逆向 `cat >` → 清单回算 → 46/46 + 4/4 自校 → `daemon-reload && restart` → 按 [3] 动态实证复测。其他备份点：`/tmp/g5h-backup/`、`/root/pre-g5-bak/`、构建机 `/tmp/aos-plan-bak/{C1..C4}-aos-plan`。unit 只回 `8c966a60…342`，**绝不回** `1d35c05f…c37`（`wait $CPID $APID` 缺陷）。C5 若需 revert，3 处 pin 与重打的 tar 必须一起回退到 `479323db…dd6a` / `918f3b19…2ee0`。

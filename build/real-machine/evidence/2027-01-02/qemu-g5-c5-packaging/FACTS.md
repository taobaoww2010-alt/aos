# 包 G5 加固 C5 打包链 + 唯一一次 QEMU 门禁事实（2027-01-02，builder 实测）

## 1. 门禁命令与结果

- 命令：`cd /home/ubuntu/aos-p8/build/real-machine && AOS_ROOTFS=/tmp/aos-realmachine-l3-rootfs bash verify-strict-inference-qemu.sh`
- 结果：**一次通过（R1 PASS）**，`QEMU_SCRIPT_RC=0` / `STRICT_INF_QEMU_RESULT: OK serial=/tmp/aos-strict-inference-qemu/serial.log`；ssh 侧 `QEMU_RC=0`，耗时约 6 分 47 秒。
- 证据量：`qemu-pkgG5C5-RESULTS.txt` 786 行 / 39,533 B；串口 `serial.log` 1200 行；`qemu-pkgG5C5-G5H-excerpt.txt` 33 行（G5/G5H/C5 关键串口行 + 账本/清单 pin 行）。
- 本轮 C1–C5 **只在 C5 跑这一次** QEMU 门禁；C1–C4 各自只做「构建机严格链重编 + `test-aos-plan.sh` 单测 + 记录 ELF sha」，未动 tar/清单/pins。失败归因决策树本轮未触发（无红）。
- 构建机严格链单测（本目录 FACTS 生成时独立复跑）：`cd /home/ubuntu/aos && PLAN_BIN=/tmp/aos-plan-out/aos-plan GOALD_BIN=/tmp/aos-goald-out/aos-goald bash build/agent-core/test-aos-plan.sh` → **18 组 `PLAN_TEST_ALL_PASS`**，`grep -c '^ok "' build/agent-core/test-aos-plan.sh` = 18。本地源码与构建机逐字一致：`aos-plan.c` `3d3ce40b…dc22c`、`test-aos-plan.sh` `4b69475c…610616`。
- Rust 四 crate 单测与 `cargo check` **本轮不触发**：C1–C5 全部为 C 侧源码、门禁脚本、pins/清单/tar 与文档，未改 Rust。

## 2. 构建机双路径口径（C5 实测，避免 C6 踩坑）

| 口径 | 路径 | 内容 |
|---|---|---|
| 源码 / 严格链编译 / 单测 | `/home/ubuntu/aos` | `build/agent-core/{aos-plan.c,build-plan.sh,test-aos-plan.sh}`；`/tmp/aos-plan-out/aos-plan` |
| QEMU 门禁 / 打包链 / rootfs 资产 | `/home/ubuntu/aos-p8` | `build/real-machine/verify-strict-inference-qemu.sh`；`/tmp/aos-realmachine-l3-rootfs`；`/tmp/aos-rootfs-tui-infer-pkgG5.tar` |

- `/home/ubuntu/aos/build/real-machine` **不存在**，勿新建；历史 `qemu-g5-hardening/FACTS.md` 的门禁命令同为 `aos-p8` 口径。
- 未跑 `build/sync-to-builder.sh`（带 `--delete`，同步后需 `build/p8-spike/apply-pins.sh` 回补 pins）；未跑完整 `inject-tui-network.sh`（会触发 PSK/regdb/wpa 重建等已知坑）；C5 只做 1 件文件级增量替换 + 针对性 `scp` 门禁脚本。

## 3. 打包链（文件级增量替换 → 清单回算 → 重打 tar → pins 回写）

| 项 | T02 加固版（真机现状） | C5 最终版（本轮门禁准入门） |
|---|---|---|
| `usr/bin/aos-plan` | `918f3b19…2ee0`（40,632 B） | **`9dca31f8a90e5ef028cdf8b981070b17b2be9066b6b322ef1cb74f424ac02f5b`**（45,360 B） |
| `usr/lib/systemd/system/aos-agent-runtime.service` | `8c966a60…342` | 不变 |
| `AOS_TUI_NETWORK_PATHS.txt` / `MANIFEST.txt` | 46 / 46 | 46 / 46（重算后 `sha256sum -c` 46 OK） |
| `AOS_STRICT_INFERENCE_MANIFEST.txt` | 4 / 4 | 4 / 4（4 项不含 `aos-plan`，现场核实未变） |
| tar 字节 / 成员 | 100,853,760 / 1297 | **100,853,760 / 1297（现场实测不变）** |
| tar sha256 | `479323db…dd6a` | **`ca2ff324c6a028625f4413cb1fbdec59e150dd80e46719f510c63110e5cdbe99`** |

- 字节数勘误：ELF 40,632→45,360 B（+4,728 B，512 块对齐后 +4,608 B）确实改变文件头长度，但 `tar --format=ustar` 默认 10240 B 阻塞因子的尾部填充吸收了这 4,608 B，故重打后字节数/成员数实测仍不变；**不是「必然不变」，是本次实测不变**，`H2_TAR_BYTES`/`H2_TAR_MEMBERS` 已按新 tar 现场复核、保持 `100853760`/`1297`。
- 门禁实证串口/host 行：`H2_TAR_BYTES=100853760`、`H2_TAR_SHA=ca2ff324…be99`、`H2_TAR_MEMBERS=1297`、`QEMU_H2_PKG_TAR_OK=1`、`QEMU_H2_MANIFEST_46=1`、`H2_STRICT_MANIFEST_LINES=4`。
- 四处 pin 回写：`verify-strict-inference-qemu.sh` `H2_TAR_SHA`（新 sha）、`QEMU_G5H_PLAN_SHA` host 断言（新 ELF sha，同行 die 文案同步）；`flash-tui-rootfs-to-realmachine.sh` `TAR_SHA`（新 sha，注释 pins 同步）；`H2_TAR_BYTES` 实测不变故不改值、已在注释中写明勘误。门禁脚本本地与 `/home/ubuntu/aos-p8` 侧 sha 一致 `11c8bde4…31f7`。

## 4. 新增 QEMU_G5H_* 断言接线与实测（6 项新增 + 1 项基线 pin 改值）

接线四条硬约束（v3.1）：`die()` 输出 stderr ⇒ 全部 `2>&1`；env 一律**行内赋值**，禁 `export` 残留（guest 一次性脚本后面还有 20+ 次 `$P` 调用，残留会级联打挂 host 断言簇）；负面标记 `/tmp/g5h-env-pwn` 与 R1 的 `/tmp/g5h-pwn` 区分；emit 落在所有 `QEMU_G5_*` 基线 emit 之后，`:3025` serial dump 正则已含 `QEMU_G5H_`，无需改。

| 断言（host `grep -q`） | 实测串口值 | 归属 |
|---|---|---|
| `QEMU_G5H_ENV_CHARSET=env override: bad path charset` | 同左 | C4/R7 坏 `AOS_RECIPE_BIN` 字符集被 `main()` die 拒（用 `list` 触发，不新增 plan 文件） |
| `QEMU_G5H_ENV_PWN=0` | 同左 | C4 注入命令未执行 |
| `QEMU_G5H_ENV_PRIO=.*reason=no-ledger` | `PLAN_DENY kind=skill-direct path=net.fetch.g5svc reason=no-ledger` | C4/S7j：`AOS_PLAN_LEDGER=0` 完全忽略非法 `AOS_PLAN_CORE_SOCKET`，空串哨兵豁免 |
| `QEMU_G5H_ENV_PRIO_ERR=0` | 同左 | S7j 反证：未对非法 cse 触发 `PLAN_ERR env override` |
| `QEMU_G5H_PRIO_CLEAN=1` | 同左 | S7j 临时 8 字段 TSV 租约用完即删 |
| `QEMU_G5H_R6_DUP=1` | 同左 | C2/R6：verify 失败只轮询验证，`"message":"bad step"` 通知恰好 1 行 |
| `QEMU_G5H_PLAN_SHA=9dca31f8…c02f5b`（改值） | 同左 | 被测最终 ELF 基线自证 |

- S7j 仅一次捕获 `S7J=$(AOS_PLAN_LEDGER=0 AOS_PLAN_CORE_SOCKET='/tmp/evil;bad' $P --state-dir "$G5SD" run s7j 2>&1 || true)`，`ENV_PRIO` 与 `ENV_PRIO_ERR` 共用同一份输出；复用 `g5skill`（`net.fetch.g5svc`）+ `cmd_new` 2 步（skill-direct + notify），**不使用 `demo.s7j`**（C1 allowlist 只认 `net.fetch.*`/`web.read.*`）。
- `QEMU_G5_LIST=…PLAN_LIST count=3`、`QEMU_G5_LEDGER_ROWS=13`、`QEMU_G5_VERIFY=LEDGER_VERIFY_PASS entries=50` 均在新增 emit 之前产出，预算零影响；既有 10 项 `QEMU_G5H_*` 语义与文案不动。
- **`QEMU_G5H_R4_FORGED` 为条件项，本轮未加**：guest 内无现成假 core 可构造「伪 reqid 应答」，不伪造证据；R4 由 C1 的 18 组单测 `C1/R4：伪 reqid / gen=0 / gen=abc 应答一律拒（且确已发出 WillPatch）` 覆盖。

## 5. 阶段提交与真机状态（诚实边界）

- 用户指令「先按阶段提交，然后再同步真机」：**5 个阶段提交 C1–C5 + C6 统一真机同步（非提交）**；期间真机保持 T02 加固版 `918f3b19…2ee0` / unit `8c966a60…342` / tar `479323db…dd6a` 不中断，**未逐阶段部署**。
- 提交链：`898a066` C1（R4/R9a/R1 复查白名单/R2 allowlist/R3 精确前缀）→ `5811f6e` C2（R6 retry 执行/验证分离 + notify 确定性 delivery_id）→ `2390b48` C3（R5 运行锁 + 读侧严格复核）→ `fc9e16a` C4（R7 env 字符集/长度/优先级 + R9b popen→fork/execv）→ C5（本提交：打包链重 pin + 唯一一次 QEMU）。均为独立 commit，可按决策树 `git revert` 单阶段回退。
- **C6 尚未开始**：本阶段禁止连真机、禁止部署；`daemon-reload/restart`、unit 双进程动态实证、R1/R2/R3 行为复测、G5 全生命周期与自然语言 E2E、`aos-tools ledger-verify`、桌面 SIGUSR1 快照等真机回归清单留待 C6，基线数字必须现场读、不得硬编码。
- **R5 seal/完整性行拆出单独评审，未进本轮提交**（真机已有 9~11 个无 seal 存量 `.plan` 与 S1b 篡改用例会被 seal-mismatch 抢先拦下）。
- **四个 env 为 root 等价信任面**：`AOS_PLAN_CORE_SOCKET` / `AOS_PLAN_LEDGER=0` / `AOS_GOALD_BIN` / `AOS_RECIPE_BIN`（`aos-agent-runtime.service` 无 `User=`，能注 env 者已 root 等价）；C4 做「生效值统一字符集校验」而非 euid 门控。`AOS_PLAN_LEDGER=0` 清空 `g_core_socket` 为显式关账本哨兵，空串豁免校验，且优先级高于 `AOS_PLAN_CORE_SOCKET`。
- 未回改任何历史证据目录里的 sha（`qemu-g5-hardening/`、`real-machine-g5-hardening/` 等保持原样）。

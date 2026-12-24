# AOS 研发进度报告（交接专用）

> 权威状态截至 **2026-12-24** · 版本 `2.1.0`（tag `v2.1.0` → `c51c07d`）· 当前开发分支 `workbuddy/p8-strict-chain-bootstrap-da10b7a7`（HEAD 以 `git log -1 --format=%h` 为准，脱敏重写后哈希已刷新；凭据处置见 [`SECURITY-ROTATION.md`](SECURITY-ROTATION.md)）
> 面向**接手本项目的另一台机器上的 Agent**：只凭本报告 + 仓库即可无损接手，不必重读全部历史对话。
> 历史细节见 [`HANDOFF.md`](HANDOFF.md)、[`CHANGELOG.md`](CHANGELOG.md)、[`README.md`](README.md)。
> **终极目标与研发对齐锚见 [`docs/VISION.md`](docs/VISION.md)**（G1–G8、主体/器官判据、终局验收场景）——接手开发前先读它，再看本报告。

---

## 1. 拿到代码（第一要务，别停在 main）

```sh
git clone https://github.com/taobaoww2010-alt/aos.git
cd aos
git fetch origin
git checkout workbuddy/p8-strict-chain-bootstrap-da10b7a7
git pull origin workbuddy/p8-strict-chain-bootstrap-da10b7a7
git rev-parse --short HEAD   # 应显示本分支最新提交（如 1ac8e67），不是 04813c4
```

- **仓库地址**：`https://github.com/taobaoww2010-alt/aos.git`（公开，无需凭据）
- **当前开发分支**：`workbuddy/p8-strict-chain-bootstrap-da10b7a7`（含 2026-12-21 ~ 12-23 全部工作）
- **P8 长期集成分支**：`p8/strict-chain-bootstrap`（另一条线，停在 `3cd28e6`）
- **`main` 停在旧提交 `04813c4`，没有任何本轮工作**——在 main 上开发等于从旧地基重来。
- 工作区与 HEAD 真实状态以 `git status` / `git log -1` 为准；被 `.gitignore` 忽略的构建产物（内核 bundle、busybox、target 缓存、`reference/`）是资产，不要删。

---

## 2. 项目定位与铁律（违反会让结果作废）

**AOS = 从源码自建的操作系统，开机即 Agent。** 不是任何发行版的定制版。交付一台从 256B hex0 文本种子自举、自主完整编译发布、开机即 Agent 的机器。

| # | 铁律 |
|---|---|
| 1 | **完全开源可控 + 自主完整编译发布**是地基，最高优先级；不拼装任何现成预编译二进制。唯一有限例外：AX211 Wi-Fi 4 件闭源 microcode（用户 D4 明确授权，标注于 `AOS_D4_FIRMWARE_EXCEPTION.txt`）。 |
| 2 | **配方 ≠ 产物 ≠ 运行时**，本阶段目标升级为「配方 = 产物 = 运行时」；**CI 绿 ≠ 严格链绿 ≠ 真机绿**。`.github/workflows/agent-core-ci.yml` 只跑 host mock 门，strict 门必须在 Linux 构建机手工编译。 |
| 3 | **hash pin 必须来自官方一手**，不估算、不猜；缺精确来源就写「待获取」。 |
| 4 | **fail-closed**：预检不过就停，不用宿主件冒充严格链产物，不用 QEMU 结论或宿主后台进程替代真机严格链结论。 |
| 5 | **多终端是「同一主体，不同身体」**：核心用可移植 C；x86/ARM 跑 Linux 全量，ESP32 跑最小身体。 |
| 6 | **网络 > 文本界面 > 图形桌面**；GUI 不是验收前置。 |
| 7 | **LLM 只是逻辑单元**，不是 agent 本身；知识/状态/意志账本属于 OS 且跨模型持久。 |
| 8 | **用户已授权全速开发、无需逐项确认**；但**不要反复让用户重启机器**，尽量经真机 SSH 自主闭环。 |
| 9 | **遇到技术问题先上网查证**（官方一手资料 / WebSearch），不许先自己推理下判断。 |

**当前阶段主方向（用户已拍板）**：把真实推理后端**纳入严格链**（自编译、开机即用、零宿主 IP 依赖），消除「真机依赖宿主 `192.0.2.160:4096`」这条最大诚实边界。

---

## 3. 里程碑总览（诚实状态）

| 阶段 | 状态 | 一句话 |
|---|---|---|
| P1 信任根 / P2 glibc / P3 systemd / P5 地基归一 | ✅ 已完成 | 256B hex0 → gcc 15.2.0 静态自举（149 步 / 412 分钟）；glibc pass1/2；systemd 255 |
| P4 安装器 / P7 Agent 核心 | ✅ 代码/运行时已落地 | A/B 槽位状态机；agent 核心 + 知识直达 + Will 意志账本；P7 可移植收口 `P7_PORTABILITY_CLOSEOUT_OK` |
| P8 内核 BPF / QEMU 全链冷启 G4 | ✅ 构建机 + QEMU 已过 | 6.18.67 严格链内核；`FULLCHAIN_OK`（固件→内核→systemd→Agent）；BTF/CO-RE 与 systemd bpf-framework 按 A6 决策默认不做 |
| P8 S5c/S6、P6 Wi-Fi、D1/D3、A1–A7 | ✅ 构建机/QEMU 已过 | systemd-boot 重编、GPT 双 slot A/B + 真实损坏回落、OVMF 并入 sysroot3、Wi-Fi WPA2-PSK 关联、换 HTTP 后端身份不变等，证据见 `build/p8-formal/evidence/2026-12-20/` |
| **真机严格链完整落地**（2026-12-23） | ✅ 真机实证 | 产品级持久账本跨两次自主重启（`/var/lib/aos`，`LEDGER_VERIFY_PASS entries=2`）、TUI 输入链路真机端到端、开机自动联网 `NET_PROBE_OK`、清单 22/22、tar `3239510b…` QEMU 全链 RC=0 |
| **真实推理后端宿主侧接入**（2026-12-23） | ✅ 真机端到端全绿（**诚实边界：宿主侧**） | 宿主 ollama + Python 桥接，真机连续两次 `ACTION=verify`：`74+30`→`104`、`55+72`→`127`；协议一致性 17/17 PASS；证据 `2026-12-23/real-inference-integration/` |
| **推理后端纳入严格链 · 配方 + 本地离线准备**（2026-12-23） | ✅ 配方/质量门/协议 18/18 | PRD + 529 行架构 + T01–T05 分解；严格链单 C++ 二进制 `aos-strict-inference` 配方；本机 macOS native 诊断编译 + 质量门 + 协议 18/18 PASS；证据 `2026-12-23/strict-inference-local-prep/` |
| **推理后端纳入严格链 · 严格链 ELF + 注入本机化 + T04 QEMU 门禁 + T05 真机去宿主**（2026-12-23） | ✅ **T03/T04/T05 全通过**（真机 + QEMU 7.2 TCG AVX2） | 构建机 GCC 15.2.0 重编 ELF `996f8124…`（360M Q3_K_M 默认，NEEDED 仅 glibc）；rootfs 注入 + 双清单 + 模型单份落 `/aos/models`（tar `b92a4d9b…`）；真机 TUI 真实问答 `58+49 = 137`、`:model aos-strict/SmolLM2-360M-Instruct-Q3_K_M [ready]`、`--status` MODEL_SHA_OK/BINARY_SHA_OK/READY=1、verify 零宿主残留、rollback 回 `127.0.0.1:1`（mask 停用推理）再恢复；OSS 隧道协议契约 18/18 `BRIDGE_CONTRACT_OK`；**T04**：构建机自编 QEMU 7.2.0（`build-qemu72-tcg.sh`，`-cpu max` 提供 AVX2）冷启严格链 rootfs → 服务 active、仅 127.0.0.1:4096 LISTEN、`--status` 自校、`/config`+`/health` 模型身份、TUI banner/prompt、零宿主残留全过（`STRICT_INF_QEMU_RESULT: OK`）；；基准与资源（P2-02/P1-04）：真机 3 题单轮总时延 389–500ms（中位 432ms，远低于 ≤15s 目标），RSS≈487MiB、NRestarts=0，证据 `2026-12-23/strict-inference/{realmachine,contract,qemu,bench}/` |
| **主动主体闭环第一步 · aos-goald**（2026-12-23 晚） | ✅ 真机自动触发 + QEMU 门禁通过 | 严格链 C 工具 `aos-goald`（纯 libc，GCC 15.2.0，sha256 `1747c5dd…`）：长期目标 `rules.jsonl` + 7 传感器 + `for_s` 去抖/`cooldown_s` 冷却 + `log/notify/exec` + `events.jsonl`；真机无 LLM/无 TUI 自动触发并记账、六服务 active、双清单 28/28+5/5；QEMU 7.2 门禁 `STRICT_INF_QEMU_RESULT: OK`（tar `23bb28a6…`）；详见 §4.4 |
| **自然语言 → 长期目标**（2026-12-23 晚续） | ✅ 真机 TUI 实证 + QEMU 门禁通过 | `aos-agent-chat` 新增 `Route::Goal`（TUI 说「磁盘剩余少于 200MB 每小时通知我」→ 直达 `aos-goald add`，不调 LLM；支持单位换算/去抖/冷却/幂等更新/列表/取消）；static-pie 新版 sha256 `4c88f1ab…`；单测 51 passed；真机创建/更新/自动触发/查询/取消全通，清单 28/28+5/5；QEMU 门禁增 `QEMU_NL_GOAL_*` 断言 `STRICT_INF_QEMU_RESULT: OK`（tar `9ad6c317…`）；详见 §4.5 |
| **包 A · 账本审计 + TUI 通知 + 新传感器**（2026-12-23 晚续 2） | ✅ 真机实证 + QEMU 门禁通过 | `aos-core` 增 `goal.rule.*`/`goal.event.*` 审计白名单；`aos-goald` 直连 core socket 写账本（actor/reason 留痕）、增 `svc:<unit>`/`http:<port><path>` 传感器；`aos-tui` 读 `notify.jsonl` 游标展示 `[NOTIFY]` + `:notify`；真机 13 行账本 `LEDGER_VERIFY_PASS`、清单 28/28+5/5；QEMU 门禁增 8 项断言 `STRICT_INF_QEMU_RESULT: OK`（tar `c5be135b…` 87,142,400 B）；详见 §4.6 |
| **包 B · G4 经验沉淀 + 失效修正**（2026-12-23 晚续 3） | ✅ 真机实证 + QEMU 门禁通过 | 严格链 C 工具 `aos-distill`（纯 libc，GCC 15.2.0，sha256 `583c4dab…`）：`will.jsonl`+`events.jsonl` → `mind/experiences.jsonl`（`Verdict::Failed`）+ `skills-drafts/*/SKILL.md`（`parse_skill_md` 兼容）+ `APPROVED`/`INVALIDATED` + `distill.jsonl` 审计；exec 失败→修复技能草稿→修复验证 3 次成功 gate=hold:attribution→TUI `:mind`/`:approve`→Active→回归失败自动 `retired/too_many_failures`+经验降权；`aos-distill.timer` 15s 周期自动归纳；单测 `aos-ipc` 57 / `agent-chat` 52 passed、`test-aos-distill.sh` 7 组 PASS；真机 `LEDGER_VERIFY_PASS entries=24`、3 条真实目标保留、`state.toml` 不动；QEMU 门禁增 12 项断言 `STRICT_INF_QEMU_RESULT: OK`（tar `662e27bd…` 87,377,920 B）；详见 §4.7 |
| **包 C · ESP32 最小身体**（2026-12-23 晚续 4） | ✅ 真机实证 + RV32/x86 QEMU 双门禁通过 | 自建 `riscv32-unknown-elf` 工具链（binutils 2.44 + GCC 15.2.0 + picolibc 1.8.6，从源码）；同一 `aos_core.c` ABI 1 换身体：`esp32_body.c`+`port_bare.c`+`board_qemu_virt/host.c` → `esp32-body-rv32.elf`（RV32IMC，sha256 `96c7e108…`）/`aos-body-sim`（`bba83b83…`）+ `aos-body-bridge`（`1450c663…`）；`aos-goald` 增 `body_temp_c`/`body_hum_pct`（过期 120s 门卫）；NL 增「阳台/环境温度」→`body_temp_c`（`agent-chat` 53 passed，sha256 `ce86ebc9…`）；真机：TUI 建 `goal-body-temp-gt-35` → 31℃ 不触发 → 36℃ 触发 `[NOTIFY]` + will 账本 `entries=26`，mask LLM+UI+重启 goadd 后短冷却规则仍触发（终态 `entries=31`、4 条目标保留）；RV32 QEMU `BODY_RV32_RESULT: OK`；x86 QEMU 增 12 项断言 `STRICT_INF_QEMU_RESULT: OK`；详见 §4.8 |
| **包 D · 地基收尾：规则权限模型 + `WillRollback` + `aos-recipe` 事务回滚**（2026-12-23 晚续 6） | ✅ 真机增量实证 + QEMU/RV32 双门禁通过 | `aos-goald` 增 `policy.conf`（exec actor/前缀白名单、配额 64/per-actor/exec 总数、`max_exec_per_min` 频率闸、`exec_retries` 重试→`dead.jsonl` 死信、`dead`/`policy` 子命令、`--priority`、日志轮转、rlimit+进程组超时）；严格链 C `aos-core` 增 `WillRollback`（真恢复 `state.toml` + rollback 账本行 + 修复 load bug，`d386b35d…`）；`aos-tools` 增 `willrollback`（`9834b3df…`）；新严格链 C 工具 `aos-recipe`（`9022cd8c…`：#11 改配方→生效→验证→失败自动回滚→history）+ `aos-body.service` 读 `body.env`；QEMU 门禁增 `QEMU_D_*`/`QEMU_RB_*`/`QEMU_RECIPE_*` `STRICT_INF_QEMU_RESULT: OK`；RV32 `BODY_RV32_RESULT: OK`；真机增量部署 7 服务 active、`LEDGER_VERIFY_PASS entries=35`、recipe history=4；slim tar 重打 35 项清单 `606c0cf2…`（87,470,080 B），**真机重刷未做**；详见 §4.9 |
| **包 F · 能力/授权 TUI 与自然语言入口**（2026-12-24） | ✅ 单测 + QEMU 门禁通过（真机 BLOCKED） | `aos-agent-chat` 增 `Route::Capability`（`extract_cap` 置于 Rollback 之前：查看/授权/释放三种语序、不劫持目标话术）+ `aos-tui` `:caps`/`:grant`/`:release`；单测 agent-chat 59 / aos-ipc 60 passed；静态件 `aos-agent-chat` `3e7985b5…`（5,015,976 B）、`aos-tui` `df2dfb72…`（2,521,608 B）；QEMU 增 10 项 `QEMU_F_*`（`:caps`/NL 查看/授权/释放、`leases` 1→0、`LEDGER_VERIFY_PASS entries=40`）；tar `290658b0…`（87,572,480 B，38 项清单）；详见 §4.11 |
| **包 G · 严格链图形桌面 `aos-desktop`**（2026-12-24） | ✅ 单测 52 + QEMU 截图/发键门禁通过（真机 BLOCKED） | 新静态 crate `compositor/crates/aos-desktop`（fbdev 直写 + evdev 键盘 + 内嵌 4 档字形图集 + DECK 视觉；`aos-desktop` `6c71936f…` 2,931,728 B）；`aos-desktop@tty1.service` 取代 `aos-tui@tty1`（TUI 保留回退）；清单 38→**40 项**；QEMU 增 `QEMU_G_*`（服务 active、状态文件、`SIGUSR1` 快照、HMP `sendkey :caps` 切视图、`hello` 回执 `msgs=5`、PPM 非黑 100%/amber 2370 与 3428/两图差异 194,289）；tar `f887f7fd…`（90,511,360 B）；详见 §4.12 |
| **包 G2 / G2b · 桌面 v2「MÖBIUS」粒子莫比斯环**（2026-12-24） | ✅ 单测 64 + QEMU 门禁 `STRICT_INF_QEMU_RESULT: OK`（真机 BLOCKED） | 结果为先：视图收敛为 `Result`（默认）/`Knowledge`（F1/F2）；居中结果面板 + 背景 4,920 粒（`N_U=288×N_V=15` + `N_EDGE=600`）立体莫比斯环，**无任何线段**（G2b 粒子重写）；`Knowledge` 显示 `KNOWLEDGE`=经验+技能、`CAPABILITY`=可用/总数及 EXPERIENCES/SKILLS/CAPABILITIES/LEASES/GOALS/MEMORY 明细；`aos-desktop` 2,732,376 B `3efb249d…`；状态行 `/run/aos/desktop-status.txt` 增 `know_*/caps_*/goals/ledger/rot_deg`；`aos-desktop` 单测 64 passed/1 ignored；QEMU 门禁 `QEMU_G_*` 新字段 + `QEMU_G_PPM0_AMBER=3285`/`PPM1_AMBER=4886`/`DIFF=188912`；tar `1f4b4c42…`（90,306,560 B，清单 40+4 项）；详见 §4.13 |

---

## 4. 当前状态详解（2026-12-23 三项重大进展）

### 4.1 真机严格链完整落地
- 真机严格链 root SSH 可达（`root@192.0.2.102`，密码（见安全交接渠道）；Wi-Fi SSID `803`；DNS/网关 `192.0.2.1`）。
- 扩展版 `aos-tools`（`5ec3a916…`，含 `willget`/`willpatch`）进真机；产品级持久账本在 `/var/lib/aos` 跨两次自主重启实证（gen1/Tokyo Night → gen2/Nord，`LEDGER_VERIFY_PASS entries=2`，`will.jsonl` 哈希不变）。
- TUI 输入链路真机端到端：`aos-tui` 管道模式 `报个到` → IPC AgentPrompt → AgentReply → ascii_reply。
- 开机自动联网：修 `ping -4` 假阴性（IPv6 RA 默认路由 `expires 0sec` 不稳 + AAAA 双栈 ping unreachable）后稳定 `NET_PROBE_OK`，六核心 service active。
- 证据：`build/real-machine/evidence/2026-12-23/strict-full-landing/`（SHA 自校）。

### 4.2 真实推理后端宿主侧接入（可回退）
- 三模块：`aos-opencode-bridge.py`（Python 3 stdlib，OpenAI 兼容后端 → OpenCode HTTP/SSE 协议）+ `start-aos-inference-backend.sh`（启停/自检）+ `wire-real-inference.sh`（`apply`/`verify`/`rollback`）+ `test-opencode-bridge.py`（协议一致性测试）。
- 后端：宿主 `ollama serve` `127.0.0.1:11434` + `deepseek-coder:6.7b`；桥接 `0.0.0.0:4096`；真机 systemd drop-in `AOS_OPENCODE_URL=http://192.0.2.160:4096`，`/etc/aos/opencode-engine.json` 对齐 `:model`。
- 修复四个真实缺陷：① `threading.Event` 混入 `SESSIONS` 致 `GET /session` 500（`ABORT_EVENTS` 独立字典 + `_json(default=str)`）；② 桥接重启丢会话致真机恢复 404（`SESSION_FILE` 原子持久化 + 未知 id 按需补建）；③ AOS 知识库相似度命中历史自测沉淀回放绕过 LLM（verify 临时隔离知识库、退出恢复、随机化操作数 + 唯一 nonce）；④ verify 假阳性（`[BUSY] .` 当正文、`MIN_ANSWER=24` 短答不沉淀、全角括号紧跟 `$nonce` 变量展开 bug）。
- **诚实边界**：桥接与 ollama 运行在宿主侧后台进程，真机经 drop-in 指向宿主 IP；未纳入严格链自编译/发布形态，未配宿主开机自启；`ACTION=rollback` 可一键回离线 mock。
- 证据：`build/real-machine/evidence/2026-12-23/real-inference-integration/`（SHA 自校）。

### 4.3 推理后端纳入严格链（当前主线，配方 + 本地实证已完成）
- **产品/架构**：`deliverables/software-company/aos-strict-inference-{prd,architecture}-2026-12-23.md` + `docs/{class,sequence}-diagram.mermaid`，T01–T05 任务分解。
- **唯一版本锚**：`build/real-machine/strict-inference/pins.env` —— llama.cpp `b580dc116e822c85138c7dfcfc396ec60645cb23`（MIT）；默认模型 `SmolLM2-360M-Instruct-Q3_K_M.gguf`（234,686,880 B，SHA `39683fe5…`，Apache-2.0，质量门三轮 PASS）；降级备选 `SmolLM2-135M-Instruct-Q8_0.gguf`（144,811,360 B，SHA `5a139571…`，质量门 FAIL）；工具链 GCC 15.2.0 + sysroot-p6；仅监听 `127.0.0.1:4096`；模型落 p7 `/aos/models/`（不进 rootfs tar）。
- **严格链配方**：`aos-strict-inference.cpp`（单 C++ 二进制，11 端点 + SSE + manifest 自校 + 质量门）、`aos_strict_protocol.hpp`、`CMakeLists.txt`、`llama-aos.patch`、`aos-inference.service`、`model-manifest.schema.json`、`model-registry.json`；构建/下载脚本 `build-strict-inference.sh`、`fetch-strict-model.sh`。
- **本地出差离线环境**（`/path/to/aos-local-build/`，不进仓库）：pinned llama.cpp 源码 + 两份 pinned GGUF + `build-local.sh` + `test-local-protocol.sh` + `LOCAL-OFFLINE-GUIDE.md`。本机 clang++ 编译出 macOS native 诊断二进制，**不是严格链 ELF**。
- **关键实测结论**：
  - 修复 `llama-aos.patch` 新建文件 hunk 声明 `+1,56` 实际 55 行致 `patch: malformed patch`（构建机同样会失败）→ 改 `+1,55` 后一次性完整应用。
  - 模型质量门（8 道随机算术 ≥6 + 2 文本）：**135M `arith=5/8` `QUALITY_GATE_FAIL`；360M 三轮 `6/8`、`7/8`、`6/8` 全 `QUALITY_GATE_PASS`** → **严格链默认模型应从 135M 切到 360M**（查证 HF 官方 360M-Instruct GSM8K 5-shot 7.43、Apache-2.0；p7 可用 295.4M，需先清旧备份）。
  - 本地 native 二进制 HTTP/SSE 协议一致性 **18/18 PASS**，`BRIDGE_CONTRACT_OK`，真实推理 `37 + 48 = 85`。
- 证据：`build/real-machine/evidence/2026-12-23/strict-inference-local-prep/`（SHA 自校）。

### 4.4 主动主体闭环第一步：aos-goald（长期目标 + 持续感知 + 触发执行 + 跨重启）

对应 `docs/VISION.md` G2/G3/G5 核心缺口（AOS 此前只在用户输入时被动响应）。设计说明见 `deliverables/software-company/aos-proactive-goal-2026-12-23.md`。

- **实现**：`build/agent-core/aos-goald.c`（单文件纯 libc，严格链 GCC 15.2.0 + sysroot-p6 编译，35,424 B，sha256 `1747c5dd…`，`NEEDED=libc.so.6`）。状态目录默认 `/var/lib/aos/goal`（p7 持久）：`rules.jsonl`（root 写入的长期目标）、`events.jsonl`（每次触发审计）、`notify.jsonl`（通知输出）、`state/<id>.state`（`last_fired/fired` 跨重启冷却）。
- **能力**：传感器 `disk_free_mb/disk_used_pct/mem_avail_mb/load1_c/temp_c/procs/uptime_s`；比较符 `< <= > >= == !=`；`for_s` 连续成立去抖；`cooldown_s` 冷却（跨重启）；动作 `log`/`notify`/`exec`（`/bin/sh -c` 10s 超时，退出码入账）；CLI `add/list/remove/status/run-once/daemon`；daemon 每 tick 重读规则（改规则免重启）。
- **测试**：`build/agent-core/test-aos-goald.sh` 9 项全过 `GOALD_TEST_RESULT: PASS`（sysroot 加载器直跑严格链 ELF；覆盖触发/冷却/去抖/重启不重发/exec 一次/非法规则拒绝/JSON 转义）。证据 `evidence/2026-12-23/proactive-goal/goald-test.txt`。
- **QEMU 门禁**：`inject-tui-network.sh` 注入 `aos-goald` + `aos-goald.service`（enable，`--state-dir /var/lib/aos/goal`），网络清单 26→28 项；新 tar `23bb28a6…`（87,080,960 B）；`verify-strict-inference-qemu.sh` 增 goadd 断言，slim+goadd rootfs 重跑 `STRICT_INF_QEMU_RESULT: OK`（`QEMU_GOALD_STATE=active`、`qemu-demo` 触发、`events=1`）。
- **真机实证**（无 LLM、无 TUI 交互）：部署后服务 active/NRestarts=0，双清单 28/28 与 5/5 OK；守护进程自动触发 `smoke-uptime` 规则并写 `events.jsonl`/`notify.jsonl`；随后移除自检规则、保留真实目标 `disk-low`（`disk_free_mb < 200`，当前 334MB，`fired=0` 待触发）；六服务 active。证据 `evidence/2026-12-23/proactive-goal/realmachine.txt`。
- **诚实边界**：规则目前由 CLI/root 写入，尚未由自然语言（TUI/LLM）解析；`notify.jsonl` 尚未在 UI 展示、未并入 `aos-core` will 账本；传感器仅本地 7 项；无 ESP32/手机通知通道；未做长稳与失败重试。下一步见 §7 第 0 项。

### 4.5 自然语言 → 长期目标（TUI 一句话设规则，不经过 LLM）

- **路由**：`compositor/crates/aos-agent-chat/src/controller.rs` 新增 `Route::Goal { command: GoalCommand }` 与 `extract_goal()`（意图词 + 7 类传感器短语 + 比较词 + 阈值单位换算 GB→MiB / 负载×100 / 分钟→秒 + `持续 N 秒` 去抖 + `每 N 分钟` 冷却 + ASCII id 提取）；`main.rs` 的 `handle_direct`/`offline_reply` 调 `execute_goal()` → `aos-goald --state-dir /var/lib/aos/goal add|list|remove`；重复 id 自动先 remove 再 add（幂等更新）；offline/引擎不可用也能执行。id 形如 `goal-disk-free-lt-200`。
- **测试**：`cargo test -p aos-agent-chat` **51 passed**（新增 6 项：单位换算、去抖/冷却、列表/取消意图、直达不依赖引擎、非目标话术不误触）。
- **构建**：必须用构建机 `/home/ubuntu/aos-l3-probe/shim/rustc`（crt-static）编译，否则产出动态链接版无法在真机 rootfs 运行（真机无动态 glibc）；新版 `aos-agent-chat` static-pie 5,001,184 B、sha256 `4c88f1ab8514f4b7f9579438f136f3bda2b2330fa65ac7991857b82b3bb608cb`。
- **真机实证**（192.0.2.102，TUI 管道输入；旧二进制备份 `/usr/bin/aos-agent-chat.bak-t03`）：① 「提醒我：磁盘剩余少于 200MB 每小时通知我」→ `goal-disk-free-lt-200`（disk_free_mb < 200 / for 0 / cooldown 3600 / notify）；② 再说「磁盘剩余少于 200MB 每 10 分钟提醒我」→ 同 id 更新为 cooldown 600，不产生重复规则；③ 「运行时间超过 0 秒时通知我」→ 守护 5s tick 内自动触发，`events.jsonl`/`notify.jsonl` 各 +1、`fired=1`；④ 「查看提醒列表」→ 回显规则与实时传感器值；⑤ 「取消提醒 <id>」→ 规则与状态一并移除；最终仅保留既有 `disk-low`。清单 28/28 + 5/5 OK，六服务 active。证据 `evidence/2026-12-23/proactive-goal/natural-language-goal.txt`。
- **QEMU 门禁**：`verify-strict-inference-qemu.sh` 在 QEMU 内用 `aos-tui` 管道发「提醒我：内存低于 100MB 每 30 分钟通知我」，断言 `QEMU_NL_GOAL_REPLY=goal-mem-avail-lt-100`、`QEMU_NL_GOAL_LIST=1`；含新版 agent-chat 的 rootfs（tar `9ad6c317…`，87,121,920 B）冷启 `STRICT_INF_QEMU_RESULT: OK`（`evidence/2026-12-23/proactive-goal/qemu-nl-RESULTS.txt` / `qemu-nl-serial-excerpt.txt`）；`flash-tui-rootfs-to-realmachine.sh` `TAR_SHA` 已同步。
- **诚实边界**：解析是确定性关键词+数字+单位规则（不是 LLM function-call），复杂/歧义表达会回退；目标增删改尚未写入 `aos-core` will 账本；通知仍未在 TUI/桌面展示。

### 4.6 包 A：目标/触发入 will 账本 + TUI 通知展示 + 服务健康/HTTP 探针

- **will 账本审计（G3）**：`aos-core`（严格链 C，sha256 `ced92de9…`）`WillPatch` 白名单在 `theme.package` 之外新增审计命名空间 `goal.rule.<id>` / `goal.event.<id>`（id 仅 ASCII `[A-Za-z0-9._-]{1,48}`；只追加账本行并走同一 FNV-1a 哈希链，不写 `state.toml`）；`aos-goald`（`f87f5275…`）新增 `will_note()` 直连 `/run/aos/aos-core.sock`（`--core-socket` / `AOS_GOALD_CORE_SOCKET` / `AOS_GOALD_LEDGER=0`，失败不阻塞规则执行）：`add/remove` 记 `goal.rule.<id>`（new=规则摘要或 `removed`，`--actor/--reason` 可审计），触发记 `goal.event.<id>`（`fired sensor=… value=… op=… threshold=… action=… exit=… ok=… fired=…`，actor=system）；agent-chat 自然语言路径固定带 `actor=agent reason=nl-goal`。
- **TUI 通知展示（G2）**：`aos-tui`（static-pie，sha256 `4d0bd470…`；构建机 shim 增 `aos-tui/src/main.rs` 分支）读取 `/var/lib/aos/goal/notify.jsonl` 未读游标 `.tui-notify-seen`（字节偏移、只消费完整行），启动时与每轮提示符前自动打印 `[NOTIFY] id=… sensor=…=value op threshold … action=… t=… msg=…`（fbcon 无 CJK，消息按 `ascii_reply` 转写），并新增 `:notify` 命令；`notify.jsonl` 增 `op/threshold/action` 字段。
- **新传感器（G5）**：`svc:<unit>`（读 cgroup v2 `/sys/fs/cgroup/system.slice/<unit>/cgroup.procs` 判 active，1/0，不 fork systemctl）；`http:<port><path>`（仅 127.0.0.1 回环 HTTP/1.0 GET，返回状态码，连接失败/超时=0）；自然语言新增「推理服务状态」→ `svc:aos-inference`、「推理健康/健康检查」→ `http:4096/global/health`、比较词「不等于/不是/不为」→ `!=`。
- **测试**：`test-aos-goald.sh` 11 项 PASS（新增 svc active=1 / 不存在=0 / http 200 / 不可达=0 / 非法规格拒绝）；`cargo test -p aos-agent-chat` **52 passed**；构建机 `build.sh strict` `STRICT_TARGET_PASS`（conformance 12 向量 + ledger-verify）且严格链 `aos-core` 实测接收 goadd 11 行账本 `LEDGER_VERIFY_PASS entries=11`。
- **真机实证**（192.0.2.102，`aos-core ced92de9…`、`aos-goald f87f5275…`、`aos-tui 4d0bd470…`、`aos-agent-chat 45420dbd…`；清单 28/28+5/5，7 服务 active）：TUI 说「推理健康不等于 200 时提醒我」→ `goal-infer-health-ne-200`（http 探针 value=200）、「推理服务状态低于 1 时提醒我」→ `goal-svc-infer-lt-1`（svc 探针 value=1），均保留为真实长期目标；「运行时间超过 0 秒时通知我」→ 5s 内触发，账本依次出现 `goal.rule.goal-uptime-gt-0`（actor=agent, reason=nl-goal）与 `goal.event.goal-uptime-gt-0`（actor=system），TUI 输出 `[NOTIFY] id=goal-uptime-gt-0 uptime_s=… action=notify`；取消后账本记 `removed`；`http:1/ == 0` 规则触发证明不可达探针=0；终态 `LEDGER_VERIFY_PASS entries=13`、`state.toml` 仍只有 `theme.package = "Nord"`。证据 `evidence/2026-12-23/proactive-goal/packageA-will-ledger-tui-notify.txt`。
- **QEMU 7.2 门禁**：`verify-strict-inference-qemu.sh` 新增 `QEMU_SVC_HTTP`（svc=1 / http=200 触发）、`QEMU_TRIG_RULE`、`QEMU_NOTIFY_LINE=[NOTIFY] id=goal-uptime-gt-0 …`、`QEMU_WILL_VERIFY=LEDGER_VERIFY_PASS entries=9`、`QEMU_WILL_RULE_ROWS=2`、`QEMU_WILL_EVENT_ROWS=1`、`QEMU_WILL_ACTOR="actor":"agent"` 共 8 项断言；新 rootfs tar `c5be135b…`（87,142,400 B，`inject-tui-network.sh` 增可选 `CORE_BIN` 注入严格链 `aos-core`）冷启 `STRICT_INF_QEMU_RESULT: OK`（`qemu-pkgA-RESULTS.txt` / `qemu-pkgA-serial-excerpt.txt`）；`flash` `TAR_SHA` 同步。
- **诚实边界**：`goal.*` 账本是追加型审计（不回滚 `rules.jsonl` / 不删除历史行）；`notify.jsonl` 只有 TUI 文本展示（无桌面弹窗/声音/手机推送）；`svc:` 以 cgroup 进程存在为判据（不等价于 systemd 完整状态机，如 activating/deactivating 区分）；`http:` 仅回环地址与单次 200 字节状态行读取。

### 4.7 包 B：G4 经验沉淀 / 知识失效修正（aos-distill + :mind/:approve + 自动 timer）

- **归纳器（严格链 C）**：新增 `build/agent-core/aos-distill.c`（`build-distill.sh`，GCC 15.2.0 + sysroot-p6，纯 libc，43,200 B，sha256 `583c4dab0648e088…`）。输入 `will.jsonl`（schema v2）与 `goal/events.jsonl`；判定全部来自账本：`goal.event.<id>` 且 `action=exec` → `ok=1` 成功 / `ok=0` 失败（`verdict:"failed"`），普通点分路径 `reason` 以 `rollback to generation` 开头 → Pitfall（`verdict:"rollback"`），其余带 path → 成功；`goal.rule.<id>` 记录最近规则摘要与 `removed`（规则删除 → 派生技能失效）。
- **产物契约（与 `aos-ipc::mind` 对齐）**：`<state>/mind/experiences.jsonl`（`Experience` serde 字段；`aos-ipc` 增 `Verdict::Failed` 并新增契约测试 `parses_aos_distill_outputs`，`cargo test -p aos-ipc` **57 passed**）；`<state>/skills-drafts/<name>/SKILL.md`（frontmatter 可被 `parse_skill_md` 读回；`status: retired` 映射 Draft → 不可执行）；`APPROVED`（人工确认，`approved_at/approved_by`）与 `INVALIDATED`（`invalidated_at/reason/detail`）；`mind/distill.jsonl`（approve / invalidate / auto_invalidate 审计）。
- **技能生成**：exec 失败 ≥1 → 修复技能草稿 `aos-fix-goal-exec-<id>`（触发词仅 `<id>` / `修复目标 <id>`，steps 含核对 arg/权限/依赖→重新触发→确认 exit=0→人工确认；风险 low、origin distilled、status draft）；通用路径成功 ≥3 且失败 ≤1 → `aos-<subject>`（与 Rust `distill` 口径一致）；exec 失败 1 次以上/规则删除/已批准回归 → 失效。
- **四道门**：与 Rust `gate()` 同序；修复类技能门① 要求最新证据为成功（修复后验收通过）、门③ 样例数取「最近一次失败后的连续成功数」`streak ≥ 3`；门② 仅人工 `APPROVED` 可开（`aos-distill` 永不自我批准；`--approve` 与 Rust `promote` 同口径校验 `APPROVED` + `risk=low`，高风险拒绝）。修复验证 3 次成功后 `gate=hold:attribution` → 人工确认后 `gate=pass`。
- **失效修正（B2）**：`rule_removed`（规则 `removed`）/ `too_many_failures`（失败 > 1）/ `regression`（已批准技能最新证据失败）→ `--apply` 自动写 `INVALIDATED` + `SKILL.md status: retired` + 成功经验 `lifecycle: downweighted`（规则删除时 `retired`）+ 审计行；幂等（再次 apply `invalidated_now=0`）。人工 `--approve` 显式重开（清 `INVALIDATED`、`reopened=1`）；`--invalidate NAME --why` 支持人工失效。
- **TUI / 周期任务**：`aos-tui` 新增 `:mind`（直接转调 `aos-distill --state-dir /var/lib/aos`，输出全 ASCII 键值行，适配 fbcon 无 CJK）与 `:approve <name>`（转调 `--approve`）；`aos-distill.service`（oneshot）+ `aos-distill.timer`（`OnBootSec=25s`/`OnUnitActiveSec=15s`）自动周期归纳；`inject-tui-network.sh` 注入 ELF+unit+timer 并 enable，网络清单 28→31。新版 `aos-tui` static-pie 2,517,024 B sha256 `92a46844…`。
- **测试**：`test-aos-distill.sh` 7 组 PASS（空账本 / exec 失败→Pitfall+草稿 / 修复验证→approve→回归自动失效+人工重开+幂等 / 规则删除→`rule_removed`+经验 retired / 通用路径 3 成功+回滚→门① / 干净路径→门②→确认 gate=pass / 高风险拒绝+人工 `--invalidate`）；`cargo test -p aos-agent-chat` 52 passed；`cargo check -p aos-agentd` OK。
- **真机实证**（192.0.2.102，增量部署；`aos-distill 583c4dab…`、`aos-tui 92a46844…` 备份 `aos-tui.bak-pkgB`，`aos-distill.timer=active` 且 25s 后自动首跑 `DISTILL_APPLY experiences=1 skills=0`）：① 规则 `fixme-real` exec `exit 3` 触发 → `pitfall` 经验（id `98cd0a8b93c14385`）+ 草稿 `aos-fix-goal-exec-fixme-real`（`status=draft success=0 failure=1 streak=0 gate=hold:feedback`），TUI `:mind` 可见；② 改 `exit 0` 连续 3 次成功 → `success=3 failure=1 streak=3 gate=hold:attribution`；TUI `:approve aos-fix-goal-exec-fixme-real` → `DISTILL_APPROVE … status=active approved=1 reopened=0`、`SKILL.md status: active`、`APPROVED` 写入、`distill.jsonl` 记 approve；③ 改 `exit 9` 触发 → `success=3 failure=2 streak=0 gate=hold:feedback invalidated=1 will_invalidate=too_many_failures`、`status=retired`、`INVALIDATED(reason: too_many_failures)`、成功经验 `lifecycle=downweighted confidence=0.6000`、`distill.jsonl` 记 auto_invalidate；④ 清理测试规则后终态：`LEDGER_VERIFY_PASS entries=24`、3 条真实长期目标保留、`state.toml` 仍仅 `theme.package = "Nord"`、5 服务/timer active。证据 `evidence/2026-12-23/proactive-goal/packageB-knowledge-lifecycle.txt`。
- **QEMU 7.2 门禁**：`verify-strict-inference-qemu.sh` 增 12 项断言（`QEMU_DISTILL_DRAFT`、`QEMU_DISTILL_EXP=1`、`QEMU_DISTILL_SKILL_STATUS=draft`、`QEMU_DISTILL_VERIFIED`(gate=hold:attribution)、`QEMU_MIND_SKILL`、`QEMU_APPROVE`、`QEMU_SKILL_APPROVED=1`、`QEMU_DISTILL_REGRESS`(retired/too_many_failures)、`QEMU_DISTILL_INVALIDATED`、`QEMU_DISTILL_RETIRED_STATUS`、`QEMU_DISTILL_AUDIT`、`QEMU_WILL_VERIFY2 entries=19`）；新 rootfs tar `662e27bd…`（87,377,920 B）冷启 `STRICT_INF_QEMU_RESULT: OK`（`qemu-pkgB-RESULTS.txt` / `qemu-pkgB-serial-excerpt.txt`）。
- **诚实边界**：`aos-distill` 是确定性账本归纳（不调用 LLM）；阈值固定（修复技能失败≥1、成功≥3 且失败≤1）；人工 `--approve` 与 Rust `promote` 同口径只校验 `APPROVED`+`risk=low`，未过门①的草稿也可被人工放行（门状态仅展示不阻断）；`aos-agentd` 的 Rust distill 未替换、未部署到真机（两套同一契约，真机只跑 C 路径）；`KnowledgeStore::match_skill` 侧尚无调用方（Agent 回复未消费 Active 技能，仅经 `:mind` 可读）。

### 4.8 包 C：ESP32 最小身体（VISION §9 终局场景「阳台温度 > 35℃ 提醒」）

- **从源码自建 RV32IMC 严格链工具链**：`build/agent-core/build-riscv32-toolchain.sh` 在构建机产出 `/tmp/aos-riscv32-toolchain`（约 1.6 GiB，不提交）：binutils 2.44（TUNA 源码包 sha256 `ce2017e0…`；先试 2.41 因不识 GCC 15 生成的 `zca` 前缀 ISA 属性失败）+ GCC 15.2.0（`/glibc-lab/src/gcc-15.2.0` 内嵌 gmp/mpfr/mpc/zlib，C only + libgcc，`--with-arch=rv32imc --with-abi=ilp32`）+ picolibc 1.8.6（codeload 源码包 sha256 `42696b35…`，meson/ninja，`c_args=['-march=rv32imc_zicsr','-mabi=ilp32']`）。关键产物 sha256：`riscv32-unknown-elf-gcc cc4c1644…`、`as 4a28fa5e…`、`ld 8b51a715…`、`libc.a 8f19a2bd…`。
- **同一主体，不同身体**：`build/agent-core/esp32_body.c` + `port_bare.c`（ABI 1 裸机端口：RAM `state.toml`/`will.jsonl`、单客户端内存回环注入一条 `WillPatch`、xorshift 随机数、`wall_utc=NULL` 走 rel 时钟）+ 板级 HAL（`board_qemu_virt.c`：UART 0x10000000/CLINT mtime/虚拟温度 30,33→36℃；`board_host.c`：stdout/CLOCK_MONOTONIC/读 `AOS_BODY_SENSOR_DIR/{temp_c,hum_pct}`）。核心 `aos_core.c` 不改一行；启动横幅 `board/isa/abi` → `aos_core_init` → 核心接受 `goal.rule.body-report` 的 WillPatch（`AOS_BODY will Event|WillApplied|boot-1|1|1|`）→ 循环打印 `AOS_BODY telemetry temp_c=.. hum_pct=.. sample=.. body=esp32c3-01 core=abi1`。
- **遥测桥与传感器**：`aos-body-bridge.c` 校验遥测帧（范围/字段/身体 id 字符集）后原子写 `/run/aos/body/{temp_c,hum_pct,sample,body,last_report}`；`aos-body.service`（`aos-body-sim --period-ms 1000 | aos-body-bridge --out /run/aos/body`）注入+enable；`aos-goald` 新增 `body_temp_c`/`body_hum_pct`（文件缺失/非整数/mtime 超过 120s → `skipped_sensor`，不触发）；`aos-agent-chat` 自然语言短语在通用「温度」之前新增阳台/环境/室外/外部/空气/机身/传感器温度 → `body_temp_c`、`*湿度` → `body_hum_pct`，id 缩写 `body-temp`/`body-hum`（新增单测 `goal_balcony_body_temp_and_humidity_parse`，`cargo test -p aos-agent-chat` **53 passed**；不误劫持「温度」→`temp_c`）。
- **产物**：`aos-body-sim` 30,960 B sha256 `bba83b83…`、`aos-body-bridge` 16,848 B `1450c663…`（均严格链 GCC 15.2.0 纯 libc）；`esp32-body-rv32.elf` 142,836 B sha256 `96c7e108…`（`Tag_RISCV_arch: rv32i2p1_m2p0_c2p0_zicsr2p0_zmmul1p0_zca1p0`，`-march=rv32imc_zicsr`）；`aos-goald` 40,776 B `4741778f…`；`aos-agent-chat` 5,004,288 B `ce86ebc9…`；注入清单 31→34 项。
- **RV32 QEMU 门禁**：`verify-body-rv32-qemu.sh`（qemu-system-riscv32 6.2 `-machine virt -cpu rv32 -m 128M -bios none -kernel esp32-body-rv32.elf`）8s 窗口 40 帧遥测其中 38 帧 36℃；断言横幅/核心就绪/WillPatch 接受/sample=1(30℃)/sample=2(33℃)/sample=3(36℃) `BODY_RV32_RESULT: OK`（证据 `packageC-rv32-qemu-RESULTS.txt`、`packageC-rv32-serial-excerpt.txt`、`packageC-toolchain-rv32.txt`）。
- **真机实证**（192.0.2.102，增量部署；`aos-goald 4741778f…`、`aos-agent-chat ce86ebc9…`，旧版备份 `.bak-pkgC`；`aos-body.service active`，`/run/aos/body` = 31/58/esp32c3-01）：① TUI「以后阳台温度超过 35℃，就通过手机提醒我」→ `goal-body-temp-gt-35`（`body_temp_c > 35` cooldown 600 notify），31℃ 时 `events` 无记录；② 写 36℃/62% → 遥测桥更新（sample=37），8s 内事件与通知落盘、TUI `[NOTIFY] id=goal-body-temp-gt-35 body_temp_c=36>35 action=notify`、will 账本 gen25 `goal.rule`（actor=agent）/gen26 `goal.event`（actor=system）、`LEDGER_VERIFY_PASS entries=26`；③ 关键实验：`systemctl mask --now aos-inference.service aos-tui@tty1.service`（LLM/UI 均 inactive）+ `systemctl restart aos-goald` 后新增短冷却规则 `body-rise`（cooldown 5）：30℃ 不触发、37℃ 触发并写 events/notify（旁证：停 LLM 使既有 svc/http 目标在 gen27/28 记录触发）；④ 清理 `body-rise`、输入回 31℃/58%、unmask/start 恢复 → 7 服务 active、`LEDGER_VERIFY_PASS entries=31`、4 条长期目标保留（含 `goal-body-temp-gt-35`，fired=1，当前值 31）、`state.toml` 仍仅 `theme.package = "Nord"`。证据 `evidence/2026-12-23/proactive-goal/packageC-esp32-body-realmachine.txt`。
- **x86 QEMU 7.2 门禁**：`verify-strict-inference-qemu.sh` 增 12 项包 C 断言（`QEMU_BODY_STATE=active`、`QEMU_BODY_ID=esp32c3-01`、`QEMU_BODY_TEMP_PRE=31`、`QEMU_BODY_HUM_PRE=58`、`QEMU_BODY_RULE=goal-body-temp-gt-35`、`QEMU_BODY_LIST=1`、`QEMU_BODY_PRE_FIRED=0`、`QEMU_BODY_TEMP_POST=36`、`QEMU_BODY_FIRED=1`、`QEMU_BODY_NOTIFY=[NOTIFY] id=goal-body-temp-gt-35 …`、`QEMU_BODY_WILL≥1`）`STRICT_INF_QEMU_RESULT: OK`（`qemu-pkgC-RESULTS.txt` / `qemu-pkgC-serial-excerpt.txt`）。rootfs 已含包 C 34 项清单（未重打 tar，包 D 重刷回归）。
- **诚实边界**：① 真实 ESP32-C3 硅片烧录/外设驱动/功耗未验证；QEMU 模拟的是 riscv32 `virt` 板而非 Espressif `esp32c3` machine，固件与 ESP32-C3 同 ISA（rv32imc_zicsr）但非 ESP32-C3 启动镜像；② Wi-Fi/BLE 协议栈（ESP-IDF 预编译 `.a` 二进制库）未使用也未验证，真机集成由同一固件源码的宿主仿真板经管道→桥完成；③ 物理温湿度传感器为虚拟输入（`/run/aos/body-input/temp_c` 文件）；④ 身体 RAM 账本掉电不丢（无 flash 持久化）；⑤ "手机提醒"落 TUI `[NOTIFY]` 文本通道（无手机推送网关）；⑥ 未引入 FreeRTOS（裸机协作循环，VISION 允许）。

### 4.9 包 D：地基收尾（规则权限模型 + 严格链 `WillRollback` + `aos-recipe` 事务回滚）

- **规则权限模型（`aos-goald`，sha256 `bb1bf5fe…`）**：`<state-dir>/policy.conf`（每行 `key=value`，`#` 注释；`exec_actor=` 可多次、`exec_prefix=` 可多次、`max_exec_rules=8`、`max_rules_per_actor=32`、`max_exec_per_min=12`、`exec_retries=1`、`log_max_bytes=262144`）；`root` 隐式允许 exec，非白名单 actor（如 `agent`）设 exec 规则被拒（rc=2 `GOALD_FAIL: actor 'agent' is not permitted to create exec rules (policy exec_actor)`），仍可设 notify/log 规则与 remove 非 exec 规则；`exec_prefix` 限制 exec `arg` 前缀（不设=不限）；配额：总规则 64（`GOAL_MAX_RULES`）、per-actor、exec 规则总数；`exec` 子进程 rlimit（CPU 5s、NOFILE 64、AS 256MB）+ `setpgid` 超时杀进程组 + `clearenv` 后最小环境（PATH/HOME/SHELL）；失败重试总尝试 `1+exec_retries`（上限 6），耗尽写 `dead.jsonl` 且事件行/账本行带 `attempts=N dead=true`，成功 `attempts=1 dead=false`；`dead` / `dead clear`（归档 `.1`）与 `policy` 子命令；events/notify/dead 超 `log_max_bytes` 轮转 `.1`；规则 `--priority`（-1000..1000，大者先评估，稳定插入排序）；`exec.times` 60s 滑动窗口频率闸（超限输出 `GOAL_RATE_LIMIT id=… max_exec_per_min=…`，`skipped_rate` 计数）；`list`/`GOAL_ADDED` 增 `priority/actor`，`GOALD_STATUS` 增 `dead=N`。`test-aos-goald.sh` 13 项 PASS（原 9 项 + 4 组包 D：权限/配额/重试死信/轮转/优先级/频率闸/64 配额）。
- **严格链 C `aos-core` 真实回滚 `WillRollback`（sha256 `d386b35d…`）**：新行协议 `WillRollback\t<reqid>\t<to_generation>\n`（与 Rust `Route::Rollback`/`WillStore::rollback` 同语义）；校验 `to_generation` 存在且 ≤ 当前 generation，取 `gen<=target` 的最后一条 `theme.package` 的 `new` 真恢复到 `state.toml`（不只是写账本）、账本追加 `actor=system path=theme.package new=<恢复值> reason="rollback to generation N"`、广播 `Event|WillChanged`、回执 `Event|WillApplied|reqid|1|gen|`；越界/无值回执 ok=0 `unknown generation`。同时修复加载逻辑：仅 `path` 缺失或为 `theme.package` 时才用 `new` 覆盖主题（旧逻辑把 `goal.*` 审计行的 `new` 误当主题，且 0 字节 `state.toml` 场景会丢主题）。`build.sh strict`：`NM_WHITELIST_PASS`、`CONFORMANCE_PASS`、`STRICT_TARGET_PASS`。
- **`aos-tools`（sha256 `9834b3df…`）**：新增 `willrollback <socket-path> <reqid> <to_generation>`（成功打印 `WILLROLLBACK_PASS <回执>`，拒 `WILLROLLBACK_FAIL refused: <回执>` rc=1）；修复 `willpatch`/`willrollback` 成功字段解析（`pipes==3`，原 `pipes==4` 偶发把成功回执误判 FAIL）；`build-tools-extended.sh` 本地 IPC 四命令联调（willpatch 8 → willrollback 9 1 → willget 恢复 Tokyo Night → 账本含 `rollback to generation 1` → 越界 999 拒 → `LEDGER_VERIFY_PASS entries=3`）。
- **`aos-recipe` 事务回滚（#11 受控演进）**：新增严格链 C 工具 `build/agent-core/aos-recipe.c`（`build-recipe.sh`，sha256 `9022cd8c…`，纯 libc）：键白名单仅 `body.period_ms`（解析 100..600000、验证边界 100..5000）；`apply --candidate FILE [--actor --reason --apply-cmd --verify-cmd --rollback-cmd]`：备份旧值 `recipe.prev` → 原子写 `recipe.conf` 与 `body.env`（`AOS_BODY_PERIOD_MS=<v>`）→ 执行生效命令（systemd 环境默认 `systemctl restart aos-body.service`）→ 验证（默认内置：边界检查 + 扫 `/proc/*/cmdline` 确认 `aos-body-sim --period-ms <v>` 在跑；systemd 或 `AOS_RECIPE_REQUIRE_PROC` 时要求）→ 失败自动恢复旧配方并重放旧配方、`RECIPE_ROLLBACK … restored_verify=ok`、退出码 3；每次尝试追加 `recipe.history.jsonl`（`applied`/`rolled_back`/`manual_rollback`）；`rollback` 人工恢复 prev；`status/get/history`。`aos-body.service`（sha256 `6aebd0c1…`）改为 `Environment=AOS_BODY_PERIOD_MS=1000` + `EnvironmentFile=-/var/lib/aos/recipe/body.env` + `ExecStart=/bin/sh -c 'exec /usr/bin/aos-body-sim --period-ms "${AOS_BODY_PERIOD_MS}" | /usr/bin/aos-body-bridge --out /run/aos/body'`；`aos-body-sim` 随新 core 重编 `26c51fba…`（`aos-body-bridge` 不变 `1450c663…`，`esp32-body-rv32.elf` 144,044 B `84ac5720…`）。`test-aos-recipe.sh` PASS。
- **QEMU / RV32 门禁**：`verify-strict-inference-qemu.sh` 新增包 D 段（`QEMU_D_POLICY`、`QEMU_D_AGENT_EXEC_RC=2`、`QEMU_D_RETRY=1`、`QEMU_D_DEAD=1`、`QEMU_D_DEAD_CLEAR=1`、`QEMU_D_ROTATE=1`；`QEMU_RB_GEN0/PATCH/STATE1/PATCH2/STATE_PRE/ROLLBACK/STATE2/LEDGER/BAD_RC/GET/VERIFY`（两次 patch 后回滚到 G1 恢复 `QemuRollbackTheme`、越界拒、`LEDGER_VERIFY_PASS entries=33`）；`QEMU_RECIPE_INIT/APPLY(1000→500)/PROC1/MANUAL/PROC2/ROLLBACK(99999 rc=3 restore ok)/AFTER/HIST/LEDGER`）→ `/tmp/aos-strict-inference-qemu-pkgD3` `STRICT_INF_QEMU_RESULT: OK`；`verify-body-rv32-qemu.sh` 用重编 ELF → `BODY_RV32_RESULT: OK`（FRAME1=30/FRAME3=36/HOT_FRAMES=33/SAMPLE_MAX=35）。证据 `evidence/2026-12-23/proactive-goal/qemu-pkgD-RESULTS.txt`、`qemu-pkgD-serial-excerpt.txt`、`packageD-rv32-qemu-RESULTS.txt`、`packageD-rv32-serial-excerpt.txt`。
- **slim tar 重打**：`inject-tui-network.sh` 新增注入 `aos-recipe`（ELF64/`.comment 15.2.0`/NEEDED 白名单校验）并更新 `aos-body.service`，网络清单 34→**35 项**；构建机重打 `/tmp/aos-rootfs-tui-infer-pkgD.tar` **87,470,080 B sha256 `606c0cf2b70935e5bf6b74e7fdd41d97f7eaff21318677bf54de076e5efdd2b9`**，解包复核 35/35 + 严格链 4/4 OK；`flash-tui-rootfs-to-realmachine.sh` `TAR_SHA` 更新并增包 C/D 写盘门卫（`aos-body-sim`/`aos-body-bridge`/`aos-recipe`、`aos-body.service` 含 `--period-ms` 与 `EnvironmentFile`、`aos-core`/`aos-tools` 含 `WillRollback`）。
- **真机增量实证**（192.0.2.102；真机当前运行严格链、`BootCurrent` 非旧栈 0004，写盘脚本门卫不满足，**未执行重刷**，采用增量部署 + `.bak-pkgD` 备份）：7 服务 active；`GOAL_POLICY dir=/var/lib/aos/goal exec_actors=root exec_prefixes=* max_exec_rules=8 max_rules_per_actor=32 max_exec_per_min=12 exec_retries=1 log_max_bytes=262144`；4 条既有目标原样保留（`list` 增 `priority=0 actor=root`）；独立 state-dir `/run/goald-d-rm` 实测 `agent` 设 exec 拒 rc=2、`exec_retries=2` 规则 `d-fail`（`exit 3`）→ 事件 `attempts=3 dead=true` + `dead.jsonl` + `dead clear` 归档 + `GOALD_STATUS dead=0`；权威账本：gen31→32 `theme.package=PkgD-Rollback-Test` → `willrollback 31` → gen33 `new=Nord` 真恢复 `state.toml` + 越界 999999 拒 + `LEDGER_VERIFY_PASS entries=33`，重启 `aos-core` 后 `WILLGET Nord`、`generation=33`；随后死信测试新增 `goal.rule.d-fail`(gen34)/`goal.event.d-fail`(gen35)，终态 `LEDGER_VERIFY_PASS entries=35`、`state.toml` `theme.package = "Nord"`；`aos-recipe`（`/var/lib/aos/recipe`）：apply 1000→500（`body-sim --period-ms 500`、sample 加速）、人工回滚恢复 1000、非法 99999/88888 自动回滚 rc=3（`restored=1000 restore_apply_exit=0 restored_verify=ok`）、`history=4`、终态 `recipe.conf=1000`、`aos-body active` 31/58。证据 `evidence/2026-12-23/proactive-goal/packageD-realmachine.txt`、`packageD-tar.txt`（SHA256SUMS 25 项自校 OK）。
- **诚实边界**：① 真机 p7 rootfs **重刷未做**——需用户明确授权后回旧栈（`BootCurrent=0004`）+ 重启 + `AOS_REALMACHINE_FLASH_CONFIRM=YES AOS_SUDO_PW=… bash flash-tui-rootfs-to-realmachine.sh`（tar `606c0cf2…`，保留 `.pre-tui-wifi` 回退），重刷后再做全链回归；当前真机与 tar 内容等价靠增量部署 + `.bak-pkgD` 回退；② `aos-recipe` 的「重编」在真机体现为配方落盘 + 重启对应服务（真实设备无编译器），未在真机执行内核/ELF 编译；③ 规则 `actor` 为 CLI 声明身份（`[A-Za-z0-9._-]` ≤23），实际权限边界仍由状态目录/服务属主决定（rootfs 中目录 root 所有）；`max_exec_per_min` 用 `exec.times` 滑动窗口文件（非内核级限流）；④ 两套 will 账本并存：Rust `aos-comp-headless` 网关 `/var/lib/aos/will`（空目录，`Route::Rollback` 走 `WillStore::rollback` 已实现但真机无该状态）vs 严格链 `aos-core` `/var/lib/aos/will.jsonl`（本轮 `WillRollback` 落此）；⑤ 真实 LLM SSE 流 QEMU 覆盖、bless efivars、SAE/DHCP 数据面、BTF/CO-RE、物理坏道、tty1 真人拍屏仍为 UNVERIFIED（本轮未动）。

### 4.10 包 E：能力发现与授权租约 + 通知出箱投递（QEMU/RV32 门禁 + C 单测，真机 BLOCKED）

- **目标与机制**：VISION §9 第 2/3/4/6 步 + G6 能力可塑 + G8 受控演进；「能力发现 → 授权租约 → 通知出箱投递 → 取消释放」，复用 `aos-goald` / `aos-core` will 账本 / `notify.jsonl` / `aos-recipe`，不另起状态库。
- **严格链 C 新件（cross2 GCC 15.2.0 + sysroot-p6，`.comment=15.2.0`、`NEEDED=libc.so.6`）**：`aos-caps.c`（44,264 B，sha256 `3346da2a79e4bbe7d02eaffe71d1232ad95869897f83c97999327fb7513cdf0e`）提供 `discover`/`resolve`/`grant`/`grant-auto`/`release`/`status` 与 `manifest.jsonl`/`grants.jsonl`/`leases.jsonl`、`cap_actors`/`max_leases` 策略、`notify-lan.json` 仅回环或策略私网白名单（禁公网）、`cap.grant.*`/`cap.release.*` 审计-only WillPatch；`aos-notify-d.c`（31,312 B，sha256 `92ea347cfeb265e5a5c2a387d232f84b696158fcab8f7ad6d61084eac3091846`）以 `notify.outbox.seen` 字节游标仅处理 `channel=phone-lan`，HTTP/1.0 POST JSON 到授权回环端点（5s 超时、仅 2xx、不执行返回），3 次尝试后置 dead + `dead.jsonl`，`delivery.jsonl` + `notify.delivery.<id>` 账本、`delivery_id` 去重幂等；`aos-notify-d.service`（231 B，sha256 `f6aa3812ade0bb76be0bda0265f6657789fa0a11f42b5c5b65eb73cfa9f8554f`）`ExecStart=/usr/bin/aos-notify-d --daemon`、`After/Wants=aos-goald.service`、`Restart=always`。
- **重编件**：`aos-goald`（53,848 B，sha256 `4d81383c4fe750b3d4f94c8a271f7176673bd69518fab9843d7d8f9878733a5f`）notify 行增 `channel`/`delivery_id`（`dlv-<epoch>-<seq>` 持久化计数）、`rules.jsonl` 增 `notify_channel`，`cmd_add` 按 `--cap`/`--notify-channel phone-lan` 联动 grant、`cmd_remove` 联动 release（`AOS_CAPS_BIN` 缺失静默跳过）；`aos-core`（35,216 B，sha256 `9f05ce32cac928bfd9f013ec6b9227adab5caa324bf5dddf6c78644de74f09f3`）WillPatch 白名单仅追加 `cap.grant.<cap>`/`cap.release.<cap>`/`notify.delivery.<id>`（`[A-Za-z0-9._-]` 1..48，审计-only，不写 `state.toml`，不影响 WillRollback）。
- **单测/契约**：`test-aos-goald.sh` 13 组/16 项、`test-aos-caps.sh` 7 项、`test-aos-notify-d.sh` 5 项全 PASS；`cargo test -p aos-ipc` **60 passed**（`mind.rs` 增 `CapsManifestEntry` + 3 项契约测试）。
- **QEMU / RV32 门禁**：QEMU 7.2 TCG `STRICT_INF_QEMU_RESULT: OK`，26 项 `QEMU_E_*` 全通过、无 degraded（`discover total=14 available=12`、resolve 正/负例、grant `leases=1` + `cap.grant.disk_free_mb` `LEDGER_VERIFY_PASS entries=34`、回环 HTTP CGI `127.0.0.1:18888` 实收 1 条且二次 `--once` 不重发、release `leases=0` + `cap.release.disk_free_mb` `LEDGER_VERIFY_PASS entries=36`）；RV32 `BODY_RV32_RESULT: OK`（HOT_FRAMES=35、SAMPLE_MAX=37、ELF SHA `84ac5720…`）。
- **注入清单与 tar**：清单 35→**38 项**（+2 ELF +1 unit，`EXPECTED_PATHS=38` 计数门卫），严格链清单仍 4 项、零宿主 `192.0.2.160` 残留；slim tar **87,562,240 B** sha256 `0ecaeac89673124ecf8eeeaf0c83c8eb5435993cf3ea4dd07e6f16af34a3a8ab`（38/38 + 4/4 OK）；`flash` `TAR_SHA` 同步并补包 E 可执行门卫，`BootCurrent=0004` 旧栈写盘门卫保留。
- **证据**：`evidence/2026-12-23/proactive-goal/` 下 `packageE-qemu-RESULTS.txt`、`packageE-qemu-serial-excerpt.txt`、`packageE-rv32.txt`、`packageE-tar.txt`、`packageE-c-tests.txt`、`EVIDENCE.SHA256SUMS`（5/5 SHA 自校 OK）。
- **诚实边界（不得写成 PASS）**：真机增量验证 **BLOCKED**（缺 `AOS_REALMACHINE_ROOT_PW`，未登录/未部署/未伪造真机证据）；「手机提醒」为受控本机回环 HTTP 通道，非真实手机推送网关；真实 ESP32-C3 硅片/ESP-IDF/物理传感器未验证；actor 非内核级隔离；无多小时长稳；真机 p7 全量重刷待授权（旧栈 `BootCurrent=0004` + 新 `TAR_SHA`）；凭据轮换仍未做。

### 4.11 包 F：能力/授权 TUI 命令与自然语言入口（单测 + QEMU 门禁，真机 BLOCKED）

- **目标**：把包 E 的能力/授权从 CLI 提升到 TUI 与自然语言入口（VISION G6/G8）：查看能力清单与租约、给长期目标规则授权、释放授权。
- **实现**：`compositor/crates/aos-agent-chat/src/controller.rs` 增 `CapCommand{List,Grant{rule,cap,reply},Release{rule,reply}}` 与 `Route::Capability`，`extract_cap()` 用 `ascii_tokens`/`is_rule_token`/`is_cap_token` 做确定性解析（fail-closed，非能力话术返回 None），并**放在 Rollback 与 `extract_goal` 之前**——否则「撤销 goal-disk-free-lt-200 的授权」里的 `200` 会被回滚解析误当 generation（单测已锁）；`main.rs` 增 `caps_goal_dir`/`caps_bin`/`run_caps`/`execute_cap`（Grant 成功返回 `{reply}\n{out}` 附 `CAP_GRANT` 行）；`aos-tui/src/main.rs` HELP 增 3 行 + `:caps|:c`、`:grant <rule> <cap>`、`:release <rule>`（`AOS_CAPS_BIN`/`AOS_GOALD_STATE_DIR` 可覆盖）。
- **单测/门禁**：`cargo test -p aos-agent-chat -p aos-ipc` 59 + 60 passed（新增 6 个 `cap_*` 用例）；QEMU 7.2 门禁 `STRICT_INF_QEMU_RESULT: OK`，`QEMU_F_*` 10 项全过（`QEMU_F_TUI_CAPS`/`QEMU_F_NL_CAPS` → `CAP_STATUS … leases=0`；`QEMU_F_NL_GRANT=CAP_GRANT cap=disk_free_mb rule=f-rule`；`QEMU_F_TUI_RELEASE=CAP_RELEASE rule=f-rule removed=1 released=1` → `leases=0`；`:grant f-rule2` → `leases=1` → `:release f-rule2` → `leases=0`；`QEMU_F_LEDGER=LEDGER_VERIFY_PASS entries=40`）。F 段统一用默认 `/var/lib/aos/goal`（NL 路径经常驻 agent-chat，env 不能由 TUI 传入；若 TUI 本地命令改隔离 state-dir 则 `removed=1` 不成立）。
- **产物与证据**：`aos-agent-chat` 5,015,976 B `3e7985b504ab814c6880ece8bd7026b5ac3934e7885e4674a72b70a0d6b4626d`、`aos-tui` 2,521,608 B `df2dfb7271c05a8a73f2b7a84fa1eed1d00f8509efb1096ff667114ae190aeb6`；tar `290658b0…`（87,572,480 B）；`evidence/2026-12-24/proactive-goal/`（5 文件 + `EVIDENCE.SHA256SUMS` 5/5）。
- **诚实边界**：真机增量验证 **BLOCKED**（严格链 dropbear 拒绝密钥登录：rootfs `authorized_keys` 属主为 uid 1000，`flash` 脚本已补 `chown root:root`/`chmod 700|600`，待旧栈重启触发写盘）；NL 解析为确定性规则，不支持复杂/歧义表达；UI 仍为 ASCII。

### 4.12 包 G：严格链图形桌面 `aos-desktop`（fbdev 直写 + evdev 键盘；QEMU 截图/发键门禁；真机 BLOCKED）

- **目标**：把严格链 tty1 从 ASCII 文本界面升级为图形桌面（「GUI 图形桌面」边界首版）；不引入 Wayland/X11/Slint 运行时、不新增 rootfs 系统库、不依赖系统字体文件；数据全部来自既有账本与 `aos-ipc`。规格：`deliverables/software-company/aos-desktop-package-g-2026-12-24.md`。
- **实现（新静态 crate `compositor/crates/aos-desktop`，Rust 1.91 static-pie，依赖仅 `aos-ipc` + `libc`）**：`fb.rs` 打开 `/dev/fb0`、`FBIOGET_VSCREENINFO/FSCREENINFO`、只收 32bpp + RGB 三通道 length=8（fail-closed）、按位域偏移打包 mmap 直写；`/dev/tty1` `KDSETMODE(KD_GRAPHICS)` 与 fbcon 互斥、退出/panic 恢复 `KD_TEXT`；`input.rs` 扫描 `/dev/input/event*` 键盘 `EVIOCGRAB` 独占 + US 键位（Shift 符号、F1–F6、F10、PgUp/PgDn、Up/Down 历史、Backspace/Esc/Enter）；`font.rs` + `assets/atlas.bin`（123,005 B，`f10dcb9e…`，4 档字号 {14,18,26,40} × 95 字形，DejaVuSansMono 自由许可，`gen-desktop-font-atlas.py` 在构建机 Pillow 生成、可重放、`include_bytes!`）；`canvas.rs`/`theme.rs`/`views.rs` DECK 16 色令牌 + 方角 + 1px 线 + 角标，顶栏（`AOS // DESKTOP` + hostname + F1–F6 页签 + 模型徽标 + 时钟）、左 72% 主区、右 28% 坞 5 卡（AGENT STATE / NOTIFICATIONS / GOALS / LEASES / KEYS）、底 `aos>` 输入行、`:help` 浮层；6 视图 `chat/alerts/goals/caps/mind/system`；`h≥1400` 用 (label18/body26/hero40) 档、`h<1400` 用 (14/18/26) 档、窄档隐藏 hostname；`state.rs` 真实读 `notify.jsonl`/`rules.jsonl`/`caps/leases.jsonl`（TSV）/`caps/grants.jsonl`/`caps/manifest.jsonl`/`mind/experiences.jsonl`/`skills-drafts/*/SKILL.md`、`statvfs` 磁盘、`systemctl is-active` 服务（5s）；`main.rs` 30fps 上限主循环、IPC `Subscribe{name:"aos-desktop"}` + `AgentPrompt`/`AgentReply`/`AgentModel`、状态行 `/run/aos/desktop-status.txt`（原子重写）、`SIGUSR1` 写 P6 PPM 快照 `/run/aos/desktop-snap.ppm`；`--dump <out.ppm> [--size WxH]` 无头渲染（预览/门禁/单测）。
- **注入与门禁**：`inject-tui-network.sh` 注入 `usr/bin/aos-desktop` + `aos-desktop@tty1.service`（`Conflicts=getty@tty1 serial-getty aos-tui@tty1 aos-console`，enable 桌面、`aos-tui@.service` 保留未 enable），清单 38→**40 项**（`EXPECTED_PATHS=40`，严格链仍 4 项）；`verify-strict-inference-qemu.sh` 改为 `-display none -vga std -monitor unix:$RUN/mon.sock,server=on,wait=off`（保留 `-serial file:`），guest 脚本 G 段 + host HMP 驱动（`screendump` 拍 `desktop-0/1.ppm`、`sendkey` 键入 `:caps`（`shift-semicolon`+`c a p s ret`）与 `hello`+`ret`）+ host PPM 校验（P6、宽高==`QEMU_G_GEOM`、非黑≥1%、amber 像素、两图字节差>0）。
- **门禁抓到的真 bug（首轮 FAIL → 修复 → 复跑 PASS）**：`fb.rs` `FbInfo::parse` 读 `fb_var_screeninfo` 位域偏移错 4 字节（28/40/52 实为 `grayscale`/`red.msb_right`/`green.msb_right`）→ efifb 下三值全 0 → `pack=r|g|b` 只写最低字节 → 内存 `[r|g|b,0,0,0]` 被当 XRGB8888 读成**整屏蓝单色**；`--dump` 与状态统计走 RGB24 画布看不出，QEMU `screendump` 的 `QEMU_G_PPM0_AMBER=0` 抓到。修为 red.offset@32/green@44/blue@56 + length@36/48/60（≠8 或 offset+len>32 fail-closed）、`pack` 按 length 掩码，`fake_var` 改真实布局并新增 3 个防回归单测（52 passed）。
- **结果**：`cargo test -p aos-desktop` **52 passed**；二进制 `aos-desktop` 2,931,728 B sha256 `6c71936fcfda644321a3aef7e5b7093c2b55876835cc62dae846a0defc794464`（static-pie、无 `NEEDED`）；QEMU 7.2 门禁 `STRICT_INF_QEMU_RESULT: OK`：`QEMU_G_SERVICE=active`、`QEMU_G_GEOM=1280x800`、`QEMU_G_NONBLACK=92`、`QEMU_G_AMBER=2370`、`QEMU_G_SNAP=1`（3,072,016 B）、`QEMU_G_VIEW_CAPS=1`、`QEMU_G_SNAP2=1`、`QEMU_G_MSGS=5`、`QEMU_G_STATE=ready`；`QEMU_G_PPM0_AMBER=2370`（与状态文件一致）、`QEMU_G_PPM1_AMBER=3428`、`QEMU_G_PPM_DIFF=194289`、`PPM0/1_NONBLACK_OK=1`、`AMBER_OK=1`、`DIFF_OK=1`；tar `f887f7fd02d20d57f8faa2052f3ca7c9fa499a283ac798cf2d05da8fcf8082a8`（**90,511,360 B**，解包 40/40 + 4/4 OK），`flash` `TAR_SHA` 已同步。
- **证据**：`evidence/2026-12-24/desktop/`（`packageG-inject.txt`、`packageG-tar.txt`、`packageG-qemu-RESULTS.txt`、`packageG-qemu-console.txt`、`packageG-qemu-serial-excerpt.txt`、`ppm-check.txt`、`desktop-0.ppm`、`desktop-1.ppm`、`EVIDENCE.SHA256SUMS` 8/8 OK）。
- **诚实边界（不得写成 PASS）**：真机重刷/真机桌面 **BLOCKED**（2026-12-24 13:22 旧栈写盘成功 `FLASH_RC=0`、`BootNext=0002`、新 rootfs 清单 40/40+4/4 自校通过，`sudo reboot` 后 `192.168.31.102:22` 与 `192.168.31.113:22` 均不可达，真机桌面屏幕未取到，待物理看屏/排查；真机 efifb 2560×1600 实拍未做，仅 2560×1600 与 1024×768 无头预览 + QEMU 1280×800 实机截屏）；ASCII-only（无 CJK 字形，中文回执按 `ascii_reply` 折叠为 `.`）；无鼠标/触控板指针（键盘驱动）；单显示器、单窗口、无合成器/动画；fbdev 仅 32bpp fail-closed；无长稳；`aos-desktop@tty1` 与 `aos-tui@tty1` 互斥（TUI 仅回退）。

### 4.13 包 G2 / G2b：桌面 v2「MÖBIUS」——结果优先 + 知识能力视图 + 粒子莫比斯环（单测 64 + QEMU 门禁，真机 BLOCKED）

- **目标**：按用户要求重做桌面（包 G 的 6 视图 DECK 面板被否定）——「用户不想看那些，只想看到想要的结果；上一版里要展示的东西包括我们获取到多少知识能力，那是最主要给用户看的」；形态上不用平铺，改为**立体莫比斯环**，且**用无数粒子、不要线条**。
- **交互与布局**：视图收敛为 2 个——`Result`（默认；空闲 hero `WHAT DO YOU WANT TO GET DONE?`，有对话后 `YOU`→`RESULT` 折行正文、`WORKING` 思考态、PgUp/PgDn 贴底滚动；`notify.jsonl` 新条目去重后以 `NOTIFY: …` 追加；系统提示不进结果流）与 `Knowledge`（大数字 `KNOWLEDGE`=experiences+skills_total、`CAPABILITY`=avail/total；明细 `EXPERIENCES`/`SKILLS m (k APPROVED)`/`CAPABILITIES a/b`/`LEASES`/`GOALS`/`MEMORY`；列表 `SKILLS`（active/draft/retired）与 `CAPABILITIES`（name + AVAILABLE/LEASED/UNAVAILABLE）；空态 `NO DATA YET`；不打印原始 TSV/JSON）。F1/F2 切换；冒号命令 `:help`、`:result|:chat|:home`、`:knowledge|:caps|:mind`、`:quit`；非冒号文本仍直发 IPC `AgentPrompt`。顶栏左六边形品牌标记 + `AOS` + `2.1.0`（版本号来源），右 `provider/model [state]` + `HH:MM:SS`；底 `aos>` 输入行 + 键位提示。布局 `k=h/1600`，环半径 `832·min(h/1600, w/2560)`（2560×1600→832px，1024×768→333px），环心 `h*0.44`，居中面板 42%×50%。
- **莫比斯粒子环（`mobius.rs`，G2 线条版 → G2b 粒子重写）**：参数曲面 `P(u,v)=((R+a·v·cos(u/2))·cos u, (R+a·v·cos(u/2))·sin u, a·v·sin(u/2))`；`TILT_DEG=62.0`、`OMEGA=0.25 rad/s`、`A_RATIO=0.15`、`CAM_D=3.6`、`Z_HALF=1.15`。粒子 `N_U=288 × N_V=15 = 4,320`（u/v ±0.45 步长 hash 抖动）+ `N_EDGE=600`（`|v|∈[0.93,1]`）共 **4,920 粒**；深度配色 `GRID→GHOST` 1px 暗尘 / 中段 2px / 近侧 3×3 亮心 + 半径 2 微 halo，两遍绘制（先暗后亮）+ hash 相位闪烁 + yaw 正弦（0.80–1.00）；小屏抽稀 `stride = r≥540→1、≥400→2、否则 6`（1024×768 → 820 粒）。**无任何线段/横肋/边线**（`draw_thick_line` 仅留给 `views.rs::draw_brand` 六边形品牌标记）。知识/能力节点画在粒子之上（能力 GHOST→ACCENT amber，知识 FAINT→SUCCESS cyan，亮心 3×3..5×5 + 光晕，`scale=(r_px/832).clamp(0.55,1.3)`）；`node_count` 封顶 64、`node_kinds` 交错。`--dump` 固定 yaw=0 可复现（同秒两次逐字节一致，跨秒仅时钟区不同）。
- **数据与状态**：`state.rs` 重写——`View{Result,Knowledge}`、`Data` 新增 `manifest`/`skills_approved`/`ledger_rows`（删 services/hostname/uptime/disk）；`UiState` 增 `rot_deg`、`sync_notifications` 游标去重、`status_line()` 新格式（`know_exp`/`know_skills`/`know_skills_ok`/`caps_total`/`caps_avail`/`caps_leases`/`goals`/`ledger`/`rot_deg`）；`parse_experiences_count` 数带 `"kind"` 的行，`load_skills` 读 `skills-drafts/*/SKILL.md`；`/run/aos/desktop-status.txt` 同格式，fail-closed 时新字段置 0。`main.rs` 增 `mod mobius`，`run_desktop` 按 elapsed 推进 `rot_deg`（`OMEGA*elapsed`，1° 步进），`--dump` 固定 0。
- **结果**：`cd compositor && cargo test -p aos-desktop` → **64 passed / 0 failed / 1 ignored**（ignored=`views::tests::preview_ppms`；分模块 canvas 6 · fb 6 · font 5 · input 5 · mobius 6 · state 21 · main 4 · views 11）。`aos-desktop` 2,732,376 B sha256 `3efb249d47b1b25a8b1fe55203175203332a7546a24e26d0aaf2acdc460b5287`（static-pie、statically linked）；冒烟 2560×1600 nonblack 26% amber 6,859、1024×768 nonblack 26% amber 1,522；`--dump` 2560×1600 wall 0.07–0.08 s、maxrss≈25.6 MB。QEMU 7.2 门禁 `STRICT_INF_QEMU_RESULT: OK`：`QEMU_G_SERVICE=active`、`QEMU_G_VIEW=result`、`QEMU_G_GEOM=1280x800`、`NONBLACK=27`、`AMBER=3311`、`QEMU_G_STATUS=DESKTOP_STATUS view=result … know_exp=6 know_skills=2 know_skills_ok=0 caps_total=14 caps_avail=12 caps_leases=1 goals=3 ledger=39 rot_deg=331`、`QEMU_G_VIEW_KNOWLEDGE=1`、`QEMU_G_KNOW2=9`、`QEMU_G_ROT2=40`、`QEMU_G_SNAP=1`（3,072,016 B）、`QEMU_G_SNAP2=1`、`QEMU_G_MSGS=5`、`QEMU_G_STATE=ready`；host PPM 校验 `PPM0_AMBER=3285`、`PPM1_AMBER=4886`、`NONBLACK_PCT=100.00`、`QEMU_G_PPM_DIFF=188912`、`DIFF_OK=1`。tar `1f4b4c425f2bf64b6a94041d111f99a314880238eb06aaf94c14ea1b8a38714c`（**90,306,560 B**，清单 40+4 项，`model-manifest.json` sha `47ad75ca…e85f7c` 未变），`flash` 脚本 `TAR_SHA` 已同步。完整 serial sha256 `43612256…` bytes 53512。
- **门禁契约更新（`verify-strict-inference-qemu.sh`）**：`QEMU_G_VIEW=result`、切 `Knowledge` 后 `QEMU_G_VIEW_KNOWLEDGE=1` 且 `QEMU_G_STATUS2=DESKTOP_STATUS view=knowledge`；新增 `KNOW`/`KNOW_SKILLS`/`KNOW_SKILLS_OK`/`CAPS`/`CAPS_AVAIL`/`CAPS_LEASES`/`GOALS`/`LEDGER`/`ROT` 断言（只要求是数字，不要求非零，避免 fixture 依赖）；`KNOW2`/`ROT2`。**门禁时序竞态修复**：`127.0.0.1:4096 未 LISTEN` 曾 FAIL——`aos-inference.service` 是 `Type=simple`（active 立刻，但 bind 需加载 GGUF），v2 首帧渲染抢 TCG vCPU 使 bind 落在单次 `sleep 30` 读数之后约 1s；改为 CHK 轮询 `/proc/net/tcp`（awk 判 `0100007F:1000` + `0A`）最多 90s 直至 ≥1，host 断言 `QEMU_LISTEN_COUNT=1`/`WILDCARD=0` 未放松。
- **证据**：`evidence/2026-12-24/desktop-mobius/`（`packageG2b-qemu-RESULTS.txt`、`packageG2b-qemu-console.txt`、`packageG2b-qemu-serial-excerpt.txt`、`ppm-check.txt`、`desktop-0.ppm`、`desktop-1.ppm`、`desktop-0.png`、`desktop-1.png`、`EVIDENCE.SHA256SUMS`，`shasum -a 256 -c` **8/8 OK**）。预览图目录 `/tmp/aos-mobius-preview/`（idle/result/result-working/result-rot120/knowledge/help/idle-empty × 2560×1600/1024×768）。
- **诚实边界**：真机侧仍 **BLOCKED**——真机 2026-12-24 13:24 重启后 113/102 均不可达（待冷启动后以新 tar 重刷才能上粒子桌面）；QA 观测到状态行 `know_exp/know_skills/goals` 与 Knowledge 面板数字存在一帧级口径差（切换后状态行变 9/4；非门禁，未修）；1024×768 抽稀至 820 粒（非全量 4,920）；ASCII-only（无 CJK 字形）、无鼠标/触控、单显示器、fbdev 32bpp fail-closed、无长稳；无头预览与 QEMU 1280×800 截屏不等于真机 2560×1600 efifb 实拍。

---

## 5. 环境与入口（接手后先核对）

| 环境 | 入口 | 用途 / 说明 |
|---|---|---|
| **Linux 构建机** `aos-builder` | `192.0.2.164:2222`，用户 `ubuntu`；`/glibc-lab/cross2`、`/glibc-lab/sysroot-p6`、`/glibc-lab/sysroot3`、`/glibc-lab/work/strict-inference/llama.cpp` | **唯一能产严格链 ELF 的地方**（GCC 15.2.0 + sysroot-p6）。同步脚本 `build/real-machine/sync-to-builder.sh`（`REMOTE=aos-builder`，勿塞 `ssh -p`；带 `--delete`，勿同步到旧目录 `DEST=aos`） |
| **真机（严格链）** | `root@192.0.2.102`，密码（见安全交接渠道）；Wi-Fi `803`；rootfs rw，p7 持久目录 `/var/lib/aos` | 真机端到端实证。当前严格链在线可 SSH |
| **宿主侧推理** | `192.0.2.160`；ollama `127.0.0.1:11434` + `deepseek-coder:6.7b`；桥接 `:4096` | 当前真机真实推理依赖，待严格链推理后端替换后停用 |
| **本地 Mac（出差机）** | `/path/to/aos-local-build/`（arm64 macOS，不进仓库） | 断网可改代码、重编译 native 诊断二进制、跑质量门与协议测试；**不能产严格链 ELF** |

> 凭据与历史拓扑细节已在 2026-12-23 全历史脱敏中移除，真实口令仅经安全交接渠道提供；处置与轮换步骤见 [`SECURITY-ROTATION.md`](SECURITY-ROTATION.md)。

---

## 6. 关键文件索引（按序读）

1. `docs/VISION.md`（终极目标纲领、G1–G8、主体/器官判据、终局验收场景）→ 本报告 `PROGRESS-REPORT.md` + `HANDOFF.md` §1–2、§6（铁律）
2. `README.md`（项目定位、分层状态表、诚实边界）
3. `CHANGELOG.md` 顶部三条（2026-12-23 完整落地 / 真实推理接入 / 严格链推理本地实证）
4. 当前主线 PRD + 架构：`deliverables/software-company/aos-strict-inference-{prd,architecture}-2026-12-23.md`
5. 严格链推理配方：`build/real-machine/strict-inference/`（先读 `pins.env`）+ `build-strict-inference.sh` + `fetch-strict-model.sh`
6. 真机接入/回退：`build/real-machine/wire-real-inference.sh`、`aos-opencode-bridge.py`、`test-opencode-bridge.py`
7. 协议契约源头：`compositor/crates/aos-agent-chat/src/{engine.rs,bridge.rs}`（`part()` 三条件、`belongs()`）
8. 证据总览：`build/real-machine/evidence/2026-12-23/` 与 `2026-12-24/`（各目录 `RESULTS.md`/`*-RESULTS.txt` + `EVIDENCE.SHA256SUMS`）
9. 严格链图形桌面（包 G）：`deliverables/software-company/aos-desktop-package-g-2026-12-24.md` → `compositor/crates/aos-desktop/`（`fb.rs`/`input.rs`/`views.rs`/`state.rs`/`main.rs`）→ `build/real-machine/{gen-desktop-font-atlas.py,build-desktop.sh}` → `evidence/2026-12-24/desktop/`
10. 架构设计（v1.0，定位澄清「融合式不是外挂/替换」+ 人的模型 + L1–L5 分层/八服务/数据/流程/授权/演进）：`docs/ARCHITECTURE.md` → 桌面 v2 粒子莫比斯环 `compositor/crates/aos-desktop/src/mobius.rs`（+ `state.rs`/`views.rs`/`main.rs`）→ `evidence/2026-12-24/desktop-mobius/`（详见 §4.13）

---

## 7. 下一步行动清单（2026-12-23 更新）

> T03 注入/写盘/wire 本机化、T04 QEMU 门禁（QEMU 7.2 TCG AVX2）、T05 真机 A/B/C 实证全部通过并落证据；真机当前运行严格链 + `aos-strict` 本机回环推理。PRD P0-01–P0-07 工程侧已闭环。剩余：

0. **主动主体闭环（包 A/B/C/D/E 已闭环，地基收尾完成；剩真机重刷待授权 + 包 E 真机 BLOCKED）**：规则引擎 + 自然语言设目标 + will 账本审计 + TUI 通知 + svc/http/外部身体传感器 + G4 经验沉淀/失效修正 + ESP32 最小身体（VISION §9 阳台温度提醒）+ 规则权限模型/配额/重试死信/优先级/日志轮转 + 严格链 `WillRollback` 真实回滚 + `aos-recipe` 事务回滚（#11）+ 包 E 能力发现/授权租约/通知出箱投递（§4.10）均已落地（§4.4–§4.10）。包 D 遗留：① **真机 p7 rootfs 重刷未做**——当前真机运行严格链（`BootCurrent` 非旧栈 0004），写盘脚本门卫要求旧栈；slim tar 已重打（`606c0cf2…` 87,470,080 B，清单 35 项 + 严格链 4 项）、`TAR_SHA` 与门卫已更新，待用户明确同意后回旧栈 + 重启 + `AOS_REALMACHINE_FLASH_CONFIRM=YES AOS_SUDO_PW=… bash build/real-machine/flash-tui-rootfs-to-realmachine.sh`，随后全链回归（保留 `.pre-tui-wifi` 回退）；当前真机为等价增量部署 + `.bak-pkgD` 备份；② 可选剩余边界（真实 LLM SSE 流 QEMU、bless efivars、SAE/DHCP、BTF/CO-RE、物理坏道、tty1 拍屏）保持 UNVERIFIED。包 E 状态：QEMU 7.2 `STRICT_INF_QEMU_RESULT: OK`（26 项 `QEMU_E_*`）、RV32 `BODY_RV32_RESULT: OK`、三套 C 单测 + `aos-ipc` 60 passed、新 slim tar `0ecaeac8…`（87,562,240 B，清单 38 项）与 `TAR_SHA`/门卫已同步；但**真机增量验证 BLOCKED**（缺 `AOS_REALMACHINE_ROOT_PW`，未登录/未部署/未伪造真机证据），「手机提醒」仅受控本机回环 HTTP 通道，非真实手机推送网关。
0b. **包 F / 包 G（2026-12-24，已完成）**：包 F 能力/授权 TUI 与自然语言入口（§4.11）与包 G 严格链图形桌面 `aos-desktop`（§4.12）均已落地并通过 QEMU 门禁；当前 slim tar `f887f7fd…`（90,511,360 B，40 项清单 + 严格链 4 项），`flash` `TAR_SHA` 已同步。两者真机侧均 **BLOCKED**：重刷需旧栈 `BootCurrent=0004` + `chown root:root` 属主修复（`flash` 脚本已补，守护 `/tmp/aos-reflash-resume.sh` 等旧栈 `192.168.31.113:22` 上线自动执行），真机桌面实拍（`SIGUSR1` 取回 PPM）待重刷后做。当前真机为包 E 时代的严格链（TUI 在 tty1，无桌面）；桌面 v1 边界见 §4.12（ASCII-only、无指针、单显示器、fbdev 32bpp、无长稳）。
0c. **包 G2 / G2b 桌面 v2（2026-12-24，已完成）**：桌面按用户要求重做为「结果优先 + 知识能力视图 + 4,920 粒立体莫比斯环（无线条）」（§4.13）；单测 64 passed、QEMU 门禁 `STRICT_INF_QEMU_RESULT: OK`（`QEMU_G_*` 新字段 + PPM amber 3285/4886）、证据 8/8；slim tar `1f4b4c42…`（90,306,560 B，40+4 项），`flash` `TAR_SHA` 已同步。真机 **BLOCKED**：2026-12-24 13:24 `sudo reboot` 后 102/113 均不可达（待用户彻底冷启动：长按电源 10 秒断电 10 秒再开），上线后需确认 `BootCurrent`、以 G2b tar 重刷，再取 `/run/aos/desktop-status.txt`、`SIGUSR1` 快照与 2560×1600 实拍；回退备份 `/boot/aos-strict-rootfs.pre-tui-wifi` 仍在。待定：状态行与知识面板数字一帧级口径差是否修、1024×768 抽稀是否接受。
1. **p7 余量 + 旧备份清理（已完成）**：2026-12-23 真机就地清理构建残留 `/usr/include`、`/usr/share/i18n`、`/usr/share/doc`、`/usr/lib{64}/*.a`（约 43MiB）后，再通过同设备二次挂载（`busybox mount -t ext4 /dev/nvme0n1p7 /mnt`，只读查看后删过期目录）清理 p7 子目录外两份过期备份 `aos-strict-rootfs-pre-diag`、`aos-strict-rootfs.pre-tui`，保留最近一份回退 `aos-strict-rootfs.pre-tui-wifi`（120.5M）；p7 由 800.7MiB used / 105.6MiB avail → **572MiB used / 334MiB avail（63%）**。清理后 5 服务 active、`--status` MODEL_SHA_OK/BINARY_SHA_OK/READY=1、`/global/health` 正常、双清单 5+26 项 OK、网关 ping 通（证据 `evidence/2026-12-23/strict-inference/realmachine/p7-cleanup.txt`）。**配方同步**：`inject-tui-network.sh` 增 `SLIM_ROOTFS`（默认 YES）裁剪构建残留；构建机重跑注入（沿用真实凭据参数）得 slim rootfs 84M，新 tar 87,040,000 B、sha256 `3b5b094b…`（旧 `b92a4d9b…` 128,778,240 B 含残留），`flash-tui-rootfs-to-realmachine.sh` `TAR_SHA` 已更新；slim rootfs 重跑 QEMU 7.2 门禁 `STRICT_INF_QEMU_RESULT: OK`（`qemu/RESULTS-slim.txt`、`serial-excerpt-slim.txt`）。真机当前 rootfs 内容与 slim tar 等价（同一清理项），无需重刷。
2. **凭据轮换仍未做**：见 `SECURITY-ROTATION.md`（Wi-Fi PSK、root/aos 口令、VNC、构建机账号等），仓库脱敏不能替代轮换。
3. **收尾同步**：`CHANGELOG.md` / `HANDOFF.md` / README 已同步 T03/T04/T05 状态与已知限制；旧栈 fallback（`192.0.2.160` 宿主桥）仅保留作开发对照，不参与严格链。

**仍未闭环的其它边界（不得写成 PASS）**：真机 bless 的 efivars 持久化、跨机真实 AP 的 SAE/DHCP 数据面、ESP32 runtime、BTF/CO-RE、systemd bpf-framework、物理坏道、GUI 图形桌面、tty1 物理键盘真人按键二次拍屏。

---

## 8. 已知坑与教训（避免重踩）

- **AOS 知识直达会掩盖 LLM 链路真假**：`/var/lib/aos/agent/aos/agents/atlas/knowledge.jsonl` 被 `controller::classify` 相似度检索命中即回放 `KnownAnswer`，绕过 LLM；`learn::MIN_ANSWER=24` 短答按设计不沉淀。任何推理验证必须隔离知识库 + 随机化 prompt + 唯一 nonce，且过滤 `[BUSY] .` 动画假阳性。
- **bash 全角标点紧跟变量**：`"...（$VAR）"` 中全角 `）` 被当变量名字符 → `VAR）：unbound variable`。一律写 `${VAR}`。
- **统一 diff 补丁行数头必须与实际一致**：`@@ -0,0 +1,N @@` 的 N 要逐行数准，否则 `patch: malformed patch`。
- **`sync-to-builder.sh` 带 `--delete`**：同步后需重跑 `apply-pins.sh`（会把远端 `sources.lock` 覆盖回本地 45 行版）；勿同步到旧目录 `DEST=aos`。
- **严格链探针 ping 必须 `-4`**：IPv6 RA 默认路由 `expires 0sec` 不稳 + AAAA 双栈 ping unreachable。
- **BusyBox `switch_root` 不能切到挂载点下子目录**（`mount --move` EINVAL → kernel panic），须 `mount --bind` 提升为独立挂载点。
- **真机无串口、含 Windows 双系统**：写盘/改启动顺序是高风险授权门，BootOrder/Windows/分区表/ESP 内核不要乱动，保留回退备份。
- **本地 Mac 是 arm64 macOS**：只能产 native Mach-O 诊断二进制；严格链 ELF 必须在 `aos-builder` 编译。
- **Ubuntu 22.04 自带 QEMU 6.2 TCG 不支持 AVX2**：严格链 v3 ELF 会 `Illegal instruction`。用 `build/real-machine/build-qemu72-tcg.sh` 编 QEMU 7.2.0 到 `/glibc-lab/work/qemu-7.2-tcg`（源码来自 TUNA Debian 镜像，ROM 资源取自 `qemu-system-data`+`vgabios` deb）。门禁须 `-cpu max`（暴露 AVX2）、`-nic none`（避开未提取的 iPXE ROM）且保留 `-fw_cfg ... X-Cpuhp-Bugcheck-Override`（本 OVMF 变体缺它不出串口）。
- **HuggingFace 直连限速 + HTTP/2 CANCEL**：改用 `https://hf-mirror.com/...` + `curl --http1.1`。
- **构建机 `/tmp/aos-core-out/aos-core` 可能是旧件**：包 E 发现该路径残留包 D 旧 `aos-core`（sha `d386b35d…`），不含 `cap.grant.*`/`cap.release.*`/`notify.delivery.*` 白名单，直接注入会让 will 账本审计行被拒；注入必须显式传 `CORE_BIN=/tmp/aos-core-out/aos-core`，且重打镜像前先用 `build.sh strict` 重编 `aos-core`（包 E 新件 sha `9f05ce32…`）。
- **`fb_var_screeninfo` 手写偏移别凭记忆**：x86_64 布局 `grayscale@28`、`red@32/36/40`、`green@44/48/52`、`blue@56/60/64`、`fix.line_length@48`（用构建机 `linux/fb.h` + `offsetof` 探针实测）。包 G 曾把 red/green/blue 读成 28/40/52（实为 grayscale/msb_right），efifb 下全 0 → `pack=r|g|b` 只写最低字节 → 整屏蓝单色；`--dump`/状态统计走 RGB24 画布看不出来，只有 QEMU `screendump` 或真机 `/dev/fb0` 才暴露。改偏移必须同步 `fake_var` 单测并新增真实布局 `parse` 断言。
- **QEMU 门禁截图/发键**：`-nographic` 没有 VGA 输出与 HMP；要 `-display none -vga std -monitor unix:$RUN/mon.sock,server=on,wait=off`，`-L` 目录须含 `vgabios-stdvga.bin`。HMP 连接后先读到 `(qemu) ` 再发命令；`sendkey` 组合键用 `-` 分隔（`shift-semicolon` 打出 `:`，不是 `+`）；`screendump <file>` 导出 P6 PPM。`QEMU_G_MSGS=0` 只能标 `DEGRADED`，不得写 PASS。
- **`aos-inference.service` 是 `Type=simple`，`active` 不等于 `LISTEN`**：服务置 active 后还要加载 GGUF 才 `bind 127.0.0.1:4096`，v2 桌面首帧渲染抢 TCG vCPU 会让 `bind` 比单次 `sleep 30` 读数晚约 1s（包 G2 首跑 `127.0.0.1:4096 未 LISTEN` 假 FAIL）。QEMU 门禁里必须轮询 `/proc/net/tcp`（`0100007F:1000` 且状态 `0A`）最多 90s 直至 `LISTEN≥1`；host 侧 `LISTEN_COUNT=1`/`WILDCARD=0` 断言不可放松。
- **包 F 的 QEMU F 段不能用隔离 state-dir**：NL 授权经常驻 `aos-agent-chat`（默认 `/var/lib/aos/goal`），TUI 本地命令若改 `AOS_GOALD_STATE_DIR` 会与 NL 不作用于同一租约账本（`removed=1` 不成立）；F 段统一用默认目录并在末尾另验 `QEMU_F_LEDGER`。
- **dropbear 密钥登录被拒 ≠ 公钥不对**：tar 由非 root 打包会让 `/root/.ssh/authorized_keys` 属主成 uid 1000，dropbear 要求密钥属主为 root 或本人；`flash-tui-rootfs-to-realmachine.sh` 解包后已补 `chown root:root` + `chmod 700/600`（含 `/root`、`/etc/{shadow,passwd,group,gshadow}`），包 E 重刷后实测暴露此坑。
- **写盘脚本内校 root 哈希要 `su_run`**：`flash-tui-rootfs-to-realmachine.sh` 前面刚把 staging 的 `etc/shadow` 改成 `root:root 600`，脚本自身仍以 `aos` 身份直接 `grep '^root:\$6\$'` 会「权限不够」而误判 `root 密码哈希未设置`（staging 已解包 90M、未切换、未设 BootNext，失败安全但白跑一轮）；改用 `su_run grep -q '^root:\$6\$' "$STAGE/etc/shadow"` 后 `FLASH_RC=0`。

---

## 9. 如何确认你拿到的是正确代码

```sh
git rev-parse --abbrev-ref HEAD   # workbuddy/p8-strict-chain-bootstrap-da10b7a7
git rev-parse --short HEAD        # 本分支最新提交（非 04813c4）
test -f PROGRESS-REPORT.md && echo REPORT_OK
test -f build/real-machine/strict-inference/pins.env && echo STRICT_INFERENCE_RECIPE_OK
```

若以上全部 OK，即可从第 7 节第 1 步开始接手开发。

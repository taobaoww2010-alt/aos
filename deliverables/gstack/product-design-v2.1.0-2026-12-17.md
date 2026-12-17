# AOS 产品设计方案 v2.1.0（全新一套）

> 日期：2026-12-17　场景：产品评审员（gstack-product-reviewer）产出，供主理人汇编进 v2.1.0 产品设计与开发计划
> 工作区：`/Users/amyyu12/Documents/aos`　分支：`p8/strict-chain-bootstrap`　VERSION：`2.1.0`
> 角色定位：**这是产品设计（定位/目标/用户/功能矩阵/体验/节奏/取舍），不是研发任务分解、不是 PRD 结构、不是里程碑甘特图。**
> 旧文档 `deliverables/software-company/aos-product-design-plan-2026-12-09.md`（bootc 旧地基 + 1.2→2.0 目标）**只作背景，不沿用其结构或结论**。

---

## 0. 证据口径（先读，全文通用）

| 标记 | 含义 |
|---|---|
| 【一手】 | 官方上游 / 官网原文，附 URL + 访问日期 **2026-12-17** |
| 【仓库事实】 | 本机仓库内可直接核验的文件内容，附路径 |
| 【推断】 | 基于一手/仓库事实的产品判断，**不是**已验证结论或已实现功能 |
| 【未证实】 | 一手资料被 404 / 反爬 / 未实测，明确标注，不写成 PASS |
| 【用户拍板】 | 老道明确决定的硬约束，附日期 |

**状态诚实律**：本方案中所有"地基/严格链/真机/BPF/UEFI/A-B"表述，凡涉及编译产物或运行时，一律不写成已验证。仓库现状是【仓库事实】配方层已改、产物与真机多处于 DEFERRED / UNVERIFIED（见 `deliverables/research/p8-bpf-capability-decision.md` §0、`feature-dev-p8-kickoff-2026-12-17.md`）。**产品设计描述的是目标态，不是既成事实。**

### 本方案的一手依据（访问日期均为 2026-12-17）

- Omarchy 官网首页：<https://omarchy.org/>
- Omarchy Doctrine（十条）：<https://omarchy.org/doctrine/>
- Omarchy AI 手册：<https://omarchy.org/manual/ai/>
- Omarchy 4.6 发布说明（2026-12-02，当前 ISO 4.6.1）：<https://omarchy.org/news/2026/12/omarchy-4-6/>
- Omarchy 中文镜像 4.6：<https://zh.omarchy.org/news/2026/12/omarchy-4-6>
- bootstrappable / stage0-posix：<https://bootstrappable.org/>、<https://github.com/oriansj/stage0-posix>（仓库既有证据，转引自 `aos-baseline-scope-2026-12-09.md`）
- Fedora bootc 官方（驱动属于镜像）：<https://docs.fedoraproject.org/en-US/bootc/>（仓库既有证据）
- Anthropic《Building effective agents》（agent 定义）：<https://www.anthropic.com/engineering/building-effective-agents>（仓库既有证据，转引自 MEMORY.md）

> 说明：以上 Omarchy 四个页面为本次**直接抓取一手**；bootstrappable / bootc / Anthropic 三条沿用仓库既有的一手查证记录（访问日期见对应文档 2026-12-09），本次未重复抓取，标注为转引。

---

## 1. 产品定位（一句话）

**AOS 是一套从 256B 文本种子起、由我们自己逐阶段编译发布的 Linux 系统与持续运行的系统级 agent 主体：它把硬件与网络当作身体、把可塑配置当作意志接口，能在从 x86 到 ESP32 的"不同身体"上保持同一个身份、记忆与意志——一切默认能力皆开源可控，其余能力热插拔。**

拆开这句话对应三层目标（下文 §2 逐一展开）：

- 地基：源码自建 OS + 全链自编译发布（硬约束，最高优先级）。
- 中层：功能矩阵对齐 Omarchy 的" beautiful / fun / agentic / 可塑 "体验，但受地基约束裁剪。
- 顶层：OS 本身是 agent（持续系统级身份），不是装在固定程序里的工具；LLM 只是可换的逻辑单元（CPU）。

**一句话里刻意不包含的东西**（避免定位漂移）：不说"基于 Fedora bootc"、不说"100% 自由固件"、不说"同一镜像刷所有设备"、不说"开箱即干活的工作站"——这些要么是旧地基，要么是物理上不成立，要么与 Omarchy 一手表述不符【一手，见 §6 冲突】。

---

## 2. 三层目标与成功判据

三层是**递进且地基优先**的：不满足下层，上层无意义；上下层冲突时默认保下层（【用户拍板】2026-12-09，MEMORY.md）。每层给可判定判据，不用"体验更好"这类不可测的话。

### 2.1 L1 地基——完全开源可控 + 自主完整编译发布（最高优先级）

**目标**：整机运行代码（含编译器）由我们锁定的上游源码 + 一段可逐字节审计的 256B hex0 文本种子 + 仓库内构建脚本逐阶段自举产出；默认底座零不透明预编译二进制（【仓库事实】`aos-baseline-scope-2026-12-09.md` §1）。

**成功判据（可判定，对齐仓库现有验收门）**：
1. **信任根可审计**：Phase 0 编译出的 hex0 与 256B 种子逐字节一致（untainted 断言）；种子是可打印文本，非不透明二进制。
2. **全链自编译**：hex0 → gcc 15.2.0 静态自举跑通（【仓库事实】README：149 步 / 412 分钟）；内核 6.18.67 由 kernel.org tarball 自编译（已出 bzImage + 22 模块）；glibc pass1/pass2 严格链自举；systemd 255 自编译。**内核用 Linux 主线源码、自己编译，但不发明新内核算法**。
3. **零 C 级项进默认底座**：正式镜像扫描不到宿主预编译编译器 / 发行镜像 / RPM / npm tarball / 闭源 blob；SBOM 分 M/S/C 三段，M 段恰好列出种子与自举源码且哈希一致；固件/闭源件进 C 段并显式认账（【仓库事实】`aos-baseline-scope` §1.1/§1.3）。
4. **可复现**：同一 `sources.lock` + git HEAD 两次构建关键产物哈希一致，差异可解释。
5. **发布可靠**：A/B 槽位 + boot counting，3 次失败自动回落、成功 bless 去 `+N`、active slot hash 不变（P8-T4 门）；UEFI 冷启 3/3 串口含 `AOS_UEFI_PASS_THROUGH=yes`（P8-T3 门）。
6. **口径纯洁**：对外统一表述"软件层全链自编译 + 固件为硬件信任根"，**不写** "100% 自由固件"（【仓库事实】README §边界；coreboot 无华为板支持、libreboot 上限 8 代 Intel）。

> **当前真实状态**：判据 2 的自举/内核/glibc/systemd 已跑通；判据 5 的 A/B 与 UEFI 冷启为 P8 在研、未验收；判据 3/4 的 SBOM 三段与可复现比对为设计目标。BPF 用户态链、EDK2 全链为 D1=B/D3=B 已拍板但【未证实】成本与可行性（见 §9 待拍板）。

### 2.2 L2 中层——功能矩阵对齐 Omarchy（受 L1 裁剪）

**目标**：在地基之上，把 Omarchy 一手表述的" beautiful / fun / agentic / omakase 精选默认 / 可塑机器 / 生态"体验矩阵对齐到 AOS，但**对齐的是机制与体验，不是闭源依赖本身**（关键取舍见 §6）。

**一手基准（【一手】2026-12-17）**：
- 官网标题与定位："**Omarchy - Beautiful, fun & agentic Linux by DHH**"；"**The malleable OS for the age of agents. Vibe your way through every alteration, tweak, or trouble.**"
- "**We can fix everything.**" —— "lightning fast installation, agents that debug all issues, and fantastic defaults that give you a fully functioning system that looks amazing out of the box."
- Omakase："**we pick the tools and tune the details, so you can get straight to work. But this is your computer. You're free to change everything.**"
- "**When you can vibe code whatever app comes to your mind, you should be able to vibe code your operating system.**"
- Doctrine 十条（【一手】<https://omarchy.org/doctrine/>）：Unite the nerds / Hold the line / Have some fun / Beauty is truth / Heritage is duty / Command is service / Welcome the agents / Perfect the computer / Own the machine / You're somebody now。其中 "Welcome the agents" 原文："The age of agents is the most important paradigm shift in computing since the microprocessor... Agents are welcome everywhere."

**四支柱（【仓库事实】MEMORY.md + 可塑层文档）**：Omakase 精选默认 · Agent 一等公民 · 可塑机器（一切皆文本）· 生态（插件/主题）。

**成功判据（可判定）**：
1. **四支柱逐项有落点**，且每个"对齐项"都能归入 §4 三档之一，并标注是否触发 L1 例外（见 §6 冲突矩阵）。
2. **可塑最小闭环（MVP）**：agent 说一句"换成 Tokyo Night" → 全系统即时变色 + 该决策落盘为一条可回滚意志记录（【仓库事实】可塑层文档 §4，选它因链路最短、验证最直观）。判据 = 主题 TOML 一改全系统（终端/栏/通知/壁纸）一致生效 + `will.jsonl` 多一条 generation + 可回滚。
3. **omakase 判据**：装完默认可用（headless 文本 + 网络），但每个默认都是纯文本、可 diff、可回滚、可被 agent 改写；"换主题/换默认 agent/换编辑器"有统一命令族。
4. **fun/beauty 判据**：保留开源许可的主题/壁纸/彩蛋资源并纳入校验；判据是资源可回滚、无 C 级项。（注：fun/beauty 在 L2 优先级低于 L1 和"网络>文本界面"，属器官/生态档，不进首轮验收。）

### 2.3 L3 顶层——OS 即 Agent（持续系统级身份）

**目标**：OS 本身持有持续身份 `AgentSelf`；知识属 OS 且跨模型持久；LLM 只是被按需调用的逻辑单元（CPU），不是控制中心（【用户拍板】2026-12-09，MEMORY.md）。

**一手佐证（【仓库事实】转引 MEMORY.md，Anthropic 原文）**：Anthropic《Building effective agents》原话 "They are typically just LLMs using tools based on environmental feedback in a loop" —— 这类系统"只是一个大模型交互器"；agent 的定义应是 "LLMs dynamically direct their own processes and tool usage"。老道据此判断："大模型只是给 agent 提供了一个逻辑单元……现在的 agent 都是等大模型的反馈"。

**身体-神经-界面模型（【用户拍板】2026-12-09，收束全部讨论）**：底层代码控硬件/网络 = 身体；agent 把软硬件当器官（缺能力就装驱动 = 补器官）；视窗 UI 只是 agent 与人之间的接口，**无窗口也应能跑**。

**成功判据（可判定）**：
1. **知识归属**：四类知识中，陈述性（系统状态）、程序性（skills 怎么改这台机器）、情节记忆（`will.jsonl` 谁在何时因何改了什么）属 OS；世界知识（模型权重）属模型厂商、可替换。判据 = 换 provider/model 后前三类内容**不变**（【仓库事实】可塑层文档 §6.1）。
2. **断电/离线在场**：LLM 这个 CPU 不在线时，agent 身份与知识仍在盘上、重启恢复（比喻：CPU 可换、硬盘不换、进程可从硬盘恢复）。
3. **意志闭环**：agent 提交 `WillPatch` → 网关授权校验 → 原子写 `state.toml` → append `will.jsonl` → 投影更新权威状态 → 广播 `WillChanged`；可 `WillRollback`（【仓库事实】baseline-scope §3.2）。
4. **知识直达优先**：`dispatch()` 从"无条件调 LLM"改为"知识直达优先、按需调模型"——当前实现无条件轮询调用是反模式（【仓库事实】可塑层文档、baseline-scope §4 crate #28）。
5. **补器官咬合地基**："装驱动 = 补器官"不走 bootc 运行时塞文件（可变易碎、镜像不可变），而走 agent 改身体配方（源码）→ 编译链重建 → 新身体天生带新器官，全程可审计可回滚（【仓库事实】MEMORY.md 身体-神经-界面段；bootc 官方 "kernel/bootloader/drivers all part of container image"）。

> **产品判断（【推断】）**：L3 是差异化最强、也最容易被误做成"又一个聊天副驾"的一层。判据 1/2 是它与 Omarchy 的真正分水岭——Omarchy 的 agent 是" Welcome the agents"，把 20+ 商业 agent 请进机器当工具；AOS 的 agent 是"OS 自己是那个持续主体，商业 agent 只是可插拔 CPU"。**这个区别必须在体验与文档里说清楚，否则会被当成 Omarchy 的劣化复制。**

---

## 3. 目标用户画像与场景

用户不是"所有人"。基于老道的愿景与现状，给出主画像与次画像，并明确**当前不服务的对象**（避免定位漂移）。

### 3.1 主画像 U1：开源主权坚定的系统建造者（早期采用者）

- **是谁**：老道本人及同类——不接受"信任别人编译好的二进制"，要能从种子追到自己机器上每一个字节；有一定系统/编译能力，愿意为可控性牺牲开箱便利与硬件覆盖。
- **痛点**：现有发行版（含 Omarchy 依赖的 Arch 底座）默认就是拼装别人的包；想让 agent 真正改系统又要可控可回滚，两地不可得。
- **场景**：在一台受控 x86 机器上，从种子重编整机，headless 起网，用 agent 通过文本界面改配置，每个改动落盘可回滚；换 Wi-Fi 芯片就重新编译身体。
- **对产品一句话期待**："这不是别人给我的系统，是我自己长出来的、还认得我的系统。"

### 3.2 次画像 U2：agent 原教旨开发者

- **是谁**：认同"agent 不该是 LLM 交互器"的开发者；想验证"关掉模型后 agent 还在、换模型记忆不丢"。
- **场景**：切掉云端订阅，用本地开源模型或无模型（知识直达）跑 headless agent；跨手机/ESP32 看同一身份是否延续。
- **对产品一句话期待**："我要的是会活在系统里的 agent，不是一个更漂亮的聊天框。"

### 3.3 机会画像 U3：被 Omarchy 吸引但被闭源依赖劝退的 Linux 桌面用户

- **是谁**：喜欢 omakase/主题/可塑体验，但不接受 Chrome/Fortnite/NVIDIA blob/商业订阅作为默认。
- **场景**：想要 beautiful/fun/agentic 的桌面，但愿意接受" themes/skills/插件框架都有、闭源件按需自装"。
- **对产品一句话期待**："给我 Omarchy 的手感，但别把闭源塞进默认值。"

### 3.4 明确当前不服务（范围护栏）

- **不服务**：只想要"下载即用、全硬件即插即用、游戏/Chrome/Office 全默认"的普通桌面用户——这与 L1 地基冲突，交给 Omarchy 自身（【推断】）。
- **不服务**：需要 NVIDIA 专有驱动、Windows VM 开箱、Secure Boot 免配置的场景——默认底座放弃，见 §6/§8。
- **不承诺**：任意手机/任意 ESP32 都能装（物理事实：手机 bootloader 锁死、SoC 无主线驱动；ESP32 无 MMU、SRAM 320–520KB），见 §7。

---

## 4. 功能矩阵：基础必有 / 热插拔器官 / 生态可选

判据（【用户拍板】2026-12-09）：**基础 = 缺了它 agent 不存在；热插拔 = 装上多一种能力。** "我们只负责给出最基础的架子，其他的需要才是被热插拔装上的。" 视窗合成/驱动/skills/应用一律不进基础。

| 档 | 定义 | 进入默认底座？ | 是否算"全链自编译" |
|---|---|---|---|
| **A 基础必有** | agent 存在的必要条件 | 是 | 必须是（地基判据） |
| **B 热插拔器官** | 装上多一种能力，默认可无 | 否，按需挂载到 IPC 契约 | 尽量是；闭源件须显式登记例外 |
| **C 生态可选** | 第三方/闭源/商业，用户知情自装 | 否，不进默认镜像 | 否，明确不在地基口径内 |

### 4.1 A 档——基础必有（最小可控基座 = agent 的身体骨架）

| 能力 | 载体 / 代码落点 | 状态口径 |
|---|---|---|
| 信任根 | 256B hex0 文本种子 + stage0-posix 自举链 → GCC 15.2.0 | 【仓库事实】P1 已跑通 149 步 |
| 内核身体 | Linux 主线 6.18.67 tarball 自编译 + 最小 Kconfig（`CONFIG_UNIX/NET/INET/EXT4/DEVTMPFS/FW_LOADER`）| 【仓库事实】已出 bzImage+22 模块；不发明新内核 |
| 不可变 rooted 用户态 | glibc pass1/pass2 自举 + systemd 255（init / udev）| 【仓库事实】已编译 |
| 神经物理层 | `aos-ipc` Unix socket NDJSON 契约 + `CONFIG_UNIX=y` | 【仓库事实】进基础（baseline-scope §4 #1）|
| Agent 主体（身份/记忆/意志） | `aos_core`（可移植 C）+ `aos_port` 薄移植层：`AgentSelf` / 账本 / 意志协议 `WillGet/WillPatch/WillSnapshot/WillRollback` | 【推断】P7 在 QA；三平台同一份协议 |
| 落盘记忆 | `state.toml`（意图文档）+ `will.jsonl`（append-only 意志真相源）+ 原子写/快照回滚 | 【仓库事实】设计已定，实现为骨架 |
| 神经—身体接口 | 网络栈（内核 NET/INET/CFG80211/MAC80211）+ 文本界面（`wpa_cli` + headless agent 文本回执）| 【仓库事实】配方层已改，产物 DEFERRED |
| 发布可靠 | A/B 槽位 + systemd-boot boot counting + provenance/SHA256 | 【仓库事实】P8 在研，未验收 |
| 构建/验证链 | `sources.lock` + 逐阶段哈希 + SBOM(M/S/C) + 可复现比对 | 【仓库事实】部分落地 |

> **优先级提示**：当前阶段"网络 > 文本界面 > 图形桌面"（【用户拍板】2026-12-11），A 档里的网络栈与文本界面是阶段重点；图形合成器明确不在 A 档。

### 4.2 B 档——热插拔器官（装上多一种能力）

| 器官 | 对应 Omarchy 支柱 | 触发场景 | 地基口径 |
|---|---|---|---|
| 视窗合成器 `aos-comp` + shell-kit + 顶栏/HUD/面板/菜单/锁屏 | beautiful/fun、界面接口 | 有显示与人机交互需求时 | 自研源码可编译；**只是接口，非 OS 本体** |
| 主题子系统（TOML 语义色板 → 22 模板投影）+ 主题包 | beautiful、可塑 | 换肤 | 纯文本 + 开源资源，纳入校验；借鉴 Omarchy clone 主题过滤做信任边界 |
| skills / AGENTS 知识注入（怎么改这台机器） | agent 一等公民、可塑 | agent 要动手改系统时 | 纯文本，纳入可控源码 |
| 感官扩展：notifyd / capture / clipboard / voiced / starmap | fun、agent 感官 | 需要通知/截屏/语音/知识可视化时 | 自研源码可编译；含已知 bug 需修（baseline-scope §4）|
| 本地模型权重（自由许可者，如 Apache/MIT）+ 推理运行时 | agent 一等公民、本地模型 | 要离线推理时 | 权重非"可编译源码"：只内置自由许可者；推理引擎须源码可编译或显式登记例外 |
| 商业 agent 协议适配层（协议对齐，**不含二进制**）| agent 一等公民 | 用户自带订阅时 | 协议是纯文本/契约，可进器官层；**二进制不进镜像** |
| BPF 单元级加固（`DeviceAllow=/IPAddressDeny=/SocketBind*`）| 非 Omarchy 项，安全加固 | 需要单元级沙箱时 | D1=B 已拍板；内核 Kconfig 两项便宜，用户态 clang/LLVM 链昂贵（12–25 人天）|
| 驱动 / 固件 blob（i915 DMC/GuC、iwlwifi ucode、wl.ko）| 硬件可用性 | 接上具体硬件时 | **闭源硬件信任根例外**：运行时 `/lib/firmware` 热加载、不进内核镜像、SBOM C 段登记；地基判据是"缺它 agent 仍存在" |
| 完整用户态网络工具（iproute2 / e2fsprogs / NetworkManager / wpa_supplicant）| 神经完善 | 需要完整联网配置时 | 源码可编译 |

> **"补器官 = 重新长身体"的特殊说明**：本模型的驱动不是运行时塞文件，而是 agent 改身体配方（源码）→ 编译链重建 → 新身体天生带新器官。这比 Omarchy 的可变配置更彻底、更可审计（【仓库事实】MEMORY.md）。固件 blob 是物理例外，走热加载 + 显式认账。

### 4.3 C 档——生态可选（默认镜像不含，用户知情自装）

| 生态项 | 一手依据（【一手】2026-12-17） | 为何不进默认底座 |
|---|---|---|
| 20+ 商业 CLI agent（Claude Code / Codex / Grok / Cursor / Copilot / Devin / Kimi / Qwen / Grok Build…）| AI 手册列出 claude/codex/opencode/agy/amp/copilot/cursor-agent/devin/dsh/grok/hermes/kimi/mcode/muse/ori/qwen 等；"Pick your favorite, sign in" | 闭源商业订阅，二进制与遥测不可源码审计；协议对齐、二进制不进镜像 |
| 云模型订阅（Claude/Codex/Grok/Gemini/Muse/Cursor/Copilot；Fireworks/OpenRouter/DeepSeek 按量）| AI 手册 agents panel 三种起步方式 | 商业服务，L1 口径外 |
| Chrome / Netflix DRM / 商业浏览器 | 4.6："Google Chrome is the new default browser… Netflix and other DRM video finally play" | 闭源浏览器 + DRM；默认底座用开源替代或不做 |
| Steam / Proton / Fortnite / Epic / RetroArch / 游戏 | 4.6："Fortnite is now compatible with Omarchy… Epic's native Linux launcher, which sets up Proton" | 商业游戏平台 + 闭源反作弊；flatpak 沙箱按需装 |
| Windows VM | 官网 manual/windows-vm；需 Windows 客户机授权 | 闭源客户机镜像；支持 Linux 客户机，Windows 用户自带介质 |
| NVIDIA 专有驱动（prebuilt driver modules / Dynamic Boost）| 4.6："NVIDIA machines… use prebuilt driver modules… NVIDIA laptops get Dynamic Boost" | 闭源内核模块，与"完整编译"直接矛盾；默认只支持 AMD/Intel 开源栈 |
| Tailscale/tailnet 网络模型共享、Dropbox 等在线服务 | 4.6 "Share a model over Tailscale"；Folio 集成 Dropbox | 商业控制面服务，可选 |
| 中国版服务绑定（Bilibili/Weibo/Qwen/DeepSeek/Amap/DingTalk）| 4.6 China edition："Binds Bilibili, Weibo, Qwen, DeepSeek, and Amap…" | 外部商业服务集成；地区化可选，不进地基 |
| 带使用限制的本地模型权重 | 4.6 模型目录含 Inkling 2 Mini / Qwen3.8 / DeepSeek V4.1 / GLM-5.3 等 | 权重许可参差；只内置自由许可者，其余用户自带 |

> **矩阵使用规则**：任何功能若要进 A/B 档，必须先过 §6 冲突矩阵；触发 L1 例外的只能落 C 档或按例外流程登记（SBOM C 段 + 用户知情）。这是把"地基优先"从口号变成可执行门禁的关键。

---

## 5. OS-as-Agent 核心体验

### 5.1 第一体验切片（MVP，决定产品是否成立）

**"一句话改系统，且可回滚"**：agent 说"换成 Tokyo Night" → 全系统即时变色（终端/栏/通知/壁纸）→ `will.jsonl` 多一条 `generation` 记录（actor + reason）→ 一句"撤销"回到上一代。

为什么是它：链路最短（AOS 已有主题广播与即时换色链）、验证最直观、同时证明 L2（可塑）与 L3（意志落盘 + 回滚）。这是四支柱里"配置即意志接口"的最小实证。

### 5.2 体验三态（对应身体-神经-界面模型）

| 态 | 用户在做什么 | 系统在做什么 | 可见信号 |
|---|---|---|---|
| **有界面** | 在文本终端或图形 shell 里说一句"换主题/装驱动/查网络" | agent 主体经意志网关改文本配置 → 投影 → 广播；界面订阅 `WillChanged` 热重载 | 状态变化 + 一条意志回执 `WillApplied` |
| **无界面（headless）** | SSH / 串口 / Unix socket 下发意图 | 身体与意志照常运行，`aos_core` 不依赖任何 UI crate | 文本回执 + 账本 generation |
| **模型离线** | 断网 / 关掉模型 | 知识直达优先，agent 身份/记忆/意志在盘上，重启恢复 | 跨 provider/model 内容不变 |

### 5.3 "补器官"体验（AOS 独有，Omarchy 没有）

**场景**：用户接一块新 Wi-Fi 芯片 → agent 识别硬件 → 改身体配方（内核 Kconfig + 驱动源码）→ 严格链重建 → 重启后新身体天生带新器官 → 账本记一条能力变化，可回滚到旧配方。

**体验判据**：全程源码可审计、可回滚；不出现"运行时往 `/usr` 塞一个 .ko"的 bootc 式可变操作（【仓库事实】bootc 官方驱动属于镜像）。

### 5.4 知识归属体验（L3 分水岭）

用户换掉本地模型（Inkling → Qwen）后："这台机器是什么样"（主题/拓扑/已装技能）、"怎么改这台机器"（skills）、"发生过什么"（will.jsonl）**内容不变**——因为它们是 OS 的硬盘，不是模型的权重。判据见 §2.3。

---

## 6. 目标内在冲突：完全开源可控 ⊥ Omarchy 功能矩阵（必须交老道拍板）

**这是本方案最重要的一节，不盲目附和"全对齐"。** 老道的目标里存在一个真实张力：

- 中层要求"功能矩阵全对齐 Omarchy"；
- 而 Omarchy 的一手现状大量依赖闭源/商业/二进制件（【一手】官网 + AI 手册 + 4.6，2026-12-17）；
- AOS 的 L1 要求"完全开源可控 + 自主完整编译发布"。

**三者不可能同时 100% 满足。** 默认按地基优先处理；以下逐条列取舍，标出需老道拍板的项。

### 6.1 冲突矩阵（一手证据 + 取舍建议）

| Omarchy 项 | 一手证据（2026-12-17） | 与 L1 冲突点 | 取舍建议（默认地基优先） | 需拍板？ |
|---|---|---|---|---|
| 20+ 商业 CLI agent | AI 手册：claude/codex/grok/cursor/copilot/devin/kimi/qwen/ori… "sign in to a subscription" | 闭源订阅、二进制/遥测不可审计 | **协议对齐、二进制不进镜像**；落 C 档，用户自带订阅 | 否（已有默认）|
| 云模型订阅 + 按量 provider | AI 手册 agents panel 三类起步 | 商业服务、密钥/遥测 | C 档；默认用自由许可本地模型或无模型（知识直达）| 否 |
| 本地模型权重 | 4.6：Inkling 2 Mini / Qwen3.8 / DeepSeek V4.1 / GLM-5.3 | 权重非"可编译源码"、许可参差 | **只内置自由许可权重**；其余用户自带；推理引擎源码可编译或登记例外 | **是**：权重许可白名单口径 |
| Chrome + Netflix DRM | 4.6："Google Chrome is the new default browser… DRM video finally play" | 闭源浏览器 + DRM | 默认开源浏览器或不做；Chrome 进 C 档 | 否 |
| Steam / Proton / Fortnite / Epic | 4.6："Fortnite… Epic's native Linux launcher… sets up Proton"；反作弊 | 商业平台 + 闭源反作弊 | flatpak 沙箱按需装；C 档 | 否 |
| Windows VM | 官网双系统/VM 手册 | 闭源客户机授权 | 默认支持 Linux 客户机；Windows 自带介质 | 否 |
| NVIDIA 专有驱动 | 4.6："prebuilt driver modules… Dynamic Boost" | 闭源内核模块与"完整编译"矛盾 | **地基默认放弃**，只支持 AMD/Intel 开源栈；用户知情自装 | 否（已有默认）|
| Tailscale/tailnet / Dropbox | 4.6 网络模型共享、Folio 集成 | 商业控制面服务 | C 档，可选 | 否 |
| 中国版商业服务 | 4.6 China edition 绑定 Bilibili/Weibo/DingTalk | 外部商业服务 | 地区化可选，不进地基 | 否 |
| **固件 blob（AOS 自身）** | i915 DMC/GuC、iwlwifi ucode、wl.ko（baseline-scope） | 闭源硬件信任根 | 运行时热加载 + SBOM C 段登记；MateBook E 内屏默认底座可能点不亮（老道已接受，地基优先）| **是**：真机窗口是否允许 AX211 blob（P8 D4）|

### 6.2 三个必须交老道拍板的决策（产品侧视角）

这些决策技术上可行但改变"完全开源可控"的口径边界，产品侧默认给出地基优先建议，**不替老道决定**：

1. **P8 D1=B（systemd BPF 用户态链）**：已拍板要上 `bpf-framework` 换单元级沙箱；真实成本是新增 Python+CMake+LLVM 两棵大树（12–25 人天，链中链），换来的是**非地基**的加固能力。产品建议：先做阶段 1 PoC（GCC 15.2.0 编带 BPF 后端 clang）验证自举闭环，过关再全推；若老道重新审视，D1=A（只开内核两项）对地基更轻。
2. **P8 D3=B（EDK2 全链自举固件）**：已拍板拒绝"外部 OVMF + provenance"过渡；真实成本 12–18 人天（CPython/NASM/ACPICA/EDK2+14 submodule）。产品判断：D3=B 口径更纯（固件首次成为可复现严格链产物），但应先做 S2 spike（严格链自编 CPython+iasl），失败如实上报成本上修，不得默默降级 D3=A（口径欺骗）。
3. **固件 blob 进真机镜像（P8 D4）**：AX211 iwlwifi ucode 非严格链产物。产品建议：窗口前保持"不允许（只用有线/USB WiFi）"；若允许必须显式记 provenance 例外，不能默认塞进镜像。

> **其余 DEFAULT 项（无需再拍板，按地基优先执行）**：商业 agent 二进制不进镜像、Chrome/Fortnite/NVIDIA/Windows VM 进 C 档、本地模型权重只收自由许可、主题/资源纳入校验。这些是 §4 矩阵的自然结论。

### 6.3 冲突处理总原则（写进产品宪法）

**"对齐机制与体验，不对齐闭源依赖；地基默认优先，例外必须显式。"** 任何 §4 里从 C 档升到 A/B 档的申请，都必须给出开源替代路径或老道的显式例外签批（SBOM C 段 + provenance），否则拒绝。这条原则让"功能全对齐"与"完全开源可控"从矛盾变成**有门禁的取舍流程**。

---

## 7. 多终端体验差异：同一主体，不同身体

**硬约束（【用户拍板】2026-12-14）**："任何终端都能安装，不管是计算机还是智能手机，包括 esp32。" 已拍板解释为"**同一主体，不同身体**"：核心（身份/记忆账本/意志协议）用可移植 C + 薄移植层 `aos_port`；x86/ARM64 跑 Linux 全量；ESP32 跑 FreeRTOS/裸机最小身体。**不是同一份镜像刷所有设备。**

**物理事实（不可争辩，产品不做超越）**：ESP32 无 MMU（仅 MPU）、SRAM 320–520KB、Flash 4–8MB，跑 systemd/Linux/glibc 是错的；手机 bootloader 普遍锁死、SoC 外设无主线驱动，只能覆盖少数可解锁机型；x86-64+UEFI 是唯一已跑通地基。

| 维度 | T1 x86-64（参考身体，已跑通） | T2 ARM64 手机（实验性） | T3 ESP32（最小身体） |
|---|---|---|---|
| 内核/系统 | Linux 6.18.67 全量 + glibc + systemd | Linux 全量（潜在；驱动/解锁受限）| FreeRTOS-Kernel 或裸机；**无 Linux/glibc/systemd** |
| 主体 | `aos_core`（可移植 C）+ `aos_port/linux_port` | 同 T1（同协议）| 同源码 `aos_core` + `freertos_port` + mock port |
| 记忆账本 | `state.toml` + `will.jsonl`（fsync 强持久）| 同 T1 | NOR flash 环形账本 + CRC，断电恢复，无 RTC 降级标记；**弱持久须显式可见** |
| 能力集 | 全量：网络/文本/GUI 可选/skills/本地模型 | 受限于驱动与解锁 | 最小：UART 行协议 + RNG + Timer；**Wi-Fi/BT 是闭源 `.a` 二进制栈，不进全链自编译口径** |
| 网络神经 | 内核栈 + wpa_supplicant + networkd | 同 T1（若驱动可用）| 无 Wi-Fi（ESP-IDF Wi-Fi 是预编译 `.a`；QEMU fork 明确 ❌ Wi-Fi）；靠 UART/未来以太网 |
| 图形界面 | 合成器可选层 | 可选层 | 无 |
| 验证 | QEMU 3/3 + A/B + UEFI 冷启门 | 未证实 | QEMU `-machine esp32c3` 跑 `proto_v1.txt` 协议向量；真板需授权 |
| 预算级别 | 人月级（地基主体）| 实验性，不承诺 | 单独立项 T-ESP，约 5–9 人天（【仓库事实】esp32-strict-toolchain-feasibility）|

**跨身体统一判据（产品验收核心）**：同一份 `aos_core.c` 在 x86-64 与 RV32 上跑**同一套协议向量**；ESP32→Linux 账本 export/import 后 generation 与 hash 链连续。做不到这一点，"同一主体不同身体"就只是 PPT。

**产品判断（【推断】）**：
- T1 是当前唯一的全量目标，资源优先给它把地基与网络打通。
- T3 建议选 **ESP32-C3（RV32IMC）**：主线 GCC/binutils 支持、无需 Xtensa overlay（Xtensa overlay 源于商业 EDA 工具、许可不透明，过不了地基门槛），Espressif QEMU fork 有 machine model（【仓库事实】esp32 可行性研究）。
- T2 手机是长期愿景，**不承诺近期可装**；对外表述用"可在具备解锁与主线驱动条件的 ARM64 设备上运行"，不说"任何手机都能刷"。

**必须否掉的口径**：ESP32 上跑 systemd、手机刷同一镜像、任何设备装同一份二进制、`gcc --target=` 就能编 ESP32（configure 期属性，错误前提）。

---

## 8. 版本节奏（按阶段对齐，不拍脑袋定日期）

节奏单位用**阶段 + 出口判据**，不用日历日期（数据集里无可靠排期，且成本核算为【推断】待 spike 校准）。版本号建议沿用 2.x 语义，主理人可调整。

| 阶段 | 主题 | 出口判据（全绿才进下一阶段） | 建议版本 |
|---|---|---|---|
| **S0 地基收口** | 全链自编译 + 发布可靠 | 自举/内核/glibc/systemd 全链可复现；SBOM M/S/C 三段 + hex0 哈希一致；A/B 3 次失败回落 + UEFI 冷启 3/3（QEMU 门）；P7 QA PASS；D1/D3 两个低成本 spike 完成 + 全链投入决策门已拍板 | 2.1.0（当前）|
| **S1 神经优先** | 网络 > 文本界面 | 严格链 wpa_supplicant + networkd 在 QEMU 3/3；`wpa_cli status=COMPLETED`、`networkctl` 拿地址、headless agent 经 Unix socket 文本回执；**不做 GUI 视觉回归** | 2.2 |
| **S2 可塑最小闭环** | 配置即意志接口 | MVP"一句话换主题 + 落盘可回滚"通过；换模型知识不变；关模型身份/记忆在场 | 2.3 |
| **S3 器官热插拔** | 主题/skills/插件框架 + 图形可选层 | 主题一改全系统生效；clone 主题代码过滤信任门；合成器作为可选层可 headless 裁掉 | 2.4 |
| **S4 身体扩张** | 多终端 + 生态 | T-ESP 三平台同向量 + 账本迁移 PASS；T2 ARM64 在可解锁机型验证；C 档生态（商业 agent 协议适配、自由许可本地模型）按需接入 | 3.0（形态跃迁）|
| **公开发布门** | 条件 Go | 地基判据全绿 + 真机静态门 G1–G8 PASS + 4 项授权签批 + H5 LGPL 合规 + SBOM C 段口径清楚 | 待定 |

**节奏原则**：
- **网络优先不可让位**：S1 未完成前不投入 GUI 视觉回归（【用户拍板】2026-12-11）。
- **spike 先行**：D1=B/D3=B 的大成本投入前先做两个低成本 PoC（GCC 编 clang；严格链编 CPython/iasl），过关再全推（【仓库事实】kickoff）。
- **地基线不挂器官档**：D1=B BPF 用户态链与 D3=B EDK2 全链是**地基纯度**工作（让固件/沙箱成为可复现严格链产物），不是 UI 器官——其低成本 spike 归 S0(2.1.0)，全链铺开为 S0 地基线的**条件性延展**、由 §6.2 决策门控制，**不挂 S3 器官档**。同理，A/B 回滚的 QEMU 门（3 次失败回落）属 S0；只有**真机写入/改启动顺序**才属"公开发布门"（授权签批）。
- **阶段而非日期**：不写"Q1 完成"，只写"出口判据全绿才进下一阶段"，避免用乐观排期假装确定。
- **成本口径诚实**：D1（12–25 人天）与 D3（12–18 人天）共享 Python/OpenSSL，合并成本低于相加，不给误导性总数。

---

## 9. 范围冻结与明确不做清单

### 9.1 本版（2.1.0 / S0–S1）范围冻结

**冻在里面（只做这些）**：
1. 地基收口：可复现构建、SBOM 三段、A/B 回滚、UEFI 冷启、P7 QA PASS。
2. 神经优先：严格链网络四层（内核栈 → 驱动/固件 → 用户态守护 → 文本界面）打通；`wpa_cli` 作为文本界面。
3. D1/D3 的**低成本 spike**（PoC），不铺开全量投入。
4. 配置层 MVP 的设计与最小实现（一句话换主题 + 意志落盘回滚），若资源允许。

**冻在外面（本版明确不做）**：
- 图形桌面视觉回归、Wayland 合成器打磨（优先级最低）。
- 任何 C 档生态项的默认集成。
- 真机写盘/改启动顺序/关 Secure Boot/装 AX211 blob——授权未签批不开窗口。
- 手机/ESP32 真机烧录（T-ESP 排在 P8 后或并行，不插队）。
- BPF 用户态全链、EDK2 全链铺开（先 spike）。

### 9.2 明确不做清单（产品宪法级，长期）

1. **不做 bootc/ostree 地基**：任何接在 Fedora bootc / ostree / efibootmgr 旧地基上的实现都是无用功（【用户拍板】2026-12-10）；`os/Containerfile`、`build/build-root-image.sh` 的 bootc 底座是历史残留。
2. **不发明新内核**：内核用 Linux 主线 6.18.67 自己编译，不重写内核算法。
3. **不宣称 100% 自由固件**：固件物理闭源是硬件信任根，统一表述"软件层全链自编译 + 固件为硬件信任根"。
4. **不做"同一镜像刷所有设备"**：三平台同一主体、不同身体。
5. **不把不可控二进制写进默认底座**：商业 agent 二进制、Chrome/Fortnite/NVIDIA/Windows VM、闭源权重一律 C 档；例外必须 SBOM C 段 + provenance + 老道签批。
6. **不重试 kexec**：历史判定死路，真机相关提案一律停。
7. **不把 agent 做成 LLM 交互器**：知识直达优先，LLM 是按需调用的逻辑单元。
8. **不写未验证为 PASS**：配方 ≠ 产物；spike 未过不升级口径；真机门未全绿不开窗口。

---

## 10. 待老道拍板问题（汇总，按紧急度）

| # | 决策 | 选项 | 产品侧默认建议 | 紧急度 |
|---|---|---|---|---|
| 1 | D1=B 全量投入前是否接受新增 Python+CMake+LLVM 两棵大树 | A 退回只开内核两项 / B 先做 clang PoC 再定 / C 直接全推 | **B**：先 PoC（2–4 人天），过关再全推；换来的只是非地基加固 | P0（开工前）|
| 2 | D3=B 全链自举固件是否接受 12–18 人天 + 先做 S2 spike | A 保留外部 OVMF 过渡 / B 全链自举 + spike | **B**：口径更纯；spike 失败如实上报成本，不默默降级 | P0 |
| 3 | AX211 iwlwifi blob 是否进真机镜像（D4）| A 允许 + provenance 例外 / B 不允许，只用有线/USB WiFi | **B**（窗口前）；允许必须显式例外 | P0（真机窗口前）|
| 4 | 本地模型权重许可白名单口径 | A 只收 OSI/自由许可权重 / B 允许带使用限制的权重进默认 | **A**：只内置自由许可，其余用户自带 | P1 |
| 5 | "功能矩阵全对齐"的验收定义 | A 机制/体验对齐 + C 档按需（地基优先）/ B 逐项含闭源依赖 | **A**：§6.3 总原则写进产品宪法 | P1 |
| 6 | 256B hex0 文本种子是否满足"零预编译二进制"的严格定义 | A 接受文本种子 / B 连文本种子也不留 | **A**：可打印可逐字节审计；B 会导致自举链无法启动（baseline-scope §7 唯一待确认）| P1 |
| 7 | T2 手机身体对外口径 | A "任何手机可装" / B "具备解锁与主线驱动的 ARM64 设备可运行" | **B**：物理事实，不承诺任意机型 | P2 |

---

## 11. 产品评审员结论（一句话给主理人）

**定位清晰、三层递进自洽，但成败系于两条：一是 §6 的冲突门禁能否执行（地基优先不能停在口号），二是 §5 的 L3 能否做成"OS 自己是持续主体"而非"又一个聊天副驾"——后者才是 AOS 相对 Omarchy 的真正差异化。** 建议主理人汇编时把 §6.2 三个拍板项和 §10 决策表原样呈给老道，不要在未拍板前把 D1/D3/blob 写成已定或已验证。

---

### 附：本方案引用的一手/仓库资料索引

- 【一手，2026-12-17】Omarchy 官网 <https://omarchy.org/>、Doctrine <https://omarchy.org/doctrine/>、AI 手册 <https://omarchy.org/manual/ai/>、4.6 发布说明 <https://omarchy.org/news/2026/12/omarchy-4-6/>
- 【仓库事实】`README.md`；`.workbuddy-ai/memory/MEMORY.md`
- 【仓库事实】`deliverables/research/p8-plan-2026-12-16.md`、`p8-bpf-capability-decision.md`、`p8-d1-bootstrap-preflight-2026-12-17.md`、`p8-d3-edk2-bootstrap-preflight-2026-12-17.md`、`esp32-strict-toolchain-feasibility-2026-12-16.md`
- 【仓库事实】`deliverables/gstack/omarchy-implementation-research-2026-12-04.md`、`feature-dev-p8-kickoff-2026-12-17.md`
- 【仓库事实】`deliverables/software-company/aos-baseline-scope-2026-12-09.md`、`aos-malleable-layer-deep-dive-2026-12-09.md`（旧 `aos-product-design-plan-2026-12-09.md` 仅作背景，未沿用结构/结论）

（完）

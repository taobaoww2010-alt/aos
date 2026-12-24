# AOS 架构设计文档

> 版本：v1.0 · 日期：2026-12-24 · 适用分支：`workbuddy/p8-strict-chain-bootstrap-da10b7a7`
> 本文把 2026-12-24 的产品定位澄清与「人」的模型，整理成一张完整的架构蓝图：**定位 → 设计公理 → 分层架构 → 数据与流程 → 授权与安全 → 当前实现对照 → 下一阶段**。
> 工程进度与证据以 [`PROGRESS-REPORT.md`](../PROGRESS-REPORT.md) 为准；单包规格见 `deliverables/software-company/`；本文 §1 的定位表述为最新口径（`docs/VISION.md` 中旧表述待同步）。

---

## 1. 定位

### 1.1 一句话定义

**AOS 是一个以开源可控的 Linux 为基座、把「使用操作系统」与「使用 AI 能力」重新融合在一起的操作系统；用户装完系统，机器天生就带 AI。**

用户只需说出想要的结果，系统内的 AI 直接调动操作系统自带的联网、计算、存储、文件、显示、播放等基础能力把事情办完，再把结果以最合适的形态（文字、网页摘要、图片、视频、语音……）呈现出来，并围绕结果继续交互。对用户而言，底层是 Windows、Mac 还是 Linux 无关紧要——用户只关心「我要的东西拿到了」。

### 1.2 不是哪两条路线

| 形态 | 特征 | 是否 AOS |
|---|---|---|
| 外挂式 | 在操作系统上装一个 Agent 应用 / 聊天窗口，用户进入应用的工作流交互，Agent 借系统里已有的第三方软件（浏览器、文件管理器）干活 | 否 |
| 替换式 | 把操作系统本身改造成一个「Agent 版本」，强调系统即主体 | 否 |
| **融合式（AOS）** | 开源可控的 Linux 作骨架，AI 原生内建为系统器官与交互方式，装完即带 AI | **是** |

### 1.3 三条用户体验承诺

1. **装完即得**：不需要另装 AI 软件、注册账号、配 API Key，也不以联网为前提；本地推理、记忆、目标、能力随系统启动就位。联网或接更强模型是增强，不是前提。
2. **提结果，不谈 App 和平台**：用户说「帮我查一下某个东西」，系统负责联网查、读懂、把「这是什么、讲了什么」讲清楚；是一张图片就直接展示出来；是一个视频就打开播放给你看。不要求用户知道用什么软件、走什么流程、在什么平台。
3. **结果围着人转**：呈现之后继续围绕这个结果交互（追问、操作、收藏、再加工），而不是把人丢回一个应用里重新开始。

---

## 2. 设计公理

| # | 公理 | 含义 | 对应目标 |
|---|---|---|---|
| A1 | **基座优先** | Linux 在内核与系统层是开源的，我们选它作核心是因为看得见源码、能持续完善、能自主完整编译发布；基础能力必须完全开源可控 | G1 |
| A2 | **「人」的模型** | 操作系统是骨架与身体；AI 是内建的感官、记忆、成长机制与可更换的大脑（详见 §3） | G2/G3/G4/G5 |
| A3 | **结果导向** | 用户提结果，系统用自带的原语能力把事情办完并以合适形态呈现；不依赖第三方 App 作为前置条件 | G5 |
| A4 | **底蕴独立于大脑** | 大模型是大脑（处理速度与能力上限），可换可停；记忆、知识、经验、技能、目标属于系统自己，换大脑不失忆、断网停机仍能做已会的事 | G2/G3 |
| A5 | **授权与可审计** | 一切目标、授权、触发、投递、配方变更都落在可审计、可回滚的账本里，行动限于用户授权范围 | G8 |
| A6 | **最小骨架 + 热插拔能力** | 判据只有一句：缺了它，「人」是否还存在？基础从严，其余做成可发现、可授权、可释放的能力 | G6 |
| A7 | **同一主体、不同身体** | 核心可移植，薄移植层适配不同硬件：x86 全量身体、ESP32/RV32 最小身体 | G7 |
| A8 | **证据铁律** | 配方 ≠ 产物 ≠ 运行时；CI 绿 ≠ 严格链绿 ≠ 真机绿；每一步落证据并 SHA 自校 | G1 |

---

## 3. 「人」的模型：AOS 的总体隐喻

把操作系统想象成一个人：先有骨架和器官，再有可更换的大脑；人之所以是人，靠的是骨架、感官、记忆和自己在成长中积累的底蕴。

| 人的部分 | 在 AOS 中对应 | 当前落点（§5 详述） |
|---|---|---|
| 骨架与身体 | 操作系统本体：内核、驱动、文件系统、网络、显示、输入、电源 | 自编 Linux 6.18.67 + systemd 255 + glibc + 自建 rootfs |
| 感官与表达 | 听说读写、看、获取信息：键盘/语音、显示/扬声、文件、网页、图片、视频、传感器 | 键盘 + 文本/图形显示 + 温湿度遥测已建；网页读取、图片、视频、语音、中文显示待建（§11） |
| 记忆与存储 | 持久层：当前状态、账本、规则、授权、经验 | `/var/lib/aos` 持久目录，p7 跨重启保留 |
| 知识与成长 | 经验 → 技能草稿 → 批准/失效 → 修正；长期目标自主执行 | `aos-distill` + `aos-goald` + `aos-recipe` |
| 大脑 | 可插拔的推理单元：推理引擎 + 模型 | `aos-strict-inference`（本机 4096，默认 SmolLM2-360M，可换可停） |
| 底蕴 | 属于它自己的记忆 + 知识 + 经验 + 技能 + 能力 + 目标 | 账本 / 规则 / 经验 / 技能骨架已就位，内容与量待积累 |

四条推论（架构判据）：

1. **操作系统是骨架，必须先立住**——自建全链、完全可控是地基（A1）。
2. **大脑只决定「想得多快多聪明」**——现在装的是「小学的大脑」（360M 本地模型），未来换「博士的大脑」（更强模型），换的只是处理速度和能力上限；换掉大脑它仍记得自己是谁、会什么、做过什么。
3. **成长像孩子**——在真实做事中获取信息 → 理解 → 实践 → 验证 → 沉淀为经验与技能 → 环境变了会修正；第一次要琢磨，第二次直接会。
4. **不能依赖大脑**——能力、记忆、规则沉淀在系统自己身上，不写进某个模型的提示词里；更强模型让它如虎添翼，而不是替代它的底蕴。

---

## 4. 总体分层架构

```
┌──────────────────────────────────────────────────────────────────────┐
│ L5 交互与呈现面   aos-desktop（6 视图）· aos-tui（回退）· 自然语言入口   │
│                  目标：网页 / 图片 / 视频 / 语音 多模态呈现             │
├──────────────────────────────────────────────────────────────────────┤
│ L4 系统内建 AI 服务（开机常驻）                                        │
│   aos-core（IPC·账本·回滚）  aos-agent-runtime（路由·对话）             │
│   aos-goald（目标·传感器）    aos-caps（能力·租约·授权）                │
│   aos-notify-d（出箱投递）    aos-distill（经验·技能）                  │
│   aos-recipe（配方事务）      aos-body（身体遥测桥）                    │
├──────────────────────────────────────────────────────────────────────┤
│ L3 推理器官（可插拔大脑）  aos-strict-inference :127.0.0.1:4096         │
│                            + 模型 /aos/models + manifest 自校          │
├──────────────────────────────────────────────────────────────────────┤
│ L2 系统基座  Linux 6.18.67 · systemd 255 · glibc · networkd/wpa ·      │
│              dropbear · fbdev/evdev · p7 rootfs（自建）                │
├──────────────────────────────────────────────────────────────────────┤
│ L1 构建与发布地基  hex0 种子 → gcc → glibc → systemd → kernel → 镜像    │
│                    写盘门卫 · 双清单 · BootNext 一次性 · 回退备份       │
└──────────────────────────────────────────────────────────────────────┘
       横切：状态与账本（§6）· 能力与授权（§8）· 证据与门禁（§12）
```

---

## 5. 各层设计

### 5.1 L1 构建与发布地基（G1）

- **信任根**：256 字节 hex0 可打印文本种子 → live-bootstrap → gcc 15.2.0 静态自举（149 步）→ glibc pass1/pass2 → meson/ninja → systemd 255 → Linux 6.18.67 内核 → 系统服务与 Agent → rootfs 镜像。**不拼装他人预编译二进制**。
- **产物链**：源码 → 配方 → 产物（严格链 ELF / rootfs tar）→ 运行时（真机 p7 rootfs）。严格链 ELF 统一在构建机 `aos-builder` 用 GCC 15.2.0 + sysroot 编译。
- **镜像与清单**：rootfs tar 随包重打，双清单自校：rootfs 路径清单 **40 项** + 严格链 4 项；tar SHA 写进写盘脚本门卫。
- **写盘与回退**：`flash-tui-rootfs-to-realmachine.sh` 是高风险授权门，要求旧栈在线（`BootCurrent=0004`）、空间门卫、tar/模型 SHA 校验、解包后属主修正（`/root`、`/root/.ssh`、`/etc/{shadow,passwd,group,gshadow}`）、原子切换 rootfs、只设一次性 `BootNext=0002`（不动 BootOrder/Windows/ESP 内核）、保留上一份 rootfs 备份目录可回滚。
- **受控演进**：`aos-recipe` 把「改配方 → 生效 → 验证 → 失败回滚」做成事务（§5.4.7）；完整的内核级自举重构仍是长期方向。
- **固件边界**：Intel AX211 Wi-Fi 固件的 4 件 ucode/pnvm 为用户明确授权的有限例外（`AOS_D4_FIRMWARE_EXCEPTION.txt`）；其余固件为硬件信任根，不宣称 100% 自由固件。

### 5.2 L2 系统基座

- **启动链路**：UEFI → systemd-boot（BLS：`root=/dev/nvme0n1p7 aosroot=aos-strict-rootfs`）→ 自编 `bzImage.efi` + `initrd-v3.cpio` → p7 上的自建 rootfs → systemd。
- **启用单元**（`multi-user.target.wants` / `timers.target.wants`）：`aos-core`、`aos-agent-runtime`、`aos-inference`、`aos-goald`、`aos-distill.service` + `aos-distill.timer`、`aos-body`、`aos-notify-d`、`aos-desktop@tty1`（`aos-tui@tty1` 保留未 enable 作回退）、`dropbear`、`wpa_supplicant@wlp0s20f3`、`systemd-networkd(.socket)`、`aos-resolvconf(.service/.path)`、`aos-bootmark`、`aos-l3-*` 等基础单元。
- **网络**：内核网络栈 + iwlwifi + `systemd-networkd`（`25-wlan.network`）+ `wpa_supplicant@wlp0s20f3`（`70-aos-wifi.rules` 自动拉起）+ `aos-net-probe.sh` 探针（等 DHCP 后刷新 resolv.conf、`ping -4`）；`/etc/nsswitch.conf` 的 `hosts: files dns`。
- **SSH**：严格链自编 `dropbear`（`:22`，`-F -R`，ED25519 主机密钥首连生成；`/root/.ssh/authorized_keys` 属主必须 root）。
- **显示与输入**：efifb（自编 fbcon 内核）→ `aos-desktop` 直写 `/dev/fb0`（32bpp、RGB 位域 fail-closed）、`/dev/tty1` 切 `KD_GRAPHICS`、`evdev` 键盘独占抓取；内核 printk 降级到 3 避免刷屏。
- **持久目录**：p7 上 `/var/lib/aos`（`StateDirectory=aos`），跨重启保留。

### 5.3 L3 推理器官（可插拔大脑）

- **引擎**：`aos-strict-inference`，严格链自编单 C++ 二进制（pinned llama.cpp），只依赖 glibc，无宿主依赖。
- **接口**：仅听 `127.0.0.1:4096`，OpenAI/OpenCode 兼容 HTTP + SSE；`aos-agent-runtime` 默认 `AOS_OPENCODE_URL=http://127.0.0.1:4096`。
- **模型**：默认 `SmolLM2-360M-Instruct-Q3_K_M`（360M，质量门筛出的默认档；135M 作 fallback 但质量门未过），单份落 `/aos/models`，`/etc/aos/inference/model-manifest.json` 自校。
- **运行**：`aos-inference.service` 开机拉起，`AOS_MODEL_THREADS=8`、`AOS_MODEL_CTX=2048`；真机实测 3 题单轮总时延 389/432/500ms（中位 432ms），RSS≈487MiB。
- **可替换**：换模型 = 换 `model-manifest.json` 与 `/aos/models` 下的权重并重启服务；停推理（`systemctl mask --now`）不影响其余系统服务与底蕴。

### 5.4 L4 系统内建 AI 服务（开机常驻）

八个服务共享同一套 Unix socket IPC 与持久目录，互相不直连，经 `aos-core` 账本留痕。

#### 5.4.1 `aos-core` · 主体核心（IPC 总线 + 意志账本）
- `--socket /run/aos/aos-core.sock --state-dir /var/lib/aos`（`StateDirectory=aos`）。
- 维护唯一意图文档 `state.toml` 与只追加哈希链账本 `will.jsonl`（schema v2，带 `generation`）。
- `WillPatch` 白名单：主题等 `state.toml` 键 + 仅追加审计命名空间 `goal.rule.<id>`、`goal.event.<id>`、`cap.grant.<cap>`、`cap.release.<cap>`、`notify.delivery.<id>`（审计行不动 `state.toml`）；`WillRollback` 真实回滚并记 rollback 行。

#### 5.4.2 `aos-agent-runtime` · 路由与对话
- 一个 unit 拉起两个进程：`aos-comp-headless`（headless 网关）+ `aos-agent-chat`（对话后端），日志写 `/var/log/aos/{comp,chat}.log`，`RUST_LOG=warn`。
- `aos-agent-chat` 的确定性路由 `Route`：`Goal`（自然语言建/查/删长期目标）、`Capability`（`:caps`/`:grant`/`:release` 与自然语言授权）、`Rollback`（主题/状态回滚）、`DirectAnswer`/`DirectSkill`/`KnownAnswer`（知识直达）、`Llm`（**按需**调用推理器官）、`Pitfall`。
- 目标/能力/回滚解析全部**确定性、不调 LLM**；只有通用问答才走 `Llm`。这就是「决定是否需要调用大模型的，是 AOS 自己」在代码里的落点。

#### 5.4.3 `aos-goald` · 长期目标引擎（G5）
- `--state-dir /var/lib/aos/goal daemon --interval 5`，状态落 p7 持久目录。
- 规则 `rules.jsonl`：条件（传感器 + 比较 + 阈值 + 持续 `for_s` 去抖 + 冷却 `cooldown` + 优先级）+ 动作（`log` / `notify` / `exec`）。
- 传感器：`disk_free_mb`、`disk_used_pct`、`mem_avail_mb`、`load1_c`、`temp_c`、`procs`、`uptime_s`、`body_temp_c`、`body_hum_pct`（读 `/run/aos/body`，120s 新鲜度门卫）、`svc:<unit>`（systemd 服务是否 active）、`http:<port><path>`（仅回环 HTTP 探针）。
- 策略 `policy.conf`：`exec_actor=`/`exec_prefix=` 白名单、`max_exec_rules`、`max_rules_per_actor`、`max_exec_per_min` 频率闸、`exec_retries`、`log_max_bytes` 日志轮转；exec 带 rlimit + 进程组超时；重试耗尽写 `dead.jsonl` 死信。
- 每次增加/移除/触发都经 `aos-core` socket 记入 will 账本（`goal.rule.*`、`goal.event.*`）。

#### 5.4.4 `aos-caps` · 能力发现与授权租约（G6）
- 目录 `<goal-dir>/caps/`：`manifest.jsonl`（能力发现清单）、`leases.jsonl`（当前租约）、`grants.jsonl`（授权/释放追加审计）、`notify-lan.json`（通知通道端点，0600 root）。
- 子命令：`discover`、`resolve`、`grant`、`grant-auto`、`release`、`status`（输出 `CAP_STATUS caps_dir=… manifest_total=… leases=… grants=…` 等键值行）。
- 约束：`cap_actors`（默认 `root,agent`）、`max_leases`（默认 32）；通道白名单只允许回环/私网；授权与释放都写 `cap.grant.*`/`cap.release.*` 审计行。

#### 5.4.5 `aos-notify-d` · 通知出箱投递
- `--daemon`，`AOS_CAPS_CORE_SOCKET=/run/aos/aos-core.sock`。
- 以字节游标 `caps/notify.outbox.seen` 读取 `notify.jsonl` 新条目；`channel=phone-lan` 向回环/私网端点 POST JSON（含 `delivery_id` 幂等键）。
- 仅 2xx 视为成功；失败最多 3 次后置死信（`dead.jsonl`）；成功/死亡均写 `delivery.jsonl` 并记 `notify.delivery.<delivery_id>` 账本行。当前「手机提醒」是受控本机回环 HTTP 通道，不是真实手机推送网关。

#### 5.4.6 `aos-distill` · 经验沉淀与技能生命周期（G4）
- 单元：`aos-distill.service`（oneshot，`--state-dir /var/lib/aos --apply`）+ `aos-distill.timer`（`OnBootSec=25s`、`OnUnitActiveSec=15s`）。
- 读 `will.jsonl` 与 `goal/events.jsonl` → 写 `mind/experiences.jsonl`（serde 字段名，`Verdict::Failed` 等）、`skills-drafts/<name>/SKILL.md`（frontmatter 可被 `parse_skill_md` 读回）、`mind/distill.jsonl` 审计。
- 四道门：① 证据门（最新证据必须成功/失败归因成立）；② 人工批准门（只认 `APPROVED` 文件，工具永不自我批准；`--approve` 显式重开）；③ 回归验证（Active 后回归失败 → 写 `INVALIDATED`、SKILL.md 置 `retired`，对应经验 `downweighted`/`retired`）；④ 审计（每次批准/失效追加 `distill.jsonl`）。

#### 5.4.7 `aos-recipe` · 配方事务（受控演进）
- 目录 `/var/lib/aos/recipe/`：`recipe.conf`（当前配方）、`recipe.prev`（原子备份）、`body.env`（systemd `EnvironmentFile`，如 `AOS_BODY_PERIOD_MS`）、`recipe.history.jsonl`（audit 行：actor/reason/old/new/result）。
- 流程：`apply` 改配方 → 备份 → 原子写入 → 派生 `body.env` → 重启相关单元 → 验证 → 失败自动恢复 `recipe.prev` 并记 rollback；另有 `status`/`get`/`history`/`rollback`。
- 局限（诚实）：当前覆盖身体参数配方（`aos-body.service` 读取）；完整内核/组件级重编演进是长期方向。

#### 5.4.8 `aos-body` · 身体遥测桥
- `aos-body-sim`（x86 仿真板）→ `aos-body-bridge --out /run/aos/body` → `temp_c`、`hum_pct`、`body`；`EnvironmentFile=-/var/lib/aos/recipe/body.env` 读采样周期。
- 同一 `aos_core.c` 源码在 ESP32/RV32IMC 最小身体上构建（`esp32_body.c` + `port_bare.c` + 板级 HAL，QEMU virt 门禁），同一协议、同一身体数据格式。

### 5.5 L5 交互与呈现面

- **`aos-desktop`**（严格链 tty1 默认）：
  - 顶栏：`AOS // DESKTOP` + 主机名 + F1–F6 页签 + 模型徽标 + 时钟；
  - 左侧 72% 主区：6 视图 `chat` / `alerts` / `goals` / `caps` / `mind` / `system`；
  - 右侧 28% 状态坞 5 卡：`AGENT STATE` / `NOTIFICATIONS` / `GOALS` / `LEASES` / `KEYS`；
  - 底部 `aos>` 输入行（自然语言 + `:help`/`:caps`/`:grant`/`:release` 等冒号命令）；
  - 键盘：F1–F6 切视图、PgUp/PgDn、Up/Down 历史、Enter 发送、Esc/Backspace；`EVIOCGRAB` 独占。
  - 状态文件 `/run/aos/desktop-status.txt`（`view= msgs= input_len= model= state= w= h= nonblack_pct= amber_px= snap= t=`）；`SIGUSR1` 写 P6 PPM 快照 `/run/aos/desktop-snap.ppm`；`--dump <out.ppm> [--size WxH]` 离线渲染。
  - 实现：静态 crate `compositor/crates/aos-desktop`（Rust 1.91 static-pie，依赖仅 `aos-ipc` + `libc`），内嵌字形图集 `assets/atlas.bin`（4 档字号 {14,18,26,40} × 95 字形，DejaVuSansMono），DECK 16 色令牌 + 方角 + 1px 线。
- **`aos-tui`**（回退）：`:caps`/`:grant`/`:release`/`:notify`/`:mind`/`:approve` 等文本命令，同一 IPC。
- **`aos-agent-chat`**：自然语言入口与回执（离线仍可执行目标/能力/回滚类命令）。
- **当前诚实边界**：ASCII-only（无 CJK 字形，中文回执折叠为 `.`）、无鼠标指针（键盘驱动）、单显示器、无多窗口、无网页/图片/视频/语音呈现——**下一条主线（§11）就在这一层补**。

---

## 6. 数据与状态架构（持久层 `/var/lib/aos`，p7，跨重启）

| 路径 | 写入方 | 内容与格式 | 规则 |
|---|---|---|---|
| `state.toml` | `aos-core` | 单一意图文档（主题等键值；如 `theme.package = "…"`） | 仅经白名单补丁修改；可用 `WillRollback` 回滚 |
| `will.jsonl` | `aos-core` | 只追加哈希链账本（schema v2，`generation`、`ts`、`actor`、`reason`、`path`、`old`→`new`） | 每行链式校验；`aos-tools willget/willpatch/willrollback` 与账本校验 |
| `goal/rules.jsonl` | `aos-goald` | 长期目标规则：条件 + 去抖 + 冷却 + 优先级 + 动作 | 增删改写 `goal.rule.<id>` 账本行 |
| `goal/events.jsonl` | `aos-goald` | 每次触发/动作事件（`rule`、`action`、`ok`、`dead`、`ts`） | 追加；超 `log_max_bytes` 轮转 `.1` |
| `goal/policy.conf` | 管理员/运维 | `exec_actor=`、`exec_prefix=`、`max_exec_rules`、`max_rules_per_actor`、`max_exec_per_min`、`exec_retries`、`log_max_bytes` | 权限模型配置 |
| `goal/exec.times` | `aos-goald` | exec 频率闸时间戳 | 滚动维护 |
| `goal/notify.jsonl` | `aos-goald` | 待投递通知（`delivery_id`、`rule`、`message`、`channel`、`ts`） | 出箱语义 |
| `goal/dead.jsonl` | `aos-goald` / `aos-notify-d` | 死信（exec 重试耗尽 / 投递 3 次失败） | 追加；`dead [clear]` 处置 |
| `goal/delivery.jsonl` | `aos-notify-d` | 每次投递结果（`delivery_id`、`channel`、`status`、`ts`） | 追加 |
| `goal/caps/manifest.jsonl` | `aos-caps` | 能力发现清单（能力、可用性） | 可发现 |
| `goal/caps/leases.jsonl` | `aos-caps` | 当前租约表（`cap\t<name>\trule\t<id>\tactor\t<actor>\tgranted\t<ts>`） | 租约受 `max_leases`/`cap_actors` 约束 |
| `goal/caps/grants.jsonl` | `aos-caps` | 授权/释放追加审计 | 同步写账本 `cap.grant.*`/`cap.release.*` |
| `goal/caps/notify-lan.json` | 部署/管理员 | 手机 LAN 通知端点 | 0600 root；仅回环/私网白名单 |
| `goal/caps/notify.outbox.seen` | `aos-notify-d` | 出箱字节游标 | 崩溃恢复不重发 |
| `mind/experiences.jsonl` | `aos-distill` | 经验（含 `Verdict`、`lifecycle`：candidate/active/downweighted/retired） | 由账本归纳 |
| `mind/distill.jsonl` | `aos-distill` | 审批/失效审计 | 追加 |
| `skills-drafts/<name>/SKILL.md` | `aos-distill` | 技能草稿（frontmatter 兼容 `parse_skill_md`） | 人工批准前不可执行 |
| `skills-drafts/<name>/APPROVED` · `INVALIDATED` | 人工 / `aos-distill` | 人审标记 / 失效标记 | 工具永不自我批准 |
| `recipe/recipe.conf` · `recipe.prev` · `recipe.body.env` · `recipe.history.jsonl` | `aos-recipe` | 当前配方 / 上次备份 / `body.env` / 审计历史 | 原子写 + 失败自动回滚 |
| `agent/` · `inference/` · `will/`（Rust 网关侧） | `aos-agent-runtime` / `aos-inference` | 运行期状态与日志 | — |

运行期（tmpfs/`/run/aos`）：

| 路径 | 写入方 | 用途 |
|---|---|---|
| `/run/aos/aos-core.sock` | `aos-core` | 统一 IPC（AgentPrompt/AgentReply/AgentModel/WillPatch/Subscribe…） |
| `/run/aos/body/{temp_c,hum_pct,body}` | `aos-body-bridge` | 身体遥测（120s 新鲜度门卫） |
| `/run/aos/desktop-status.txt` | `aos-desktop` | 桌面状态行（门禁与排障读） |
| `/run/aos/desktop-snap.ppm` | `aos-desktop`（`SIGUSR1`） | P6 PPM 屏幕快照 |
| `/var/log/aos/{comp,chat,inference}.log` | 运行时/推理 | 日志（不占 framebuffer） |

---

## 7. 关键流程

### F1 冷启动（严格链）
`UEFI` → `systemd-boot`（BLS）→ `bzImage.efi + initrd-v3.cpio` → 挂 p7 `aos-strict-rootfs` → `systemd` 拉起 L2 基础单元 → 网络关联/DHCP/resolvconf → `aos-core`（账本/状态加载）→ `aos-inference`（模型 manifest 自校、监听 127.0.0.1:4096）→ `aos-agent-runtime` → `aos-goald` / `aos-distill.timer` / `aos-body` / `aos-notify-d` → `aos-desktop@tty1`（`KD_GRAPHICS` 接管屏幕）。恢复运行即恢复全部记忆、目标与授权。

### F2 一句话提结果（自然语言）
`aos> …` → `aos-agent-chat` 确定性路由：`Goal`/`Capability`/`Rollback` 直接执行并回执（不调 LLM）；通用问题走 `Llm` → `aos-strict-inference:4096`（SSE 流式）→ 回执写回桌面 `chat` 视图与通知游标。**当前仅文本回执**；多模态呈现（网页/图片/视频/语音）见 §11。

### F3 长期目标自主闭环（G5）
自然语言「阳台温度超过 35℃ 就提醒我」→ `aos-agent-chat` 解析 `body_temp_c > 35`（持续/冷却可选）→ `aos-goald add`（写 `rules.jsonl` + 账本 `goal.rule.<id>`）→ 每 5s 读 `body_temp_c`（过期读不到即不触发）→ 条件成立且去抖通过 → 动作 `notify`（追加 `notify.jsonl` + 账本 `goal.event.<id>`）→ `aos-notify-d` 出箱投递（`delivery_id` 幂等、2xx 才算、3 次死信）→ `delivery.jsonl` + 账本 `notify.delivery.<id>`。关窗口、停推理、重启后规则仍在，不重问大模型。

### F4 能力发现 → 授权 → 使用 → 释放（G6）
`aos-caps discover`（读 `manifest.jsonl` 与可用性）→ `resolve` → 用户/自然语言发起 `grant`（或 `grant-auto`）→ 写 `leases.jsonl` + `grants.jsonl` + 账本 `cap.grant.<cap>` → 动作执行前核对租约 → 用户说释放 → `release` → 删除租约 + 账本 `cap.release.<cap>`。

### F5 经验沉淀与技能生命周期（G4）
`will.jsonl` + `goal/events.jsonl` → `aos-distill --apply`（15s 周期）→ 归因成功/失败 → 写 `mind/experiences.jsonl` 与 `skills-drafts/<name>/SKILL.md` → 门①证据门（hold:attribution 等）→ 门②人工 `APPROVED`（TUI `:approve` / 桌面 `mind` 视图）→ 生效 Active → 若后续回归失败 → `INVALIDATED` + `retired` + 经验降权 → `distill.jsonl` 审计。

### F6 配方受控演进与回滚（G8）
`aos-recipe apply`（改配方）→ 原子写 `recipe.conf` + 派生 `body.env` → 重启 `aos-body` → 验证 → 失败 → 自动恢复 `recipe.prev` → 写 `recipe.history.jsonl`（rollback）→ 人工可 `rollback` 回退。

### F7 换大脑（A4）
`/aos/models` 换权重 + `/etc/aos/inference/model-manifest.json` 更新 SHA → `systemctl restart aos-inference` → `--status`/`/health` 自校 → 桌面模型徽标更新。记忆、账本、规则、经验、技能全部不动；停用推理（mask）时其余服务与既有目标照常。

---

## 8. 能力模型、授权与安全边界

- **能力 = 系统原语的可发现封装**：manifest 声明能力名、可用条件；使用时须有租约；不存在「静默用能力」。下一阶段（§11）把联网/内容/媒体/呈现做成新的能力项。
- **授权**：`cap_actors` 限定可被授权的 actor；`max_leases` 限制并发租约；通道仅回环/私网（`notify-lan.json` 0600 root）。
- **执行**：`policy.conf` 的 actor + 命令前缀白名单、`max_exec_rules`、`max_rules_per_actor`、`max_exec_per_min`、超时（rlimit + 进程组）、重试上限与死信。
- **审计**：所有状态变更/触发/授权/投递落哈希链账本 `will.jsonl`；只追加；`WillRollback` 可回到上一 generation。
- **诚实边界**：`actor` 是 CLI/协议声明的身份，真实权限仍由状态目录属主与服务运行身份决定，不是内核级隔离；`aos-caps` 与 `aos-goald` 共享 `goal` 目录与 core socket；无 SELinux/AppArmor 级隔离。

---

## 9. 同一主体、不同身体（G7）

| 身体 | 构成 | 状态 |
|---|---|---|
| **x86_64 全量身体** | 自编 Linux 6.18.67 + systemd + 全部 L2–L5 服务；真机目标机（华为 MateBook E 2023，2560×1600） | 真机严格链已启动、TUI/推理/目标/能力/配方已真机实证；包 G 桌面已 QEMU 门禁通过，真机重刷写盘成功（BootNext=0002）但重启后 Wi-Fi 未起、待补实拍 |
| **ESP32 / RV32IMC 最小身体** | 同一 `aos_core.c` + `aos_port.h` 薄移植层；`esp32_body.c` + `port_bare.c` + 板级 HAL（`board_qemu_virt.c`/`board_host.c`）；RV32 自建工具链（binutils 2.44 + GCC 15.2.0 + picolibc 1.8.6） | RV32 ELF 经 qemu-system-riscv32 `virt` 门禁 `BODY_RV32_RESULT: OK`；x86 仿真板经 `aos-body-sim` 接入 `/run/aos/body`；**真实 ESP32 硅片烧录与物理传感器未验证** |
| 手机 / 其他终端 | 远期；同一主体协议与账本格式；不做「同镜像刷所有设备」的虚假承诺 | 未开始 |

核心约束：`aos_core.c` 的 `nm -u aos_core.o` 只允许 `memcpy/memmove/memset/memcmp/strlen/strcmp/strncmp/vsnprintf`；核心不写死 POSIX。

---

## 10. 目标架构 × 当前实现对照（G1–G8）

| 目标 | 架构要求 | 当前状态（2026-12-24） |
|---|---|---|
| G1 自主可控 | 全链自举编译发布，Linux 源码可改可发布 | ✅ 自举到 systemd 255 + 6.18.67；严格链 ELF/tar 全自建；真机已启动 |
| G2 独立存在 | 不依附固定应用/窗口/模型 | 🟡 服务常驻、停 UI/停模型/重启后目标照跑已实证；但交互仍偏「命令行/TUI 模式」，并非常态化 GUI 融合体验 |
| G3 持续记忆 | 身份、状态、目标、历史跨重启跨模型 | ✅ `/var/lib/aos` 持久 + 哈希链账本跨真机重启实证 |
| G4 知识成长 | 从自身经历获得、验证、积累、修正 | 🟡 账本→经验→技能草稿→审批→失效链路已建（QEMU 门禁）；经历来源仍以系统自身事件为主 |
| G5 自主行动 | 授权内持续感知、决策、执行、验证 | 🟡 `aos-goald` 目标 + 传感器 + 动作 + 策略 + 通知出箱已建；尚缺「AI 自主获取外部信息并处理」的内容能力 |
| G6 能力可塑 | 按需获得、组合、替换、卸载能力 | 🟡 能力清单/租约/授权/释放已建；能力项还少（缺联网、文件、媒体、呈现等系统原语） |
| G7 跨终端 | 同一主体适配不同身体 | 🟡 x86 全量身体 + RV32 最小身体门禁通过；真实 ESP32 未验 |
| G8 受控演进 | 改善自身且可审计可恢复 | 🟡 `aos-recipe` 参数级配方事务 + 账本回滚已建；内核/组件级重编自演进为长期方向 |

---

## 11. 下一阶段（包 H 方向）：把「感官与获取信息」补齐

按「人」的模型与结果导向（§3、§1.3），当前最大的缺口是 **L5 呈现面只有文本与图形、L4 没有把「联网与内容处理」做成可授权能力**。包 H 的靶心：

1. **系统级内容能力层（新能力项，走 `aos-caps` manifest/租约/授权）**
   - 联网取内容：HTTP 抓取、网页正文解析、搜索/下载（只用内核网络栈 + 自建用户态库，不引第三方浏览器引擎作前置依赖）。
   - 媒体处理与呈现：图片解码与展示、视频解码与播放（fbdev/音频设备直出）、文本阅读视图（网页正文/摘要）。
   - 听说：语音输入（麦克风采集 + 本地识别）、语音输出（TTS + 扬声器）、中文显示（CJK 字形图集或位图字体，替换当前 ASCII-only）。
   - 能力命名示例：`net.fetch`、`web.read`、`media.image`、`media.video`、`audio.say`、`audio.listen`、`display.show`——全部可发现、可授权、可释放、可审计。
2. **结果呈现闭环**：AI 拿到结果后按形态选择呈现（摘要文字 / 网页原文 / 图片查看 / 视频播放 / 语音回复），桌面新增对应呈现面，并支持围绕该结果继续交互。
3. **成长闭环接入真实经历**：把「取内容 → 处理 → 呈现 → 用户反馈」写进账本，让 `aos-distill` 能从这类经历中沉淀经验与技能。
4. **落地顺序建议**：先做联网抓取 + 文本阅读 + 中文显示（最小可用的「查一下并讲清楚」）→ 图片展示 → 视频播放 → 语音；每步仍走「单测 + QEMU 7.2 门禁 + 真机实证 + 证据 SHA 自校」。
5. **同时补的债**：真机桌面实拍（恢复联网/冷启动后补取 `SIGUSR1` 快照）、凭据轮换（`SECURITY-ROTATION.md`）、`docs/VISION.md` 旧定位表述同步。

---

## 12. 非功能约束与质量门

- **fail-closed**：fbdev 只接受 32bpp 且 RGB 三通道 length=8，位域偏移逐字段校验；能力/授权未知即拒；账本白名单外路径拒写。
- **静态产物**：严格链 ELF 为 static-pie 或仅依赖 glibc（`readelf -d` NEEDED 自检）；Rust 侧依赖仅 `aos-ipc` + `libc`（桌面）。
- **证据**：每包在 `build/real-machine/evidence/YYYY-MM-DD/<pkg>/` 落结果 + `EVIDENCE.SHA256SUMS` 自校；地址脱敏 `192.0.2.x`，凭据不打印。
- **门禁三层**：单测/构建机单测 → QEMU 7.2 TCG 严格链门禁（`STRICT_INF_QEMU_RESULT: OK`）+ RV32 QEMU 门禁（`BODY_RV32_RESULT: OK`）→ 真机实证；任何一层未过不得写成 PASS。
- **回退**：镜像写盘保留上一份 rootfs 目录；`BootNext` 一次性不改 BootOrder；账本 `WillRollback`；配方 `recipe.prev`。
- **资源**：真机 p7 余量需过空间门卫；模型单份落盘；推理 RSS≈487MiB。

---

## 13. 术语表

| 术语 | 含义 |
|---|---|
| 严格链 | 完全自建、从自编内核启动的真机系统链（区别于旧栈与 QEMU 测试链） |
| 旧栈 | 真机原有系统（当前在线地址 `192.168.31.113`，仅作写盘与回退入口） |
| DECK | 桌面视觉规范：16 色令牌、方角、1px 线、角标 |
| 大脑 | 可插拔推理单元（`aos-strict-inference` + 模型） |
| 底蕴 | 属于系统自身的记忆、知识、经验、技能、能力与目标 |
| 出箱 | 通知出箱：`notify.jsonl` 由 `aos-notify-d` 游标读取并投递 |
| 租约 | `aos-caps` 授权的能力使用许可（`leases.jsonl`） |
| 死信 | exec 重试耗尽 / 投递 3 次失败后落的 `dead.jsonl` 记录 |
| 配方 | 系统/身体参数（如采样周期、主题、模型清单）的 key=value 配置 |

---

## 14. 参考文档

- [`docs/VISION.md`](VISION.md)：愿景层（定位表述以本文 §1 为准，待同步）
- [`PROGRESS-REPORT.md`](../PROGRESS-REPORT.md)：工程进度权威报告与 §8 已知坑
- [`README.md`](../README.md)：项目速览与构建入口
- `deliverables/software-company/aos-desktop-package-g-2026-12-24.md`：包 G 图形桌面规格
- `deliverables/software-company/aos-proactive-goal-2026-12-23.md`：包 A–F（目标/能力/通知/知识/身体/配方）
- `deliverables/software-company/aos-strict-inference-architecture-2026-12-23.md`：严格链推理架构
- [`CHANGELOG.md`](../CHANGELOG.md)：逐包变更记录

# AOS 架构设计文档

> 版本：v1.11（2027-01-02 包 G5 收官评审 + 纯文档边界收尾 + legacy 门禁标注退役——6 项单独评审裁定 5 No-Go/1 文档 Go、Rust 侧两 env 明列 root 等价信任面、PROGRESS 状态漂移修正，零产物变化；v1.10 为 C6 统一真机同步 ✅ PASS——五阶段提交 `898a066`/`5811f6e`/`2390b48`/`fc9e16a`/`4061172` 统一推送后唯一一次文件级增量替换（`/usr/bin/aos-plan` → `9dca31f8…c02f5b` 45,360 B），46/46+4/4 清单自校、unit 双进程动态实证、R1/R2/R3 与 G5 全链复测、自然语言 E2E `p6f319669 done`（count/entries/notify/plan 行四增量）、2560×1600 桌面快照与证据 4 文件自校；真机未逐阶段部署；v1.9 为 C1–C5 分阶段提交与唯一一次 QEMU 门禁，v1.8 为加固 T02，v1.7 为包 G5 目标执行器）· 日期：2026-12-24 · 适用分支：`workbuddy/p8-strict-chain-bootstrap-da10b7a7`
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
| 感官与表达 | 听说读写、看、获取信息：键盘/语音、显示/扬声、文件、网页、图片、视频、传感器 | 键盘（桌面 evdev US ASCII，无 IME）+ 文本/图形显示（包 H1 起桌面 READER 阅读第三视图；包 H1.5 起 CJK 字模 v3 覆盖 GB2312 全 7,445 字）+ HTTP/HTTPS 取数与网页正文提取（`net.fetch`/`web.read`，H1.5 起含 gzip/deflate 解压、GB2312/GBK 转码、`<a href>` 链接提取、确定性 NL→URL `resolve`；包 H2 起 `https://` 走严格链静态 OpenSSL 3.5.10 默认验真，CA 优先级 `--cacert` > `AOS_NET_CAFILE` > 系统 bundle，可授权/可释放/可审计）+ 温湿度遥测已建；默认搜索引擎/图片/视频/语音待建（§11） |
| 记忆与存储 | 持久层：当前状态、账本、规则、授权、经验 | `/var/lib/aos` 持久目录，p7 跨重启保留 |
| 知识与成长 | 经验 → 技能草稿 → 批准/失效 → 修正 → **服役回流/泛化**；长期目标自主执行 → **多步计划执行/验证/回滚**（包 G5） | `aos-distill` + `aos-goald` + `aos-recipe` + **`aos-plan`** |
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
│ L5 交互与呈现面   aos-desktop（3 视图 Result/Knowledge/Reader）· aos-tui · NL 入口 │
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
- **镜像与清单**：rootfs tar 随包重打，双清单自校：rootfs 路径清单 **43 项**（包 H1 起 41 项 = 原 40 项 + `usr/bin/aos-net`；包 H1.5 起 42 项 = 再加 `etc/aos/net.conf`；包 H2 起 43 项 = 再加 `etc/ssl/certs/ca-certificates.crt`，系统 CA bundle 167,431 B / 112 张 `abdbee3f…3f44` root:root 644）+ 严格链 4 项；tar SHA 写进写盘脚本门卫。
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
- `WillPatch` 白名单：主题等 `state.toml` 键 + 仅追加审计命名空间 `goal.rule.<id>`、`goal.event.<id>`、`cap.grant.<cap>`、`cap.release.<cap>`、`notify.delivery.<id>`、**`net.fetch.<…>`、`web.read.<…>`**（前缀 `net.fetch.`/`web.read.`，包 H1 新增，审计行不动 `state.toml`）；`WillRollback` 真实回滚并记 rollback 行。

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
- **能力注册表（包 G6，`aos-creg`）**：`/var/lib/aos/caps/caps.d/` 下能力包目录（`cap.json` + `CAPS.sha256` + 产物，目录即事务单元）；`aos-creg install/enable/disable/remove/verify` 运行时全生命周期（disable/remove 自动释放租约；install ustar 解包 fail-closed；verify 配方=产物=运行时三层）；状态变更走账本 `cap.registry.*`；`discover` 扫描注册表——enabled→available=1、disabled→available=0（可见不可授权）、损坏条目→available=0+原因，内建 16 项首现优先。诚实边界：`cap.grant.*` 租约事件不进账本；exec 能力安装不自动放行 goald policy（需显式追加 exec_prefix）。
- 目录 `<goal-dir>/caps/`：`manifest.jsonl`（能力发现清单）、`leases.jsonl`（当前租约）、`grants.jsonl`（授权/释放追加审计）、`notify-lan.json`（通知通道端点，0600 root）。
- 子命令：`discover`、`resolve`、`grant`、`grant-auto`、`release`、`status`（输出 `CAP_STATUS caps_dir=… manifest_total=… leases=… grants=…` 等键值行）。
- 能力清单（包 H1 起 **16 项**、默认可用 14 项）：包 E 的 14 项 + **`net.fetch`**（kind=network，source=`aos-net`，可用性=`/usr/bin/aos-net` 可执行，`AOS_NET_BIN` 可覆盖，detail `http get only (no tls)`）与 **`web.read`**（kind=content，detail `http html to text`）。注：包 H2 未改 `aos-caps.c`（manifest 仍 16 项、detail 字符串沿用 H1 文案），实际 `aos-net` 已支持 `https://`，能力名/租约口径不变。
- 约束：`cap_actors` 默认 **`root,agent,desktop,tui`**（包 H1 由 `root,agent` 扩入 `desktop`/`tui`；`policy.conf` 显式写 `cap_actors=` 仍覆盖，root 隐式保留）、`max_leases`（默认 32）；通道白名单只允许回环/私网；授权与释放都写 `cap.grant.*`/`cap.release.*` 审计行。

#### 5.4.9 `aos-net` · 联网取数与网页正文（G6/G5，包 H1 / H1.5 / H2）
- 严格链 C 工具（`build/agent-core/aos-net.c`，GCC 15.2.0 + sysroot-p6，`NEEDED` 仅 `libc.so.6`；包 H1.5 为 73,352 B `3671f52a…`；**包 H2 起 5,583,632 B `b1ed1df2…efc8`**，静态链接严格链自编 OpenSSL 3.5.10：`libssl.a` `dd28ea7f…20cee` / `libcrypto.a` `80bd07c1…944c3`，pin 见 `build/agent-core/tls-pin.txt`，**不调用外部 TLS 引擎/CLI、无动态 libssl/libcrypto**），默认 `/usr/bin/aos-net`；**不是常驻服务**，由桌面（`:read`/`:ask`/`:follow`/`:grant`/`:release`）或 `aos-tui`（`:read`/`:ask`）按需 spawn。
- 子命令 `fetch|read|resolve`；参数 `--state-dir/--core-sock/--cacert/--url/--query/--search/--actor(默认 desktop)/--rule(默认 web)/--out/--url-out/--links-out/--max-bytes/--timeout(默认 10s)`。
- **TLS/https（包 H2）**：默认验真（`SSL_VERIFY_PEER` + 证书链 + 主机名 + 有效期），**无任何 skip-verify 开关**；CA 优先级 `--cacert FILE` > 环境 `AOS_NET_CAFILE` > `/etc/ssl/certs/ca-certificates.crt`（缺文件/无信任链 fail-closed）；IP 字面量用 `X509_VERIFY_PARAM_set1_ip_asc`（IP SAN 校验，错误码 64），DNS 名用 `SSL_set1_host`（+ SNI，错误码 62）；TLS 1.2+。错误分类：`tls-verify-failed detail=verify=<N>`（20 不可信/缺 CA、10 过期、62 DNS 主机名不符、64 IP 字面量不符）、`tls-handshake-failed`（明文端口/握手失败）、`tls-downgrade`（https 请求被 302 到 http 时拒绝；http→https 升级允许）。`NET_READ`/`NET_FETCH`/`NET_ERR` 行尾追加 `scheme=<http|https>`，will 账本审计值同带 `scheme=`；`resolve` 的搜索模板允许 `http://`/`https://`（`tls-unsupported` 臂保留但 https 已受支持）。
- `resolve --query TEXT [--search TPL]`（包 H1.5）：确定性 NL→URL（URL 编码），模板优先级 `--search` > 环境 `AOS_NET_SEARCH` > `/etc/aos/net.conf` 的 `search_endpoint=`（出厂文件仅注释、无生效行）；成功 `NET_RESOLVE ok=1 url=… ms=…`，`empty-query`/`no-search-endpoint`/`bad-search-endpoint` rc=4。**不联网、不查租约、不写账本**（纯字符串映射）；`--url-out FILE` 写解析后的 URL（无换行）；`read --query` 先 resolve 再 read（stderr 依次 `NET_RESOLVE …` 与 `NET_READ …`）。
- `read`：先核对租约 `web.read` → `web.read.<host>`（无租约 `NET_DENY reason=no-lease cap=web.read rule=web actor=<actor>` rc=3，fail-closed）→ HTTP/1.0 GET（不发 `Accept-Encoding`）→ `http://` 走明文、`https://` 走上述 TLS 验真（旧 `tls-unsupported` 臂保留）；不支持 chunked；**gzip/deflate 自包含解压**（包 H1.5：RFC1951 inflate + RFC1952 gzip 多成员/可选头/CRC32/ISIZE + RFC1950 zlib，FDICT 拒；`br` 等 → `unsupported-encoding` rc=4，坏压缩流 → `bad-encoding` rc=4）；**UTF-8 或 GB2312/GBK**（H1.5：码表 `aos-gbk-table.h` 7,445 码位；big5 等 → `unsupported-charset` rc=4）→ HTML 清洗（去 script/style/注释、实体解码、提取 `<title>`）+ `<a href>` 链接提取（H1.5：仅 http、https 丢弃、去重保首、≤64；`--links-out` 每行 `"<idx>\t<url>\n"`）→ stdout `<title>\n\n<body>`；成功 stderr `NET_READ ok=1 status=… bytes=… chars=… truncated=… title_bytes=… ms=… host=… enc=… charset=… bad=… links=…`。
- `fetch`：返回原始字节（`--out` 或 stdout，`NET_FETCH ok=1 status=… bytes=… truncated=… ms=… enc=…`），受 `net.fetch` → `net.fetch.<host>` 租约约束，同样 fail-closed。
- 错误 slug：`tls-verify-failed`（包 H2 起，`detail=verify=20/10/62/64`）、`tls-handshake-failed`（包 H2 起）、`tls-downgrade`（包 H2 起，https→http 重定向拒绝；http→https 允许）、`tls-unsupported`（H1 旧臂保留）、`unsupported-charset`/`unsupported-encoding`/`unsupported-chunked`/`bad-response`/`bad-url`/`connect-failed`/`timeout`/`redirect-loop`（≤3 跳）；包 H1.5 新增 `bad-encoding`/`unsupported-encoding`（br 等）/`unsupported-charset`（big5 等）/`empty-query`/`no-search-endpoint`/`bad-search-endpoint`；正文上限 1 MiB、超时 10s。
- 审计：每次成功/失败/拒绝经 `aos-core` 写 will 账本（`net.fetch.ok|err`、`web.read.ok|err`、deny 行；不带 query；`AOS_NET_LEDGER=0` 可关，账本不可用不阻塞）；包 H2 起审计值尾带 `scheme=<http|https>`。**包 H1.5 / H2 均未扩权**：`aos-caps`/`aos-core` 未改，能力仍 16 项，`web.read`/`net.fetch` 归口不变。

#### 5.4.5 `aos-notify-d` · 通知出箱投递
- `--daemon`，`AOS_CAPS_CORE_SOCKET=/run/aos/aos-core.sock`。
- 以字节游标 `caps/notify.outbox.seen` 读取 `notify.jsonl` 新条目；`channel=phone-lan` 向回环/私网端点 POST JSON（含 `delivery_id` 幂等键）。
- 仅 2xx 视为成功；失败最多 3 次后置死信（`dead.jsonl`）；成功/死亡均写 `delivery.jsonl` 并记 `notify.delivery.<delivery_id>` 账本行。当前「手机提醒」是受控本机回环 HTTP 通道，不是真实手机推送网关。

#### 5.4.6 `aos-distill` · 经验沉淀与技能生命周期（G4）
- 单元：`aos-distill.service`（oneshot，`--state-dir /var/lib/aos --apply`）+ `aos-distill.timer`（`OnBootSec=25s`、`OnUnitActiveSec=15s`）。
- 读 `will.jsonl` 与 `goal/events.jsonl` → 写 `mind/experiences.jsonl`（serde 字段名，`Verdict::Failed` 等）、`skills-drafts/<name>/SKILL.md`（frontmatter 可被 `parse_skill_md` 读回）、`mind/distill.jsonl` 审计。
- 四道门：① 证据门（最新证据必须成功/失败归因成立）；② 人工批准门（只认 `APPROVED` 文件，工具永不自我批准；`--approve` 显式重开）；③ 回归验证（Active 后回归失败 → 写 `INVALIDATED`、SKILL.md 置 `retired`，对应经验 `downweighted`/`retired`）；④ 审计（每次批准/失效追加 `distill.jsonl`）。
- **服役回流（包 G4）**：归因账本 `reason="skill:<name>"` 的 WillPatch（agent-chat DirectSkill 同契约）→ 独立 `skillsvc.<name>` 服役 subject（训练统计零污染）；SKILL.md frontmatter 增 `service_success`/`service_failure`/`tasks`（服役成功按 ts 聚簇 ≥60s 记新任务）/`generalized`（tasks≥2 且服役零失败，门④泛化素材）；服役状态机：最近一次服役失败 → SKILL.md 置 `hold:service`（直达路由自动停用）→ 最近一次服役成功自愈回 active（不需人审）；`service_degraded`/`service_recovered` 审计只记真实迁移。回滚归因接管：`rollback to generation` 行紧跟 skill: 服役且 path 相同时由服役域记账（训练域不记，避免误判训练回归）。

#### 5.4.7 `aos-recipe` · 配方事务（受控演进）
- 目录 `/var/lib/aos/recipe/`：`recipe.conf`（当前配方）、`recipe.prev`（原子备份）、`body.env`（systemd `EnvironmentFile`，如 `AOS_BODY_PERIOD_MS`）、`recipe.history.jsonl`（audit 行：actor/reason/old/new/result）。
- 流程：`apply` 改配方 → 备份 → 原子写入 → 派生 `body.env` → 重启相关单元 → 验证 → 失败自动恢复 `recipe.prev` 并记 rollback；另有 `status`/`get`/`history`/`rollback`。
- 局限（诚实）：当前覆盖身体参数配方（`aos-body.service` 读取）；完整内核/组件级重编演进是长期方向。

#### 5.4.8 `aos-body` · 身体遥测桥
- `aos-body-sim`（x86 仿真板）→ `aos-body-bridge --out /run/aos/body` → `temp_c`、`hum_pct`、`body`；`EnvironmentFile=-/var/lib/aos/recipe/body.env` 读采样周期。
- 同一 `aos_core.c` 源码在 ESP32/RV32IMC 最小身体上构建（`esp32_body.c` + `port_bare.c` + 板级 HAL，QEMU virt 门禁），同一协议、同一身体数据格式。

#### 5.4.10 `aos-plan` · 目标执行器（G5，包 G5，2027-01-02）
- **定位**：把 agent-chat 的「单技能直达 + 单步规则」升级为**多步有序执行 + 计划级验证/回滚/回流**，对应 VISION G-5「授权范围内持续感知、决策、执行与验证」。纯严格链 libc 工具（上线版 40,528 B `2c6ffc41…4977`；**当前真机仍部署加固 T02 版 40,632 B `918f3b19…2ee0`；C5 已把 C1–C4 累计最终版 45,360 B `9dca31f8…c02f5b` 定版进构建机 rootfs/tar/QEMU 门禁，待 C6 统一同步真机**，NEEDED 仅 libc.so.6，`.comment` GCC 15.2.0），不引新状态库、不引 LLM 编排，复用 `aos-goald` / `aos-recipe` / `aos-core` 账本 / `aos-caps` 租约。
- **状态文件** `/var/lib/aos/plan/<id>.plan`，**tab 严格格式**两类行：`plan <id> title=… created=<ts> status=armed|running|done|failed|cancelled|rolled-back` 与 `step <n> kind=… target=… verify=… retry=<k> onfail=abort|continue`。子命令 `new|run|status|list|cancel|rollback`。
- **4 类步骤**：`goal-rule`（`aos-goald add`）、`skill-direct`（`aos-core` WillPatch，同 DirectSkill 契约）、`recipe-apply`（`aos-recipe apply`）、`notify`（`goal/notify.jsonl` 的 `"sensor":"plan"` JSONL，对齐 goald/桌面消费者）；**verify 谓词** `file-exists:<path>` / `goal-present:<rule-id>` / `recipe-status:<id>`。retry≤5、onfail abort/continue、**断点续跑**（ok 步跳过，failed 修复后可 `run` 重跑）、cancel、**逆序 rollback**（goald remove + recipe rollback；`notify` 与 `skill-direct` 不可真实回滚，显式打印 `action=none (notify not reversible)` / 只标记+审计）。
- **fail-closed 纪律**：字段禁全部 `<0x20`/`0x7f`/`|`（加固 R8）、未知 kind/谓词/歧义解析拒绝、id≤24 保账本 rest≤48；`skill-direct` 要求 SKILL.md `status: active` + 合法 `will_path` + 必要租约，且**账本记账成功才算执行**（`ledger_note` 返回 blocked 即不推进）。**加固 T02 新增**：R1 `step target` 参数键白名单（拒 `--apply-cmd`/`--candidate`/`--cmd`/`--exec`/`--shell`/`--state-dir`/`--verify-cmd`/`--rollback-cmd`，`cmd_new` 与 plan 文件直改两条路径 defense-in-depth，因 `aos-recipe` 会送 `/bin/sh -c`）；R2 `will_path` 保留命名空间前缀拒（`theme. cap. goal. plan. notify. recipe. state. will. mind.`）；R3 `lease_present()` 改读 `<state>/goal/caps/leases.jsonl` 并按 8 字段 TSV 精确匹配 `cap/rule/actor/granted`。**C1–C4 阶段加固（2027-01-02）**：R4 `WillApplied` 严格 6 字段 + `reqid` 回显 + `generation` 全数字且 >0；R9a `plan_read` 侧 field_check/id 一致性/严格 tab 分词/未知重复 kv die/长行拒；R1 执行前白名单复查抽无副作用 `target_check_rc()` 走 **step fail 不 die**（保住 `forbidden-key --apply-cmd` 与 `PLAN_RUN … status=failed` 文案）；R2 `skill_direct_preflight()` 显式 allowlist 把合法 `will_path` 收口为 `net.fetch.*`/`web.read.*` 且需真租约；R3 `lease_present()` 按精确前缀映射读 `<goal>/caps/leases.jsonl` 8 字段 TSV；R6 `step_run()` 拆执行/验证阶段（verify 不过只轮询 verify），notify 用确定性 `delivery_id=dlv-plan-<id>-<n>-<created>` 追加前查重；R5 `<state>/plan/<id>.lock` fcntl 运行锁 + 读侧字节级复核（**seal/完整性行单独评审未进本轮**）；R7 raw env 字符集/长度 + 生效值复核、R9b `popen`→`fork/execv`。**18 组 `PLAN_TEST_ALL_PASS`**（C1–C4 累计；不再是 12 组）。
- **账本与回流**：`plan` 账本 path 统一 `plan.<id>.<event>`（无前导斜杠），`aos_core.c` 白名单扩 `plan.`（审计-only，同 `cap.registry` 模式）；`skill-direct` 写 `reason="skill:<真实技能名>"` 的 WillPatch → **G4 `aos-distill` 零改动**归因到 `skillsvc.<name>` 服役 subject（QEMU `skill:g5skill`、真机 `skill:rmg5skill` 均实证）。
- **env 信任边界（加固 C4，2027-01-02）**：`AOS_PLAN_CORE_SOCKET` / `AOS_PLAN_LEDGER=0` / `AOS_GOALD_BIN` / `AOS_RECIPE_BIN` 为 **root 等价信任面**（unit 无 `User=`；可注 env 者已 root 等价，不构成非特权提权）。`main()` 对 raw `getenv` 值做绝对路径 + `[A-Za-z0-9._/-]` + 长度上限校验（在 `snprintf` 截断之前，`gb/rb` 无条件、`cse` 在 `LEDGER=0` 时因优先级语义跳过），并在生效值上做 defense-in-depth 复核（`g_core_socket` 空串哨兵豁免、不归一化）；`verify_run()` 的 `recipe-get` 由 `popen`（`/bin/sh -c`）改为 `access` + `pipe` + `fork` + `execv`，不经 shell。**边界**：不钉死 `/usr/bin`、`/run/aos` 前缀（会破坏隔离 harness）；禁止 unit 接不可信 `EnvironmentFile`（现有唯一 `EnvironmentFile` 为 `aos-body.service` 的 `/var/lib/aos/recipe/body.env`，不在本链路）。**收官评审补齐（2027-01-02，纯文档、不动 `main.rs`）**：Rust 侧 `AOS_PLAN_BIN` / `AOS_PLAN_STATE_DIR`（`compositor/crates/aos-agent-chat/src/main.rs` 的 `plan_bin()`:758-760 / `plan_state_dir()`:753-755，经 `run_plan()`:763-779 转成 `Command::new` 与 `aos-plan --state-dir`）与四个 C 侧 env 并列为 **root 等价信任面**（unit 无 `User=`；可注 env 者已可直接替换 `/usr/bin/aos-agent-chat`，不构成非特权提权），但**生效值未经任何字符集/前缀校验**；且 C 侧 `--state-dir`（`aos-plan.c` `main()` 的 `optval` → `snprintf` 进 `g_state_dir[384]`，`plan_file()`/`goal_dir()` 直接拼接）**不在 C4 `path_charset_ok()` 的四个 raw `getenv` 校验范围内**。代码校验半仍属单独评审（No-Go）：会重编 `aos-agent-chat`（46 项清单内）⇒ ELF sha → 清单/tar/pins/QEMU/真机全链级联，并触发 cargo / 四 crate 294 PASS（agent-chat 64 = `bridge.rs` 7 + `controller.rs` 38 + `engine.rs` 2 + `learn.rs` 3 + `main.rs` 14）。
- **分阶段提交与 C5 打包链（2027-01-02）**：用户指令「先按阶段提交，然后再同步真机」⇒ **5 个阶段提交、统一同步、真机未逐阶段部署**（`898a066` C1 / `5811f6e` C2 / `2390b48` C3 / `fc9e16a` C4 / C5 打包链），C6 才统一文件级增量替换真机；期间真机保持 T02 加固版不中断。C1–C4 每阶段只做严格链重编 + 单测 + 记录 ELF sha，不动 tar/清单/pin；QEMU 门禁**只在 C5 跑一次**（约 7 分钟），本轮未改 Rust ⇒ `cargo check`/四 crate 单测不触发。C5：rootfs 1 件文件级增量替换 `usr/bin/aos-plan` → `9dca31f8…c02f5b` → 46/46 + 4/4 双清单自校（4 项严格链清单不含 aos-plan）→ `tar --format=ustar` 重打（100,853,760 B / 1297 成员实测不变；ELF +4,608 B 由 10240 B 阻塞因子尾部填充吸收）→ sha `479323db…dd6a` → **`ca2ff324…be99`** → 回写 `verify-strict-inference-qemu.sh` `H2_TAR_SHA`/`QEMU_G5H_PLAN_SHA` 与 `flash-tui-rootfs-to-realmachine.sh` `TAR_SHA`；唯一一次 QEMU `STRICT_INF_QEMU_RESULT: OK`，新增 6 项 `QEMU_G5H_*` 负向断言（C4 字符集/注入/`LEDGER=0` 优先级/反证/租约清理 + C2 `R6_DUP=1`），证据 `build/real-machine/evidence/2027-01-02/qemu-g5-c5-packaging/` 4 文件自校。**构建机双路径口径**：源码/编译/单测看 `/home/ubuntu/aos`（`PLAN_BIN=/tmp/aos-plan-out/aos-plan`、`GOALD_BIN=/tmp/aos-goald-out/aos-goald`），QEMU 门禁/打包链/rootfs 资产看 `/home/ubuntu/aos-p8`（门禁命令 `cd /home/ubuntu/aos-p8/build/real-machine && AOS_ROOTFS=/tmp/aos-realmachine-l3-rootfs bash verify-strict-inference-qemu.sh`）；`/home/ubuntu/aos/build/real-machine` 不存在勿新建；禁止跑 `build/sync-to-builder.sh`（`--delete`，同步后需 `apply-pins.sh`）与完整 `inject-tui-network.sh`。
- **legacy 门禁标注退役（2027-01-02 收官评审，docs-only）**：`build/real-machine/verify-tui-network-qemu.sh` 自 `acab494`(2026-12-23) 后未维护，不再作为上线门禁，仅保留作历史证据检索（`evidence/2026-12-21/tui-network-qemu/`）；脚本执行行未改，仅头部加退役注释。根因：`[2/6]:44` 只 `sudo -n cp -a "$ROOTFS" "$QROOT"`、全脚本不拷 `/aos/models` ⇒ `aos-inference.service` 的 `startup_self_check()` 模型 SHA fail-closed 退出、`Restart=always` 无限重启、127.0.0.1:4096 永不监听、`agent-chat` SSE 独立线程重连退避，属门禁/环境缺陷**非协议不匹配**；该脚本 `[6/6]` 42 条断言无一检查 4096 或 inference service。覆盖交接：模型/SSE/4096/推理服务/`--status`/`/config`/health/桌面/G/H/H1.5/H2/G5/G6 全套由 `verify-strict-inference-qemu.sh [1/7]-[7/7]` 独家覆盖；`:22` 监听与真实 SSH 握手由 `verify-dropbear-e2e-qemu.sh` 覆盖；Wi-Fi/udev/探针/console_loglevel/日志分流/双清单静态门卫由 `flash-tui-rootfs-to-realmachine.sh` 写盘门卫与既有真机证据委托覆盖。**不得写「strict-inf 完全覆盖 legacy」**：strict-inf 对 `wifi`/`wlan`/`wpa_`/`printk`/`netstat`/`70-aos-wifi.rules`/`aos-net-probe.sh`/`25-wlan.network`/`nsswitch.conf`/`console_loglevel`/`SSH_LISTEN_OK` 命中数均为 0。legacy 的 700M/640M、6.2 TCG、`-m 768`、`BOOT_TIMEOUT=100` 等参数不再与现行门禁对齐，勿据其排查 C5 QEMU 失败或推导真机状态；若改判「修复并保留」须单独成笔环境/门禁修、其 QEMU 冷启仅作独立环境自证（marker `TUI_NET_VERIFY_RESULT`），**不与产品门禁的「唯一一次」混算**。
- **契约与呈现**（`aos-ipc/mind.rs`）：`PLAN_DIR`、`PlanSummary`、`parse_plan_file()`（坏行跳过、缺头行 fail-closed）、`load_plan_summaries()`、`view_line()` → `PLAN <id> <status> <ok>/<total>`、`is_terminal()`；`aos-desktop` `Data.plans` + `data_fingerprint()` 进度联动重绘，知识视图 `PLANS (n)` 分区按状态着色（done=SUCCESS、failed/rolled-back=WARNING）。agent-chat `extract_plan()` 确定性中文语序分段（先/然后/再/最后，**2..=4 步**、未知/歧义回退 LLM）→ `Route::PlanRun` → `execute_plan()` 调 `aos-plan new → run`，回执带 ASCII 结果行、失败不包装成功。
- **诚实边界**：首批仅 4 类步骤/3 类谓词，无并发/循环/条件分支/LLM 动态编排；**自然语言解析端到端已于 2027-01-02 真机实测 PASS**（`evidence/2027-01-02/real-machine-g5-e2e/`：QA 注入器 `aos-ipc-probe` 向 `/run/aos/aos/ipc.sock` 发 NDJSON `AgentPrompt` → headless 广播 → `PlanRun` → `execute_plan` → `p45fbd151` done + 账本 4 行 + notify 两条 + 桌面快照回执），注入走 IPC 非物理键盘；**两条 socket 契约不可混用**：`/run/aos/aos/ipc.sock` 是 Rust NDJSON（AgentPrompt/AgentReply），`/run/aos/aos-core.sock` 是 C `aos-core` 的 `|` 分隔意志账本协议；QEMU 内 SSE 引擎既有故障经根因调查为打包脚本未拷 `/aos/models` 致 4096 未监听（非协议不匹配），SSE 在独立线程不阻塞确定性路由；**agent-runtime unit 双进程缺陷已由加固 T02 修复并真机实证整对重启**（`wait $CPID $APID` → sh 主动 `kill -0` 监控 + `exit 1`）；`Pitfall` 路由优先于 `extract_plan`（bigram ≥0.25）会拦截含历史坑特征词的多步话术；桌面 PLAN 行仅知识视图可见；notify/skill-direct 步不可真实回滚；**「上线前全检」安全审计 R1–R9：R1/R2/R3+R8 已由加固 T02 修并 QEMU/真机 PASS，R4–R7/R9 已由 C1–C4 五个阶段提交修完、18 组单测 + C5 唯一一次 QEMU PASS**（详见 `evidence/2027-01-02/qemu-g5-hardening/`、`real-machine-g5-hardening/` 与 `qemu-g5-c5-packaging/`）；**R5 seal/完整性行拆出单独评审未进本轮**（真机存量 9~11 个无 seal `.plan` 与 S1b 篡改用例），**C6 统一真机同步尚未开始，真机仍是 T02 加固版、未逐阶段部署**；R2 保留前缀 ∩ core 九种 path 白名单后 `skill-direct` 合法 `will_path` 收窄为 `net.fetch.*`/`web.read.*`（需真租约），门禁/真机用例已据此改口径。设计评审 `deliverables/software-company/aos-pkg-g5-design-2027-01-01.md`；真机证据 `evidence/2027-01-02/real-machine-g5/`。

## 5.5 L5 交互与呈现面

- **`aos-desktop`**（严格链 tty1 默认；当前为 G5「NIGHT ATLAS 夜航星图」视觉 + 包 H1 READER + 包 H1.5 字集 v3 与 `:ask/:follow/:find`）：
  - 顶栏：`AOS 2.1.0` + 模型徽标 + 时钟；背景为青色夜光海岸线世界地图（Natural Earth 1:110m land 离线栅格化示意底图，无国界/无地名/不联网）+ 琥珀景深莫比斯环（5,472 粒）+ 极光弧珠链（37 城市光点）；
  - 三视图：`Result`（默认；底部字幕带 + `+N EARLIER - F1 HISTORY`，左侧抽屉 `TAB` 打开）、`Knowledge`（F2；知识/能力大数字与明细）、**`Reader`（包 H1 新增，F3 进入）**——纸面板 68%×72% 居中，标题 26px ACCENT + `HOST <host>  <page>/<pages>`（包 H1.5 起行尾追加 `  LINKS <n>`）+ 18px 正文 + 进度条 amber，`PGUP PGDN PAGE  ESC BACK`，PgUp/PgDn/Home/End 翻页、Esc 回 Result，空文档 `(EMPTY)`；包 H1.5 阅读增强：`:ask <query>`（`aos-net read --query` 确定性 NL→URL 并读）、`:follow <n>`（读 `last.links` 第 n 条并替换当前页；越界 → `FOLLOW FAILED - BAD INDEX`、无链接 → `FOLLOW FAILED - NO LINKS`，当前页不变）、`:find <text>`（`find_page` 页内查找跳页）；页内缺字数计 `reader_missing`；
  - 底部 `aos>` 输入行：自然语言 + 冒号命令 `:read <http(s)://url>`、`:ask <query>`、`:follow <n>`、`:find <text>`、`:grant web.read`（或 `:grant <rule> <cap>`）、`:release <rule>`、`:help` 等；`:read`/`:ask`/`:follow` 经**单 job 槽异步** spawn `/usr/bin/aos-net read … --actor desktop --rule web --out /run/aos/net/last.out --url-out /run/aos/net/last.url --links-out /run/aos/net/last.links`（stderr→`last.err`；`:ask` 用 `--query`、`:follow` 用 `--url` 且**不预写** `last.url`；`:read` 在 spawn 前把 URL 原文 trim、**无换行**写 `last.url`）；失败 note（`failure_note_for(prefix,…)` 按 `READ`/`ASK`/`FOLLOW` 前缀出文案）：`READ DENIED - NO LEASE - TYPE :grant web.read`、TLS 类 `READ FAILED - TLS CERT UNTRUSTED`（verify=20）/ `TLS CERT EXPIRED`（10）/ `TLS HOSTNAME MISMATCH`（62 与 64 同文案）/ `TLS VERIFY FAILED`（其它 verify）/ `TLS HANDSHAKE FAILED`（`tls-handshake-failed`）/ `TLS DOWNGRADE BLOCKED`（`tls-downgrade`）、`ASK FAILED - NO SEARCH ENDPOINT`（提示设 `search_endpoint=` 于 `/etc/aos/net.conf`）、`FOLLOW FAILED - BAD INDEX`；`:grant`/`:release` spawn `/usr/bin/aos-caps … --for-rule … --actor desktop`，结果摘要作 note；
  - 键盘：F1–F3 切视图、PgUp/PgDn、Up/Down 历史、Enter 发送、Esc/Backspace；`EVIOCGRAB` 独占；evdev 读取在**独立线程 `aos-input`**（`poll(2)` 10ms 超时 + 排空各 fd → `mpsc::channel`），主循环 `poll_keys` 只 `try_recv` 非阻塞 drain（修 QEMU TCG 慢帧 evdev 缓冲溢出丢键）；
  - 状态文件 `/run/aos/desktop-status.txt`（`view= msgs= input_len= model= state= w= h= nonblack_pct= amber_px= snap= t=` 等，包 H1 起行尾追加 `reader_page= reader_pages= reader_chars= reader_cjk=`，包 H1.5 起再追加 ` reader_links= reader_missing=`，共 27 键）；`SIGUSR1` 写 P6 PPM 快照 `/run/aos/desktop-snap.ppm`；`--dump <out.ppm> [--size WxH] [--rot DEG] [--t SEC]` 离线渲染（`dump_line` 同样带 `reader_links= reader_missing=`）；
  - 实现：静态 crate `compositor/crates/aos-desktop`（Rust 1.91，依赖仅 `aos-ipc` + `libc`；包 H1.5 为 7,242,472 B `81ac26fc…b6f147` static-pie；**包 H2 起 7,244,480 B `a5ce01bb…c0892`，仅改 TLS 失败文案与 `:read` HELP 行**；**包 H2.5d 起改动态链接 PIE（源码零改动，渲染行为不变）：5,949,200 B `47f99aee…fb17`（较静态 −17.9%），NEEDED 白名单 {libgcc_s.so.1, libm.so.6, libc.so.6, ld-linux-x86-64.so.2}，rootfs 补严格链补建的 `usr/lib/libgcc_s.so.1`（1,387,416 B `893df06d…2483`，同源 GCC 15.2.0 + 严格 sysroot，Rust std 对 linux-gnu 无条件链 `-lgcc_s`、静态手段均不可去）**，`aos-tui` 等其余件仍 static-pie）；**字形图集 v3**（包 H1.5 起；`assets/atlas.bin` 4,201,032 B sha `f35879fe…c536f9`；H1 的 v2 为 2,518,647 B `6f39559c…1cab`，magic `AOSFNT02`）：ASCII 95 字形 × {14,18,26,40} 8bpp + **GB2312 全 7,445 字形（符号区 + 一级 + 二级，`range(0xB0,0xF8)`）× {18,26} 4bpp**（Noto Sans CJK SC，SIL OFL 1.1，`assets/atlas-LICENSE.txt`，`build/real-machine/gen-desktop-font-atlas.py` 可重放）；「渲」命中、「體」仍缺（繁体不在 GB2312）；`font.rs` 同 px 跨 face 回退，`canvas.rs` 缺字画空心 tofu 与 `cjk_glyphs` 计数；`reader.rs` 文本清洗/按列贪心折行/分页/`missing`/`find_page`；`display_text`/`ascii_reply` 放开 UTF-8（中文回执不再折叠为 `.`）。
- **`aos-tui`**（回退）：`:caps`/`:grant`/`:release`/`:notify`/`:mind`/`:approve` 等文本命令 + 包 H1 `:read <http(s)://url>` + 包 H1.5 `:ask <query>`（同步调 `aos-net read --actor tui --rule web`，`:ask` 用 `--query`；成功打印 stdout、失败打印 stderr 首行），同一 IPC；包 H1.5 为 2,527,232 B `01041c84…a02764`，**包 H2 起 2,527,296 B `e0b386d8…bbfb0`**（HELP 增 `:read <https://url>` 行）。
- **`aos-agent-chat`**：自然语言入口与回执（离线仍可执行目标/能力/回滚类命令）。
- **当前诚实边界**：中文显示覆盖 GB2312 全 7,445 字（包 H1.5 字模 v3；「體」等繁体、GBK 扩展区仍 tofu/不支持）；**无 IME**（桌面键盘仅 US ASCII，中文查询由 CLI `--query` 与 GBK 页面覆盖）；**HTTPS 已做到「能连真站」的最小闭环（包 H2）**——默认验真、系统 CA bundle（112 张）、失败文案与审计 `scheme=`、`tls-downgrade`；仍无 TLS 会话复用/证书自举报价/企业代理、无默认搜索引擎（出厂 `/etc/aos/net.conf` 仅注释，开箱 `:ask` 报 `no-search-endpoint`，须配 `search_endpoint=`）；GBK 仅 GB2312 7,445 码位（big5/扩展区/繁体 → `unsupported-charset` 或 U+FFFD）；解压截断时不做 CRC32/adler 校验；链接提取在 H2 下仍只收 http 链接、去重保首、≤64、无内联角标、无历史栈；cookie/POST/表单、JS/CSS/DOM、图片/视频/语音仍不支持；无鼠标指针（键盘驱动）、单显示器、无多窗口、fbdev 32bpp fail-closed。**包 H2 真机已实证（2027-01-01，`8ec3f60`，证据 11/11）**：pkgH2 写盘 → 严格链 `.102` 上线 → 系统 CA 访问真实 https 站点（qq/163/ifeng，gzip，`scheme=https`）→ 回环 fixture 契约矩阵（无租约 DENY、verify 20/62/64/10、handshake-failed、缺 CA fail-closed、`--cacert`/`AOS_NET_CAFILE`/默认 CA、RSA/ECDSA、https fetch/read、https resolve 模板）→ TUI `:ask`/`:read` 端到端 → 桌面 2560×1600 快照。真机边界：桌面交互键未驱动（无 `/dev/uinput`，由 QEMU `H2-D` + 128 单测覆盖）；`tls-downgrade` 真机未单测（QEMU 覆盖）；H1/H1.5 的 GBK 页面与桌面 `:follow/:find` 仍未单独在真机复测。**包 H1/H1.5 的独立真机实证仍未做**（真机 H2 轮顺带覆盖其 gzip/链接计数/resolve/TUI `:ask`/`:read` 路径）。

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
| `plan/<id>.plan` | `aos-plan` | 多步计划（tab 严格格式：`plan` 头行 + `step` 行；status=armed/running/done/failed/cancelled/rolled-back，步骤 ok/fail/skip 计数） | 跨重启可断点续跑；每步事件写 `plan.<id>.<event>` 账本行；桌面 `PlanSummary`/`PLAN` 行由 `aos-ipc` 只读解析 |
| `agent/` · `inference/` · `will/`（Rust 网关侧） | `aos-agent-runtime` / `aos-inference` | 运行期状态与日志 | — |

运行期（tmpfs/`/run/aos`）：

| 路径 | 写入方 | 用途 |
|---|---|---|
| `/run/aos/aos-core.sock` | `aos-core` | 统一 IPC（AgentPrompt/AgentReply/AgentModel/WillPatch/Subscribe…） |
| `/run/aos/body/{temp_c,hum_pct,body}` | `aos-body-bridge` | 身体遥测（120s 新鲜度门卫） |
| `/run/aos/desktop-status.txt` | `aos-desktop` | 桌面状态行（门禁与排障读） |
| `/run/aos/desktop-snap.ppm` | `aos-desktop`（`SIGUSR1`） | P6 PPM 屏幕快照 |
| `/run/aos/net/{last.out,last.err,last.url,last.links,caps.out,caps.err}` | `aos-desktop`（`aos-net`/`aos-caps` 子进程输出）；`aos-tui` 的 `:read`/`:ask` 直接走 stdout/stderr | 最近一次 `:read`/`:ask`/`:follow` 的正文、stderr（`NET_READ …`/`NET_ERR …`，`:ask` 前有 `NET_RESOLVE …`）、URL 原文（无换行；`:read` 在 spawn 前写，`:ask`/`:follow` 由 `--url-out` 成功后写）、链接表（包 H1.5 `last.links`，每行 `<idx>\t<url>`，`:follow` 读它选 URL）、`:grant`/`:release` 输出（门禁 `QEMU_H_LAST_URL_LEN`/`QEMU_H_LAST_ERR`/`QEMU_H15_*` 读） |
| `/etc/aos/net.conf`（rootfs 内，非 /run） | 管理员/运维（rootfs 注入，包 H1.5） | `search_endpoint=<搜索模板>`（`#` 注释与空行忽略；出厂文件仅注释、无生效行，1,303 B `38d97f8a…`）；`resolve` 模板优先级 `--search` > `AOS_NET_SEARCH` > 本文件；root:root 0644，清单第 30 行 |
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
`aos-caps discover`（读内建 + `aos-creg` 注册表 `/var/lib/aos/caps`，写 `manifest.jsonl` 与可用性）→ `resolve` → 用户/自然语言发起 `grant`（或 `grant-auto`）→ 写 `leases.jsonl` + `grants.jsonl` + 账本 `cap.grant.<cap>` → 动作执行前核对租约 → 用户说释放 → `release` → 删除租约 + 账本 `cap.release.<cap>`。

### F5 经验沉淀与技能生命周期（G4）
`will.jsonl` + `goal/events.jsonl` → `aos-distill --apply`（15s 周期）→ 归因成功/失败 → 写 `mind/experiences.jsonl` 与 `skills-drafts/<name>/SKILL.md` → 门①证据门（hold:attribution 等）→ 门②人工 `APPROVED`（TUI `:approve` / 桌面 `mind` 视图）→ 生效 Active → 若后续回归失败 → `INVALIDATED` + `retired` + 经验降权 → `distill.jsonl` 审计。**Active 后进入服役回流（包 G4）**：`reason="skill:<name>"` 的 WillPatch 归因到 `skillsvc.<name>` 服役 subject → frontmatter 计数（`service_success/service_failure/tasks/generalized`）→ 最近一次服役失败 → `hold:service`（直达路由停用）→ 再服役成功 → 自愈回 active；agent-chat 消费端经 `AOS_KNOWLEDGE_DIR`（默认 `/var/lib/aos`）读同一知识域。

### F6 配方受控演进与回滚（G8）
`aos-recipe apply`（改配方）→ 原子写 `recipe.conf` + 派生 `body.env` → 重启 `aos-body` → 验证 → 失败 → 自动恢复 `recipe.prev` → 写 `recipe.history.jsonl`（rollback）→ 人工可 `rollback` 回退。

### F7 换大脑（A4）
`/aos/models` 换权重 + `/etc/aos/inference/model-manifest.json` 更新 SHA → `systemctl restart aos-inference` → `--status`/`/health` 自校 → 桌面模型徽标更新。记忆、账本、规则、经验、技能全部不动；停用推理（mask）时其余服务与既有目标照常。

### F8 「查一下并讲清楚」：`:read` → 租约核对 → 审计 → 呈现（包 H1）
`aos> :read http://<host>/<path>`（桌面或 `aos-tui`）→ 桌面单 job 槽 spawn `/usr/bin/aos-net read --url … --actor desktop --rule web --out /run/aos/net/last.out`（先把 URL 写入 `/run/aos/net/last.url`）→ `aos-net` 向 `aos-caps` 核对租约 `web.read` → `web.read.<host>`：无租约 → `NET_DENY reason=no-lease …` rc=3 + 账本 deny 行（桌面 note `READ DENIED - NO LEASE - TYPE :grant web.read`，视图不变）；有租约 → GET（`http://` 或包 H2 的 `https://`；UTF-8/GB2312/GBK）→ HTML 清洗为文本 → stdout `<title>\n\n<body>` + stderr `NET_READ ok=1 …` + 账本 `web.read.ok` 行（失败 `web.read.err` 行，`NET_ERR reason=<slug>` rc=4）→ 桌面读回 `last.out` 进 `Reader` 视图（分页显示，状态行追加 `reader_page/reader_pages/reader_chars/reader_cjk`）→ 用户 PgUp/PgDn 翻页、Esc 回 Result；`aos> :grant web.read` 走 `aos-caps grant`（`cap.grant.*` 账本行，默认 `cap_actors` 含 `desktop`），`:release web` 走 `aos-caps release`（租约清零 + `cap.release.*` 账本行，再 `:read` 重新被拒，fail-closed）。

### F9 「查一下 · 接着看」：`:ask` / `:follow` / `:find` 流（包 H1.5）
`aos> :ask <query>`（桌面或 `aos-tui`；`aos-tui` 直接走 stdout/stderr）→ 桌面单 job 槽 spawn `/usr/bin/aos-net read --query <query> --actor desktop --rule web --out last.out --url-out last.url --links-out last.links`（**不预写** `last.url`）→ `aos-net resolve` 按 `--search` > `AOS_NET_SEARCH` > `/etc/aos/net.conf` 的 `search_endpoint=` 确定性映射为 URL（不联网/不查租约/不写账本；无配置 → `NET_ERR reason=no-search-endpoint` rc=4 → 桌面 note `ASK FAILED - NO SEARCH ENDPOINT`）→ 再走 `read` 全流程（租约 `web.read` → `web.read.<host>` → HTTP GET → gzip/deflate 解压 → UTF-8 或 GB2312/GBK 转码 → HTML 清洗 + `<a href>` 链接提取）→ stderr 依次 `NET_RESOLVE ok=1 url=… ms=…` 与 `NET_READ ok=1 … enc= charset= bad= links=` → 桌面 `finish_job` 读回 `last.out`/`last.links` → `reader_loaded(raw, host, links, font)` 进 `Reader`（host 行 `  LINKS <n>`，状态行 `reader_links= reader_missing=`）→ 用户 `:follow <n>`：桌面读 `last.links` 第 n 行取 URL，spawn `aos-net read --url <url> … --links-out last.links`（`JobKind::Follow`），成功替换当前阅读页；越界 → `FOLLOW FAILED - BAD INDEX`、无链接 → `FOLLOW FAILED - NO LINKS`（当前页不变）；完成判据用新页特征（如 `reader_pages>=2`），不用 `last.url`。`:find <text>` 用 `reader.rs` 的 `find_page` 查找并跳页（找不到页码不变）。搜索模板可为 `https://…`（包 H2 起），`read` 走 TLS 验真。

### F10 「连上真站」：`https` 取数流（包 H2）
`aos> :read https://<host>/<path>` 或 `:ask <query>`（`search_endpoint=https://…`）→ 与 F8/F9 同一 job 槽，`aos-net` 对 `https://` 启用 TLS：先按 `--cacert` > `AOS_NET_CAFILE` > `/etc/ssl/certs/ca-certificates.crt` 选 CA → 建 TLS 1.2+ 会话（DNS 名 `SSL_set1_host`+SNI；IP 字面量 `set1_ip_asc`）→ 默认验真链/主机名/有效期（无 skip-verify、不降级）→ 或成功进入 HTTP/HTML→文本 流程，或失败 `NET_ERR reason=tls-verify-failed detail=verify=<20|10|62|64>` / `tls-handshake-failed` / `tls-downgrade` rc=4 → 桌面按 `failure_note_for` 出 `TLS CERT UNTRUSTED` / `TLS CERT EXPIRED` / `TLS HOSTNAME MISMATCH` / `TLS VERIFY FAILED` / `TLS HANDSHAKE FAILED` / `TLS DOWNGRADE BLOCKED`；`NET_READ/NET_FETCH/NET_ERR` 行尾与 will 账本值均带 `scheme=https`；30x 跟随最多 3 跳，https→http 拒绝（`tls-downgrade`）、http→https 允许。

### F11 多步计划：解析 → 有序执行 → 验证 → 回滚/回流（包 G5）
`aos> 先…然后…再…最后…` → `aos-agent-chat` `extract_plan()` 确定性中文语序分段（2..=4 步、4 类动词映射、未知/歧义 fail-closed 回退 LLM）→ `Route::PlanRun` → `execute_plan()` spawn `aos-plan new --id <id> --title … --step …`（写 `/var/lib/aos/plan/<id>.plan`，账本 `plan.<id>.create`）→ `aos-plan run <id>` 顺序执行：`step_exec_once()` 按 kind 调 `aos-goald add` / `aos-core` WillPatch / `aos-recipe apply` / 写 `goal/notify.jsonl` → 每步 `verify` 谓词（`file-exists`/`goal-present`/`recipe-status`）判定，失败按 `retry` 重试、`onfail` 决定 abort/continue → 每步写 `plan.<id>.step<n>` 账本行 → 全 ok 则 `status=done`（`plan.<id>.done`），否则 `failed` 且余步 skipped。**分支**：`cancel` → `status=cancelled` + `plan.<id>.cancel`；`rollback` 逆序回退（goald remove / recipe rollback；notify 打印 `action=none (notify not reversible)`、skill-direct 只标记+审计）→ `status=rolled-back`；`run` 重跑跳过 ok 步（断点续跑，failed 修复后可继续）。**回流**：`skill-direct` 步写 `reason="skill:<真实技能名>"` 的 WillPatch → 与 G4 F5 服役回流同契约，被 `aos-distill` 归因到 `skillsvc.<name>`；notify 步进 `goal/notify.jsonl` 由桌面字幕带消费（真机 `NOTIFY: svc done`）。**呈现**：`aos-ipc` `load_plan_summaries()` 读 `<state>/plan/*.plan` → `PlanSummary.view_line()` → 桌面知识视图 `PLANS (n)` / `PLAN <id> <status> <ok>/<total>` 行 + `data_fingerprint()` 进度联动重绘。能力租约仍按 F4（`aos-caps`）逐次核对，不自动授权。

---

## 8. 能力模型、授权与安全边界

- **能力 = 系统原语的可发现封装**：manifest 声明能力名、可用条件；使用时须有租约；不存在「静默用能力」。**当前已入 manifest 的 16 项**（包 H1 起）含联网/内容类的 **`net.fetch`**（HTTP(S) 原始字节）与 **`web.read`**（HTTP(S) 网页正文→文本），均由 `aos-net` 提供、默认可用（`/usr/bin/aos-net` 可执行）；媒体/语音/呈现类能力（`media.*`/`audio.*`/`display.show`）仍待建（§11）。包 H1.5 的 gzip/deflate、GBK 转码、`resolve` 与链接提取、包 H2 的 https/TLS 均在现有 `web.read`/`net.fetch` 租约内，**未新增能力、未扩权**（manifest 仍 16 项，`aos-caps`/`aos-core` 未改；真机 `CAP_DISCOVER total=16 available=15`）。
- **授权**：`cap_actors`（默认 **`root,agent,desktop,tui`**，显式 `policy.conf` 可覆盖）限定可被授权的 actor；`max_leases` 限制并发租约；通道仅回环/私网（`notify-lan.json` 0600 root）。
- **联网能力边界（包 H1 / H1.5 / H2）**：`net.fetch`/`web.read` 只做 GET 单请求（`http://` 或 `https://`，TLS 1.2+ 默认验真、无 skip-verify；包 H1.5 起支持 gzip/deflate 解压与 GB2312/GBK→UTF-8、≤3 跳重定向、正文 ≤1 MiB、超时 10s；https→http 重定向拒绝 `tls-downgrade`、http→https 允许）；证书失败 `tls-verify-failed detail=verify=<20|10|62|64>`、握手失败 `tls-handshake-failed`、big5 → `unsupported-charset`、`br` → `unsupported-encoding`、坏压缩流 → `bad-encoding` 均 rc=4 fail-closed；CA 优先级 `--cacert` > `AOS_NET_CAFILE` > 系统 bundle（缺文件 fail-closed）；`resolve` 为纯确定性 NL→URL，不联网/不查租约/不写账本（模板允许 http/https）；`<a href>` 链接提取仅 `read`、仅收 http、去重保首、≤64；每次成功/失败/拒绝都在 `will.jsonl` 留痕（`net.fetch.ok|err`、`web.read.ok|err` 与 deny 行，不带 query，值带 `scheme=<http|https>`）。
- **执行**：`policy.conf` 的 actor + 命令前缀白名单、`max_exec_rules`、`max_rules_per_actor`、`max_exec_per_min`、超时（rlimit + 进程组）、重试上限与死信。
- **审计**：所有状态变更/触发/授权/投递落哈希链账本 `will.jsonl`；只追加；`WillRollback` 可回到上一 generation。
- **诚实边界**：`actor` 是 CLI/协议声明的身份，真实权限仍由状态目录属主与服务运行身份决定，不是内核级隔离；`aos-caps` 与 `aos-goald` 共享 `goal` 目录与 core socket；无 SELinux/AppArmor 级隔离。

---

## 9. 同一主体、不同身体（G7）

| 身体 | 构成 | 状态 |
|---|---|---|
| **x86_64 全量身体** | 自编 Linux 6.18.67 + systemd + 全部 L2–L5 服务；真机目标机（华为 MateBook E 2023，2560×1600） | 真机严格链已启动；TUI/推理/目标/能力/配方已真机实证，包 G5c 桌面 2026-12-25 真机实测（2560×1600 快照落证据）；**包 H2 真机 PASS（2027-01-01，`8ec3f60`，证据 11/11）**：真实站点 https 取数、TLS 失败契约、TUI `:ask`/`:read`、桌面 2560×1600 快照；包 H1 / H1.5 仍仅 QEMU 7.2 门禁 PASS（`0ac5b97` / `6980601`），其独立真机实证未做（H2 轮顺带覆盖 gzip/链接计数/resolve/TUI 路径） |
| **ESP32 / RV32IMC 最小身体** | 同一 `aos_core.c` + `aos_port.h` 薄移植层；`esp32_body.c` + `port_bare.c` + 板级 HAL（`board_qemu_virt.c`/`board_host.c`）；RV32 自建工具链（binutils 2.44 + GCC 15.2.0 + picolibc 1.8.6） | RV32 ELF 经 qemu-system-riscv32 `virt` 门禁 `BODY_RV32_RESULT: OK`；x86 仿真板经 `aos-body-sim` 接入 `/run/aos/body`；**真实 ESP32 硅片烧录与物理传感器未验证** |
| 手机 / 其他终端 | 远期；同一主体协议与账本格式；不做「同镜像刷所有设备」的虚假承诺 | 未开始 |

核心约束：`aos_core.c` 的 `nm -u aos_core.o` 只允许 `memcpy/memmove/memset/memcmp/strlen/strcmp/strncmp/vsnprintf`；核心不写死 POSIX。

---

## 10. 目标架构 × 当前实现对照（G1–G8）

| 目标 | 架构要求 | 当前状态（2027-01-02） |
|---|---|---|
| G1 自主可控 | 全链自举编译发布，Linux 源码可改可发布 | ✅ 自举到 systemd 255 + 6.18.67；严格链 ELF/tar 全自建；真机已启动 |
| G2 独立存在 | 不依附固定应用/窗口/模型 | 🟡 服务常驻、停 UI/停模型/重启后目标照跑已实证；桌面已成型（G5 夜航星图 + H1 READER + H1.5 字模 v3 与 `:ask/:follow/:find` + H2 TLS 失败文案与 https `:read/:ask`），但仍是键盘驱动（US ASCII，无 IME）的单屏控制台式体验，并非常态化多模态融合 |
| G3 持续记忆 | 身份、状态、目标、历史跨重启跨模型 | ✅ `/var/lib/aos` 持久 + 哈希链账本跨真机重启实证 |
| G4 知识成长 | 从自身经历获得、验证、积累、修正 | 🟡 账本→经验→技能草稿→审批→失效链路已建（QEMU 门禁）；经历来源仍以系统自身事件为主（H1 的取数/阅读经历已入账本，尚未单独归纳成技能） |
| G5 自主行动 | 授权内持续感知、决策、执行、验证 | 🟡 `aos-goald` 目标 + 传感器 + 动作 + 策略 + 通知出箱已建；**包 H1 起有可授权的 HTTP 取数/网页正文能力，包 H1.5 起补 gzip/deflate、GB2312/GBK、确定性 NL→URL（`resolve`）与链接提取「接着看」，包 H2 起 https 默认验真并能连真实站点**（`net.fetch`/`web.read`，QEMU 门禁 PASS，**H2 已真机 PASS（2027-01-01）**）；**包 G5 起补多步有序执行与计划级验证/回滚（2027-01-02 真机 PASS）**：`aos-plan` tab 严格 plan 文件 + 6 子命令 + 4 类步骤 + 3 类 verify + retry/onfail/断点续跑/cancel/逆序 rollback，`plan.<id>.<event>` 账本前缀、`PlanSummary` 契约与桌面 `PLAN` 行；agent-chat `extract_plan()` 确定性中文多步解析（2..=4 步，未知/歧义回退 LLM），`skill-direct` 步接 G4 服役回流零改动复用；QEMU R3 PASS、真机全生命周期/账本/https/桌面回归 PASS（见 §5.4.10 / F11 / §4.22）。**自然语言多步解析已于 2027-01-02 真机端到端实证**（IPC 注入 `AgentPrompt` → `PlanRun` → `aos-plan`，`p45fbd151` done，见 §5.4.10 与 F11）；仍缺默认搜索引擎（功能冻结不做）、IME、图片/视频/语音、AI 自主决定「查什么」的编排，且 `Pitfall` 优先会拦截含历史坑特征词的多步话术、只读安全审计发现 R1–R9 加固项待修 |
| G6 能力可塑 | 按需获得、组合、替换、卸载能力 | 🟡 能力清单（**16 项**，含 `net.fetch`/`web.read`；H1.5/H2 未扩权）/租约/授权/释放已建，默认 actor 含 desktop/tui；仍缺文件、媒体、呈现等系统原语 |
| G7 跨终端 | 同一主体适配不同身体 | 🟡 x86 全量身体 + RV32 最小身体门禁通过；真实 ESP32 未验 |
| G8 受控演进 | 改善自身且可审计可恢复 | 🟡 `aos-recipe` 参数级配方事务 + 账本回滚已建；取数/阅读的每次动作已入哈希链账本（H1.5 的 `resolve` 不写账本，`read`/`fetch` 照常入账；H2 起审计值带 `scheme=`）；内核/组件级重编自演进为长期方向 |

---

## 11. 包 H1 / H1.5 / H2 已交付（2026-12-28 / 2027-01-01，commit `0ac5b97` / `6980601` / `3e424f1`）与后续方向

**包 H1「查一下并讲清楚」最小闭环已交付**（`0ac5b97`）：把「感官与获取信息」第一阶段做成可授权、可审计的最小闭环——`net.fetch`/`web.read` 两个系统级取数能力（`aos-net`，走 `aos-caps` manifest/租约/授权/释放 + `aos-core` 账本）、桌面中文显示（字形图集 v2：GB2312 符号区 + 一级汉字 4,437 字）与 **READER 阅读第三视图**（F3，分页/翻页/Esc）、`:read`/`:grant`/`:release` 命令、`aos-tui :read`、以及 H-D 丢键修复（`aos-input` 独立输入线程）。状态：**单测 113+2 passed、QEMU 7.2 门禁 `STRICT_INF_QEMU_RESULT: OK`（`QEMU_H_*` H-C/H-D 全过，证据 10/10 自校）、pkgH1 tar `c522ae25…`（93,163,520 B，1290 成员，41+4 清单）**；**真机 H1 实证 BLOCKED（未验证）**。详见 [`PROGRESS-REPORT.md`](../PROGRESS-REPORT.md) §4.16。

**包 H1.5「查一下 · 接着看」已交付**（`6980601`）：在 H1 之上把「查一下并讲清楚」推进到「读得懂真实 http 页面、能接着看下一条」——`aos-net` 增自包含 gzip/deflate 解压（RFC1951/1952/1950）、GB2312/GBK→UTF-8（7,445 码位）、确定性 NL→URL `resolve`（模板优先级 `--search` > `AOS_NET_SEARCH` > `/etc/aos/net.conf` 的 `search_endpoint=`，出厂仅注释；不联网/不查租约/不写账本）与 `<a href>` 链接提取（`--links-out`，仅 http/去重保首/≤64）；桌面字形图集升 **v3**（GB2312 全 7,445 字，「渲」命中）、READER 增 `:ask <query>`/`:follow <n>`/`:find <text>` 与状态行 `reader_links=/reader_missing=`（27 键）、host 行 `LINKS <n>`；`aos-tui :ask`；**不扩权**（`aos-caps`/`aos-core` 未改，仍 16 项）。状态：**单测 121+5 passed、QEMU 7.2 门禁 `STRICT_INF_QEMU_RESULT: OK`（`QEMU_H15_*` 全过，证据 14/14 自校）、pkgH15 tar `065823ff…`（94,904,320 B，1291 成员，42+4 清单）**；**真机 H1/H1.5 实证均未验证**（真机 `.102/.113` 离线，未写盘 pkgH15、未真机取数/阅读/拍屏）。详见 [`PROGRESS-REPORT.md`](../PROGRESS-REPORT.md) §4.17。

**包 H2「连上真站」HTTPS 最小闭环已交付**（`3e424f1` 实现 + `62f63fa` QEMU 门禁证据 34/34 + `7c7e75c` 写盘脚本 CA sha 拼写修复 + `8ec3f60` 真机证据 11/11）：`aos-net` 静态链接严格链自编 OpenSSL 3.5.10（`NEEDED` 仍仅 `libc.so.6`）、默认验真（链+主机名+有效期，无 skip-verify）、CA 三级优先级、`verify=20/10/62/64`、`tls-handshake-failed`、`tls-downgrade`、`scheme=` 审计、https resolve 模板；系统 CA bundle 167,431 B/112 张进 rootfs（清单 43 项）；桌面 TLS 失败文案与 NO SEARCH ENDPOINT 指引、TUI HELP `:read https`；**QEMU 7.2 门禁 PASS（`QEMU_H2_*`，最终脚本 `5b6552a9…`，`AOS_QEMU_CPU` 默认 `max,-adx` 避开 TCG ADX/BMI2 RSA 缺陷）**；**真机 PASS（2027-01-01）**：真实站点 qq/163/ifeng https 取数（gzip，`scheme=https`）、回环 fixture 契约矩阵全过、账本 `LEDGER_VERIFY_PASS entries=53`、TUI https `:ask`/`:read`、桌面 2560×1600 快照。诚实边界：真机桌面交互键未驱动（QEMU 覆盖）、`tls-downgrade` 真机未单测（QEMU 覆盖）、H1/H1.5 独立真机实证仍未做。详见 [`PROGRESS-REPORT.md`](../PROGRESS-REPORT.md) §4.18。

**包 H2.5d「桌面改动态链接二进制」已交付**（`a5d0316` 实现 + `cdde633` flash 门卫修复 + `22ad0e9` 真机证据）：按用户要求把 `aos-desktop` 从 static-pie 改为动态链接 PIE（源码零改动、像素渲染形态不变，`--dump` 两尺寸自检过）：`build-desktop.sh` 去 crt-static shim；Rust std 对 linux-gnu 无条件链 `-lgcc_s`（静态手段三轮实验均不可去）→ 严格链同源补建 shared libgcc（`build-libgcc-shared.sh`，产物 `libgcc_s.so.1` 1,387,416 B `893df06d…2483`，NEEDED 仅 libc，进 rootfs `usr/lib/`）；**动态桌面 5,949,200 B `47f99aee…fb17`（较静态 −17.9%）**、NEEDED 白名单 {libgcc_s, libm, libc, ld-linux}（禁 libstdc++）；清单 43→44 项（pkgH2.5d tar `8f2848e3…ce2fb`，1295 成员）；QEMU 门禁 PASS（H2 段 rot 判定改轮询避开 TCG 渲染饥饿）；**真机 2027-01-01 PASS**（写盘 `TUI_FLASH_DONE` → 动态桌面自转 rot 297→355→52 → 2560×1600 快照全要素 → https 回归 `status=200 scheme=https`；双清单 44/44+4/4）。`aos-tui` 等其余件仍 static-pie（未点名不动）。

仍未交付、按顺序推进：

1. **H1 / H1.5 独立真机实证（剩余）**：H2 真机轮已顺带覆盖 `aos-net` gzip/链接计数/resolve/`TUI :ask/:read` 与桌面出帧；仍缺 GBK 真机页面、桌面 `:grant web.read`→`:read`/`:ask`/`:follow`/`:find` 交互拍屏（桌面只读 evdev 键盘，真机无 `/dev/uinput` 无法无人值守注入）；可在真机接物理键盘或后续增加测试注入通道后补。
2. **功能冻结（2027-01-01，用户拍板「更激进精简」，不做庞大 Linux）**：原 H2.5 计划项「默认搜索引擎 + 桌面 IME/拼音输入」**不再做**——已实现部分存档于 `wip/pkg-h25-feature-freeze` 分支（`ac7de62`：h25a 默认搜索 cn.bing HTML + `:links`/历史栈、h25b 拼音 IME Unihan 403 音节、h25c Bing RSS 端点），真机回写 pkgH2 基线；cookie/POST、GBK 扩展区/big5、TLS 自举报价、媒体能力等保持不做/未排期。
3. **主体能力路线（冻结后的主线，按序）**：
   - **G6 能力热插拔（地基）✅ 已交付（2027-01-01，真机 PASS，见 §5.4.4）**：能力注册表（manifest 运行时注册/注销）、「配方=产物=运行时」一致性的能力安装事务（衔接 `aos-recipe` 回滚）、能力与授权租约/账本联动、与 `aos-distill` 技能沉淀衔接——让系统能力不再只能整包重刷 rootfs 才能增删。
   - **G4 知识服役回流/泛化 ✅ 已交付（2027-01-01，真机 PASS，见 §5.4.6）**：技能服役归因（`skillsvc.<name>` 独立 subject）、frontmatter 服役/泛化计数、`hold:service` 降级与自愈状态机、agent-chat 知识域错位修正（`AOS_KNOWLEDGE_DIR`）。
   - **G5 目标执行器 ✅ 已交付（2027-01-02，真机 PASS，见 §5.4.10 / F11）**：`aos-plan` 多步计划执行器（tab 严格 plan 文件、6 子命令、4 类步骤、3 类 verify 谓词、retry/onfail/断点续跑/cancel/逆序 rollback、skill-direct fail-closed）、`plan.<id>.<event>` 账本白名单、`aos-ipc` `PlanSummary` 契约与桌面 `PLAN <id> <status> <ok>/<total>` 行 + fingerprint 重绘、agent-chat `extract_plan()` 确定性中文多步解析与 `execute_plan()` 落地执行、**G4 `aos-distill` 零改动复用服役归因**（`skill:<真实技能名>`）；单测 9 组 + Rust 四 crate 294 PASS + QEMU R3 门禁 PASS（pkgG5 tar `5b90e426…9829` 100,853,760 B / 1297 成员 / 46+4 清单）+ 真机 4 件 ELF 文件级增量替换全生命周期实证（正例/负例/cancel/skill-direct/`plan.*` 16 行/账本 entries=38→42/桌面两帧自转字幕带 `NOTIFY: svc done`）。**冻结路线三包（G6→G4→G5）至此全闭环**；其后「上线前全检」加固 T02（2027-01-02，QEMU + 真机 PASS）把 R1/R2/R3+R8 安全加固 `aos-plan`（`918f3b19…2ee0`）与 unit 双进程修复（`8c966a60…342`）部署上线，重打 tar sha `479323db…dd6a`，QEMU 新增 10 项 `QEMU_G5H_*` 断言、真机 kill 子进程验证整对重启且 E2E 不回归（证据 `evidence/2027-01-02/qemu-g5-hardening/`、`real-machine-g5-hardening/`）。详见 [`PROGRESS-REPORT.md`](../PROGRESS-REPORT.md) §4.22 / 0h6。
4. **同时补的债**：凭据轮换（`SECURITY-ROTATION.md`）、物理键盘真人按键二次拍屏、`docs/VISION.md` 旧定位表述同步（待用户确认）。

---

## 12. 非功能约束与质量门

- **fail-closed**：fbdev 只接受 32bpp 且 RGB 三通道 length=8，位域偏移逐字段校验；能力/授权未知即拒；账本白名单外路径拒写。
- **静态产物**：严格链 ELF 为 static-pie 或仅依赖 glibc（`readelf -d` NEEDED 自检）；Rust 侧依赖仅 `aos-ipc` + `libc`（桌面）；**`aos-net` 自包 H2 起静态链接两件严格链自编 OpenSSL 静态库（`libssl.a`/`libcrypto.a`，`NEEDED` 仍仅 `libc.so.6`，rootfs 无动态 libssl/libcrypto/openssl 可执行）**。**唯一例外（包 H2.5d 起）**：`aos-desktop` 为动态链接 PIE（用户要求的动态二进制像素渲染），其 NEEDED 限定白名单 {libgcc_s, libm, libc, ld-linux}、禁 libstdc++，由 `build-desktop.sh` 构建门禁 + flash 门卫（宿主无 readelf 时用 staging `ld-linux --list` 回退，fail-closed）双向把关；对应共享库 `libgcc_s.so.1` 为严格链同源补建产物并纳入 44 项清单逐字节校验。
- **证据**：每包在 `build/real-machine/evidence/YYYY-MM-DD/<pkg>/` 落结果 + `EVIDENCE.SHA256SUMS` 自校；地址脱敏 `192.0.2.x`，凭据不打印。
- **门禁三层**：单测/构建机单测 → QEMU 7.2 TCG 严格链门禁（`STRICT_INF_QEMU_RESULT: OK`）+ RV32 QEMU 门禁（`BODY_RV32_RESULT: OK`）→ 真机实证；任何一层未过不得写成 PASS。包 H1 即此口径：单测 113+2、QEMU `QEMU_H_*` 全过、**真机 H1 未过（BLOCKED）故只能写「QEMU 门禁 PASS + 真机 H1 BLOCKED」**。包 H1.5 同口径：单测 121+5、QEMU `QEMU_H15_*` 全过、**证据 14/14 自校、真机 H1/H1.5 独立实证未做，只能写「QEMU 门禁 PASS + 真机未验证」**。包 H2 口径：单测 desktop 128 / tui 6 / `test-aos-net` 25 项 / `test-aos-caps` PASS、QEMU `QEMU_H2_*` 全过（脚本 `5b6552a9…`、证据 34/34 自校）、**真机 2027-01-01 实测 PASS（`8ec3f60`，证据 11/11 自校）**，边界见 §5.5 与 PROGRESS-REPORT §4.18。
- **回退**：镜像写盘保留上一份 rootfs 目录；`BootNext` 一次性不改 BootOrder；账本 `WillRollback`；配方 `recipe.prev`。
- **资源**：真机 p7 余量需过空间门卫（pkgH2 写盘实测可用 143,584K + 回收旧备份 319,860K = 463,444K ≥ 需 450,862K，余量约 12M）；模型单份落盘；推理 RSS≈487MiB。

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
- 包 H1 落地与证据：`PROGRESS-REPORT.md` §4.16、`build/real-machine/evidence/2026-12-26/pkg-h1-qemu/`（QEMU `QEMU_H_*`，10/10 自校）、`build/agent-core/{aos-net.c,build-net.sh,test-aos-net.sh}`、`compositor/crates/aos-desktop/src/{reader.rs,font.rs,input.rs}`、`compositor/crates/aos-desktop/assets/{atlas.bin,atlas-LICENSE.txt}`
- 包 H1.5 落地与证据：`PROGRESS-REPORT.md` §4.17、`build/real-machine/evidence/2026-12-28/pkg-h15-qemu/`（QEMU `QEMU_H15_*`，14/14 自校）、`build/agent-core/{aos-net.c,aos-gbk-table.h,gen-gbk-table.py,test-aos-net.sh}`、`build/real-machine/net.conf`、`compositor/crates/aos-desktop/src/{font.rs,reader.rs,state.rs,views.rs,main.rs}`、`compositor/crates/aos-tui/src/main.rs`
- 包 H2 落地与证据：`PROGRESS-REPORT.md` §4.18、`build/agent-core/{aos-net.c,aos-tls-fixture.c,build-tls-fixture.sh,tls-pin.txt,h2-certs/}`、`build/real-machine/ca-certificates.crt`、`build/real-machine/evidence/2026-12-31/pkg-h2-qemu/`（QEMU `QEMU_H2_*`，34/34 自校）、`build/real-machine/evidence/2027-01-01/real-machine-h2/`（真机实证，11/11 自校）

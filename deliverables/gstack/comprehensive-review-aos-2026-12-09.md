# AOS 综合评审：产品方案 + 设计系统 + 功能评估

**日期**：2026-12-09
**场景**：产品评审 → 设计系统落地 → 功能评估（盘点/价值/代码质量/QA 四维度）
**参与成员**：产品评审员（CEO/设计/工程/DX 评审）+ 设计顾问（设计系统）+ 调查员（代码质量健康）+ QA 与发布（功能测试评估）
**主理人**：沽思航（Gu）· 软件工坊 CEO

---

## 📌 TL;DR（执行摘要）

- **整体结论**：🟡 **条件 Go（仅限已知良机内测）**；🔴 **No-Go（公开发布）** —— 产品叙事成立、工程质量在个人自研中属上游，但「工程完成度高、用户验证度低」是当前最大矛盾。
- **阻塞项数量**：3 个 P0 硬阻塞（Agent 闭环靠替身、安装器真机未闭环、Agent 授权/预算治理不可信）。
- **四方共识**：证据「密度高但类型软」—— 单测与替身充分，真正决定「能否开机、Agent 能否被约束」的路径几乎全靠 VM 热部署与 IPC 注入代替。
- **设计系统**：已双交付落盘（`docs/design/aos-design-system.html` + `AOS-DESIGN-SYSTEM.md`），令牌化与真实数据优先已固化为契约。
- **下一步**：1.2 收窄到三件事（做实副驾闭环 / 安装器真机闭环 / DECK-02 v3 落地），砍边缘功能，补 8 项发布前必测。

---

## 🎯 核心结论卡片

| 项目 | 内容 |
|------|------|
| Go / No-Go | 🟡 条件 Go（内测）/ 🔴 No-Go（公开发布） |
| 严重度分布 | 🔴 3 / 🟠 7 / 🟡 4 / 🟢 7 |
| 关键行动项 | 12 条（P0×4 / P1×6 / P2×2） |
| 健康度量化 | QA 52/100；代码质量 6.9/10（类型 8、测试 6） |
| 建议负责人 | 老道（产品与真机）+ 工程负责人（协议/测试）+ 设计顾问（令牌落地） |
| 设计实现稿 | 活样板 HTML 44KB + 规范 MD 13KB，双分辨率验证通过 |

---

## 1. 各成员核心结论

### 🔍 产品评审员（产品方案 + 功能盘点/价值取舍）
- 核心判断：**条件 Go**。「整机产品 + Agent 第一入口」叙事成立，对 Omarchy 差异化清晰（自研合成器 + 不可变底座 + Agent 一等公民；照搬其引导校验纪律而非 Limine/UKI）。但闭环靠替身 CLI/curl、真机仅一台、授权模式与开源定位冲突。
- 功能盘点坐实「已实现 ≠ 已验证」：30+ 功能中，Agent 主线（对话/用量/授权/预算）与网络/安装真机项证据最软；给出核心留存 / 辅助保留 / 建议冻结砍掉三类取舍。
- 关键建议：1.2 只做三件事——做实副驾闭环、安装器真机闭环、DECK-02 v3 落地；冻结星图人格、资讯流、glance、多余主题、语音等「Omarchy 式美化惯性」。

### 🎨 设计顾问（设计系统落地）
- 核心判断：设计令牌体系可成为全 Shell 的统一视觉契约，且**品牌信号色与主题强调色必须分层**。
- 关键建议：`signal=#ffa028` 为恒定 out 属性，只表示「Agent 活动」；`accent` 由主题包注入（tokyo-night 为蓝 `#7dcfff`），只用于主题化选中态。换主题时 Agent 六态编码不变。
- 交付：活样板 + 规范双文件，已用真实浏览器在 2560×1600 与 1366×768 双分辨率核验无溢出。

### 🔧 调查员（代码质量健康）
- 核心判断：**6.9/10**，工程质量在「个人高强度自研」中属上游——错误处理干净（生产仅 1 处 `.unwrap()`）、协议集中、安装器测试扎实；短板不是写得烂，而是**验证闭环不足 + 规格失同步 + 边缘功能摊薄主线**。
- 关键发现：28 个 crate 中 11 个零测试（含 PAM FFI 的 `aos-lock` 风险最高）；IPC 规格漂移严重（spec 8/8 vs 代码 47/67，109 个 `String` 弱类型）；DRM 冻结超时兜底仅「已修待验证」。
- 总评原话保留：「真正的短板不是写得烂，而是验证闭环不足与文档/规格失同步。」

### ✅ QA 与发布（功能测试评估）
- 核心判断：**No-Go（公开发布）/ 条件 Go（已知良机内测）**，健康度 52/100（单测编译 85、VM 灰度 70、真机 25、回归防护 40）。
- 关键发现：P0 未验证路径三条——「装得上但起不来」「Agent 授权越权」「预算口径不准」；三项已知缺陷（终端首字符丢失 / Super+V 叠层 / HiDPI 点击路径）无回归用例。
- 关键建议：发布前必补 8 项测试；严禁 `ostree admin unlock --hotfix`（已有两个 BLS 条目全挂的教训）；回滚预案保留 staging.bak-preshlabel、ESP `.aosbak`、rescue 菜单与 SSH。

---

## 2. 综合审查发现（四方去重合并，按严重度排序）

| # | 严重度 | 类别 | 位置/证据 | 问题描述 | 建议 | 来源 |
|---|--------|------|-----------|---------|------|------|
| 1 | 🔴 | 验证 | M7/M14/M16 验收记录 | Agent 对话/授权/预算/用量全靠替身 CLI+curl + IPC 注入，真实 OpenCode 任务与额度未复跑；「Agent 第一入口」是叙事非事实 | 真机跑真实任务，覆盖 ask/once/deny/read-only + 写与 webfetch 越权尝试 | 产品+QA+盘点 |
| 2 | 🔴 | 发布 | spec §7.3 / T8-T9 / known-issues #7,#12 | 安装器 V2 华为真机未跑通、Secure Boot 与并存安装未验；12-06 真机重装后 30+ 分钟黑屏**未定性**（两种可能未区分：① setup 卡在 KMS 图形向导；② 已进 AOS 但 i915 DSI 黑屏 + sshd 在 Enforcing 下挂、relabel 未生效），需回 Windows 只读挂 AOSSTAGE/AOSBOOT 读 `aos-setup-diag.log`/owner.conf/boot report 取证；「能否装得上」未闭环 | 先定性 12-06 黑屏；华为全流程 + Secure Boot 至少一机型通过后再谈发布 | QA+产品+盘点 |
| 3 | 🔴 | 安全 | `aos-agent-chat/src/main.rs:759,812-821` / M14/M16 | 预算汇率 `USD_CNY=7.2` 硬编码为源码常量（注释自承「近似、只用于上限提醒」），改汇率需重编译且不参与结算；read-only 白名单含 webfetch/websearch，存在 prompt-injection 越权；本地模型二次授权未复现 | 汇率改为可配置并参与结算；收窄只读白名单；授权矩阵真机验证 | 产品+QA+调查员 |
| 4 | 🟠 | 商业 | README 许可段 | PolyForm NC 排除公司/商业内部使用，与「开源整机产品」规模化目标冲突 | 先定商业模式（产品/授权/社区+企业版）再谈生态 | 产品 |
| 5 | 🟠 | 架构 | compositor/spec.md:252-284 vs proto.rs | IPC 规格漂移 8/8 vs 实际 47/67；109 个 `String` 字段靠运行时比较；spec 失去契约价值 | 把字符串枚举重构为 Rust enum，自动生成/同步 spec | 调查员 |
| 6 | 🟠 | 稳定性 | known-issues #2 / backend/drm.rs | 合成器 2.5h 冻结、page-flip 丢失永久停帧的超时兜底「已修待验证」 | 长挂机验证并固化，影响面全屏 | 调查员 |
| 7 | 🟠 | 验证 | known-issues #11,#12 | SSH SELinux relabel 代码已入库、镜像已发，但真机重装卡黑屏未验证；靠 `enforcing=0` 苟活 | 真机重装验证 relabel，去掉 cmdline 兜底 | 调查员+QA |
| 8 | 🟠 | 范围 | ROADMAP / 功能盘点 | 28 crate / 3.5 万行、21+ 二进制，星图人格/资讯流/glance(1052行)/8 套主题与主线弱相关 | 冻结边缘功能，主题收窄至 2-3 套 | 产品+盘点+调查员 |
| 9 | 🟡 | 测试 | 11 个零测试 crate | `aos-lock`(PAM FFI)/`aos-control`/`aos-notifyd` 等零单测，28 crate 中 11 个空白 | 优先给含 FFI 与核心交互的 crate 补测 | 调查员 |
| 10 | 🟡 | 回归 | `keybindings.rs:121-123` / `input.rs:405` / `launch.rs:293-307,534-544` / ROADMAP:404 | 终端首字符丢失（ROADMAP:562）、HiDPI 点击路径两项无回归用例，M16 设置区仅 IPC 替代。**Super+V 连按叠层（代码层确定成立）**：`Super+V` → `Action::ClipboardPanel`（keybindings.rs:121-123 注释明写）→ `input.rs:405` → `spawn_clipboard()` → `spawn_helper()`（launch.rs:293-307）`command().spawn()` 后**无条件** `helpers.push(child)`，无 try_wait/kill toggle；`retain_mut()`（:534-544）只回收已退出子进程（"尸体回收"非"已存在则关闭"）。ROADMAP:404 与 compositor/tasks.md:777 均记载此缺陷。属**同一抽象层语义不一致**：`toggle_launcher()`(:313-326)/`toggle_agent_panel()`(:438-462) 有完整 toggle，唯 clipbard/screenshot 等 `spawn_helper()` 类无（注：调查员一度误引 Super+A 的 `toggle_agent_panel()` 称不成立，已撤回，以此为准） | 为终端首字符、HiDPI 点击、Super+V 三项建端到端用例；给 `spawn_helper()` 增加按 binary 名幂等/toggle 语义 | QA+产品+调查员（更正已统一） |
| 11 | 🟡 | 一致性 | theme.slint vs tokyo-night.toml；theme.rs:419-445 | 令牌口径（琥珀 signal vs 蓝 accent）与主题命名口径（slug vs "Deep Field"）不一 | 按设计系统规范分层；统一主题命名 | 设计+调查员 |
| 11b | 🟠 | 发布闸门 | `build/verify-image.sh:19`；ROADMAP M10 / 2026-11-18 | **版本口径漂移 + 镜像校验伪绿**：VERSION=2.0、DEVELOPMENT.md/guide.md 与真机镜像 tag `2.0-sshlabel` 均已进 2.0，但 ROADMAP/固定镜像 `os:1.1` 停在 1.1/1.2；`verify-image.sh:19` 有且仅有一行版本相关内容 `echo "== 版本 =="; cat /usr/lib/aos-release`，**只打印、不比对**（fail 标志 :18/:151 不受版本影响），故「镜像内部自洽但实际是旧版本」能通过校验。M10 已发生过真实误判：`SKIP_SHELL_BUILD=1` 复用旧 `build/shell/`，镜像实为 M9 二进制却校验通过（ROADMAP 原文直写「verify-image.sh 不校验版本」）—— 从代码推断升级为历史故障。伪绿比红灯更危险 | 统一版本口径（明确最后发布版 vs 开发中版）；`verify-image.sh` 断言 AOS_VERSION=VERSION 且 shell 二进制 md5 一致，加陈旧 shell 负向测试 | 产品+调查员+QA |
| 12 | 🟢 | 亮点 | validate_boot / engine.rs | 把「能不能启动」变成安装期断言，避免产出「装完起不来」的系统 | 保持并扩展到真机校验 | 产品 |
| 13 | 🟢 | 亮点 | 代码审计 | 生产代码仅 1 处 `.unwrap()`、0 TODO/FIXME、协议集中于 aos-ipc | 保持纪律，把债从台账逐步搬进代码可见处 | 调查员 |
| 14 | 🟢 | 亮点 | 安装器 108 项测试 | 覆盖引导链修复，质量明显高于 shell 层 | 作为回归基线延续 | 调查员 |
| 15 | 🟢 | 亮点 | 观察/授权/接管四红线 | 观察需授权 + 全屏自动勿扰 + 随时接管 + 预算封顶的产品原则清晰 | 固化为设计系统视觉契约 | 产品+设计 |
| 16 | 🟢 | 亮点 | 设计系统双交付 | 令牌唯一来源、真实数据优先、六态编码已落为可执行契约 | 在 1.2 UI 工作中强制引用 | 设计 |
| 17 | 🟢 | 亮点 | `aos-agent-panel/src/settings.rs:76-92`、`aos-agentd/store.rs:242/usage.rs:126/config.rs:327` | 配置落盘正面样本：`copilot.json` 用临时文件 + 0600 权限 + `fs::rename` 原子写防半写损坏；aos-agentd 多处一致采用 tmp+rename 并带 `with_context` 错误上下文，明显比 shell 层裸写稳健 | 把该模式推广到其余配置写入点 | 调查员 |

---

## 3. 设计实现稿（设计 + 前端场景专属）

| 文件 | 说明 | 验证 |
|------|------|------|
| `docs/design/aos-design-system.html` | 单文件自包含活样板（44KB，9 章节）：22 项色彩令牌、信号色/强调色分工、字体尺寸、基础组件、任务卡/设置/通知卡、Agent 六态、危险二次确认、真实数据/空态、Slint 降级映射 | 真实浏览器双分辨率截图核对，1366×768 缩放 48%、各栏 overflow=0 |
| `docs/design/AOS-DESIGN-SYSTEM.md` | 规范文档（13KB，9 节）：CSS ↔ Slint Theme 全令牌对照、组件 API、六态编码表、危险确认规则、降级映射、验收清单 | 与 `theme.slint` 令牌逐项对齐 |

**关键设计决策**：
- 零硬编码色值经脚本审计：`:root` 之外无颜色字面量，派生透明度全走 CSS 变量（对应 Slint `Theme.x.with-alpha()`）。
- Agent 六态按 `compositor/spec.md §28.2` 真实 mode 编码（idle/observe/busy/waiting/paused/manual + error 异常态），danger 全局只表达危险/拒绝/异常。
- 顺带发现两处现网差异并写入 MD §4「1.2 对齐项」：`bar.slint` 状态文案三元链缺 `observe` 分支（会显示「空闲」）、状态点未让 `paused` 用 muted —— 建议 1.2 一并修。

---

## ✅ 行动清单

| # | 行动 | 负责方 | 紧急度 | 期望完成 |
|---|------|--------|--------|---------|
| 1 | 华为真机全流程：EXE 准备→live→安装→重启，无 `no such device`、无需手动 cryptsetup | 老道（真机） | P0 | 发布前 |
| 2 | Secure Boot 开启 + 并存安装 + Windows 启动项存活；定性 12-06 重装黑屏 | 老道（真机） | P0 | 发布前 |
| 3 | 真实 OpenCode 任务闭环：ask/once/deny/read-only 授权矩阵 + 写与 webfetch 越权尝试，越权=0 | 老道 + 工程 | P0 | 发布前 |
| 4 | 预算口径修正（真实用量累计/跨天清零/并发账本），到额拒单且可追溯 | 工程 | P0 | 发布前 |
| 5 | 统一版本口径（VERSION=2.0 vs ROADMAP 1.1/1.2），明确最后发布版与开发中版；`verify-image.sh` 加版本断言 + shell 二进制 md5 比对 + 负向测试 | 工程 | P1 | 发布前 |
| 5b | 确定商业模式（产品/授权/社区+企业版），消解 PolyForm NC 与开源定位冲突 | 老道 | P1 | 1.2 规划期 |
| 6 | IPC 字符串枚举重构为 Rust enum，同步/自动生成 spec（47 Request / 67 Event） | 工程 | P1 | 1.2 |
| 7 | 长挂机验证 DRM 冻结超时兜底；真机闭环 SSH relabel 并去掉 `enforcing=0` | 工程 | P1 | 1.2 |
| 8 | 冻结边缘功能（星图/资讯流/glance/语音/多余主题），主题收窄至 2-3 套 | 老道 | P1 | 1.2 |
| 9 | 给 `aos-lock`/`aos-control`/`aos-notifyd` 补单测；补三项回归用例（首字符/Super+V/HiDPI 点击）；给 `spawn_helper()` 增加按 binary 名幂等/toggle 语义 | 工程 | P2 | 1.2 内 |
| 10 | 设计系统落地到 DECK-02 v3 三块 UI，修 `bar.slint` observe 分支与 paused 色 | 设计 + 工程 | P2 | 1.2 |
| 11 | 发布目录完整性闸门：清单内全部文件（root.img.zst/boot.tar.zst/esp.tar.zst/SHA256SUMS/staging.json）逐个 HTTP 200 + `sha256sum -c`，移除 esp.tar.zst 时闸门必须失败（12-06 曾 404） | 工程（发布链） | P1 | 发布前 |

**发布前必补 10 项测试**（QA 给出，含环境/判据）：华为全流程 / Secure Boot+并存 / 故障注入 / BLS 前缀遗留 / 授权矩阵 / 预算累计 / 双分辨率点击路径 / 三项回归 / **镜像版本一致性** / **发布目录完整性**。

> 版本口径统一是上述 #9/#10 两项闸门的前提——`verify-image.sh` 的版本断言需要以统一后的 VERSION 为可比基线。

**回滚预案**：发布目录保留 `staging.bak-preshlabel`；ESP `.aosbak` + Windows 恢复点；F12 → Windows Boot Manager；**严禁 `ostree admin unlock --hotfix`**；二进制走 `/var/lib/aos` + drop-in；保留备份内核与 AOS rescue（safe graphics/text）+ SSH。触发条件：`no such device` / 黑屏 / 授权失效 → 回退 1.1。

---

## ⚠️ 待完善 / 已知局限

- 本机无 QEMU 进程、无真机连接，QA 评估是对一手验收证据的审阅，**未实际执行任何测试**；所有真机项需老道在华为 MateBook 上补跑。
- 代码质量仅按可得两项（类型安全、测试）加权，**未跑全量 clippy、未量化死代码**；首次评估无趋势基线。
- git 仅 35 commits，主体在 `888c926` 一次性入库，细粒度历史在仓库外，无法做提交级趋势回顾。
- 设计系统活样板用 transform scale 自适应，产品 Slint 界面仍需按 `root.width/height` 比例独立实现（spec 已给出映射，但需逐界面验证）。
- QA 的 Go/No-Go 与产品评审的「条件 Go」口径差异：本报告取严者作为公开发布结论，内测可条件放行。

---

## 📚 成员产出索引

- **产品评审员**（产品方案评审 + 功能盘点/价值取舍）：条件 Go；三 P0 阻塞；功能成熟度矩阵 + 核心/辅助/冻结三类取舍 + 真机缺口表
- **设计顾问**（设计系统落地）：活样板 + 规范双交付；signal/accent 分层；六态编码；双分辨率验证
- **调查员**（代码质量健康）：6.9/10；28 crate/11 零测试；IPC 漂移；TOP5 技术债；P0/P1/P2 排序
- **QA 与发布**（功能测试评估）：No-Go/条件 Go；52/100；覆盖矩阵；P0 三条未验证路径；8 项必补测试 + 回滚预案

---

> 本报告由软件工坊 AI 协作生成，关键决策请由工程负责人复核。

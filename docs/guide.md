# AOS 使用手册

> 配图全部是 AOS 实际运行时的屏幕抓图（AOS 2.0.0，M13 夜间构建；标注 1.1 的几张取自同布局的早期构建）。
> 示例账户 `amy` 是测试机账户，真机安装时由你自己设定。

AOS 的界面不按「任务栏 + 开始菜单」组织，而是按 **一块观测台** 组织：屏幕被切成固定的几个区，每个区有明确职责，所有操作都能用键盘直达。

## 视频演示

18 个功能、每幕带标题与快捷键说明的真实界面演示片（1080p / 64 秒）：

[guide/aos-features-demo.mp4](guide/aos-features-demo.mp4)

<video src="guide/aos-features-demo.mp4" controls width="960"></video>

---

## 目录

1. [桌面构成](#1-桌面构成)
2. [快捷键总表](#2-快捷键总表)
3. [功能逐项说明](#3-功能逐项说明)
4. [智能体体系](#4-智能体体系)
5. [安装与首次启动](#5-安装与首次启动)
6. [命令行工具](#6-命令行工具)
7. [已知限制](#7-已知限制)

---

## 1. 桌面构成

![AOS 桌面](guide/01-desktop.png)

一屏之内有六个区，位置固定：

| 区域 | 位置 | 职责 |
|---|---|---|
| **顶栏** | 顶部 40px | 系统标识、当前焦点应用、网络/电量/负载、时钟 |
| **左侧窄轨** | 左边 33px | 竖排标识、三个工具键、底部工作区指示；鼠标移入展开成观测卡片 |
| **舞台标签行** | 顶栏下方 | `01 终端 / 02 浏览器 / 03 媒体 / 04 文件`，当前项带琥珀底线 |
| **星图** | 中央 | 桌面最底层：把知识库画成星图，节点是学科/主题，卡片是笔记与资讯 |
| **右侧系统监视** | 右上 | 实时负载、句柄/套接字数 |
| **底栏 + 状态栏** | 底部 | 文件架、版本与构建、三个模式开关、时间与链路 |

### 1.1 顶栏

从左到右：AOS 六边形标记 → `DECK // 01`（构建代号与编号）→ 焦点应用名（截图里是 `opencode`，开终端时变 `foot`，开浏览器时变 `新标签页 - Chromium`）→ `空间` → 有线/无线状态 → CPU 与内存占用 → `WIFI` / `BAT` / `LINK` → 时钟。

顶栏不是普通窗口，它是一条独占 40px 的 layer surface，永远在最上层，全屏应用也不会盖住它。

### 1.2 底栏与状态栏

底栏分三段：左侧是**文件架**（把文件拖进来就存到观测台），右侧是舞台元信息。状态栏三段：

- 左：`AOS 2.0.0` / `M13 夜间构建` / 构建日期
- 中：三个模式开关 —— **智能体场 / 终端 / 副驾**
- 右：时间 / 信号格 / 链路状态

### 1.3 星图桌面

![星图桌面](guide/16-starmap.png)

星图是背景层，不是壁纸。它读 `aos-agentd` 的知识库，把每个主题画成一颗星，亮度表示活跃度。屏幕上的浮动卡片是**笔记**和**资讯条目**，来自智能体抓取与你自己记的内容。

带边框的徽章是**智能体节点**，点一下能看它的状态。系统预置三个，角色不同：

| 徽章 | 角色 | 关注方向 |
|---|---|---|
| `ATLAS` | orchestrator（编排） | 系统、kernel、wayland、rust |
| `SCOUT` | researcher（研究） | 安全、漏洞、CVE、供应链 |
| `MAKER` | builder（构建） | 工具、编译、性能、设计 |

每个智能体有自己的**人格参数**（`interest` 兴趣 / `trust` 信任 / `rhythm` 节奏 / `risk` 风险）和**资讯源**（本地笔记文件或 HTTP feed）。`aos-agentd` 每 300 秒轮询一次，按人格打分，只把「接受」的条目推进星图。配置在 `/etc/aos/agents/`，改完重启守护即可，不用重编译。

---

## 2. 快捷键总表

所有快捷键都在焦点路由**之前**处理，命中即拦截，不会漏给应用。这是全系统最该记住的一张表。

### 2.1 窗口与导航

| 快捷键 | 动作 |
|---|---|
| `Super` + `Return` | 打开终端（foot） |
| `Super` + `W` | 关闭当前窗口 |
| `Ctrl` + `Alt` + `Delete` | 关闭全部窗口 |
| `Super` + `T` | 当前窗口在浮动 / 平铺之间切换 |
| `Super` + `F` | 当前窗口全屏 |
| `Super` + `←` / `→` | 聚焦左 / 右相邻窗口 |
| `Super` + `Shift` + `←` / `→` | 与左 / 右相邻窗口交换位置 |
| `Alt` + `Tab` / `Alt` + `Shift` + `Tab` | 循环切换窗口（前 / 后） |
| `Super` + `Tab` / `Super` + `Shift` + `Tab` | 下一个 / 上一个工作区 |

### 2.2 面板与功能

| 快捷键 | 动作 |
|---|---|
| `Super` + `Space` | 命令菜单 |
| `Super` + `Shift` + `Space` | 启动器 |
| `Super` + `A` | 副驾面板 |
| `Super` + `Shift` + `A` | 工作台（Agent 控制台） |
| `Super` + `E` | 系统台（控制中心） |
| `Super` + `G` | 速览（世界时钟 / 天气 / 日历） |
| `Super` + `V` | 剪贴板历史 |
| `Super` + `Shift` + `F` | 呈现位：文件（右坞半屏） |
| `Super` + `Shift` + `M` | 呈现位：媒体（右坞半屏） |
| `Super` + `` ` `` 或 `Super` + `~` | Quake 下拉终端 |
| `Super` + `Ctrl` + `C` | 截图菜单 |
| `Super` + `Ctrl` + `Alt` + `C` | 直接全屏截图 |
| `Super` + `Ctrl` + `L` | 锁屏 |
| `Super` + `Ctrl` + `Space` | 语音输入（录 6 秒 → 识别 → 直接提问） |
| `Super` + `Shift` + `D` | 明 / 暗主题即时切换 |
| `Super` + `Shift` + `T` | 主题选择器 |
| `Super` + `Shift` + `N` | 勿扰模式开关 |
| `Super` + `,` | 执行最新一条通知的默认动作 |
| `Super` + `I` | 切换界面语言与输入法激活态 |

---

## 3. 功能逐项说明

### 3.1 命令菜单 · `Super+Space`

![命令菜单](guide/02-menu.png)

这是系统的主入口。左列是分组，右列是条目，底部一行是操作提示。

| 分组 | 内容 |
|---|---|
| **INSTALL**（应用） | Chromium、Nautilus、文本编辑器、LibreOffice、MPV、磁盘工具、网页应用、Microsoft 365、启动器 |
| **SETUP**（系统） | 控制中心、速览、SSH 状态、临时免密 sudo、终端、编辑器、默认应用关联、主题 |
| **DEV**（开发） | Neovim + LazyVim、语言栈（Node/Python/Go/Rust/Java）、工具链状态、容器（podman/compose）、本地 PostgreSQL 启停 |
| **UPDATE**（版本） | 检查新版本、下载暂存、回滚、切 stable/edge 通道、固件更新 |
| **SHARE**（局域网） | LocalSend 文件互传、放行端口 |
| **TRIGGER**（动作） | 一次性动作类命令 |

操作：`↑` `↓` 切分组与条目，`Enter` 执行，`Esc` 关闭。

菜单内容来自 `/etc/aos/menu.toml`，改完不用重编译。你可以在 `~/.config/aos/menu.toml` 放一份覆盖配置，用 `AOS_MENU_CONFIG` 指过去。

### 3.2 启动器 · `Super+Shift+Space`

![启动器](guide/03-launcher.png)

按应用找东西时用它，比命令菜单快。左边是分类（全部 / 工作 / 创作 / 系统 / 最近）与已用存储，中间是应用网格，右边是最近启动记录。

操作：`↑` `↓` `←` `→` 移动，`Enter` 启动，`Esc` 关闭；直接打字就是搜索。

### 3.3 副驾面板 · `Super+A`

![副驾面板](guide/04-copilot.png)

右侧滑出的对话坞，是你和智能体日常打交道的地方。

| 区块 | 内容 |
|---|---|
| 引擎页签 | `opencode` / `claude code` / `gemini` / `本地 qwen` |
| 任务 / TASK | 当前任务名、已用时长、状态（`STANDBY` 待命 / 执行中） |
| STATE | 引擎状态、在线/离线 |
| ENGINE | 当前引擎与模型，如 `opencode · aos-local/Bonsai-2-27B` |
| 三个按钮 | **暂停** / **我来**（接管，自己接手执行）/ **查看日志** |
| 信道 / PIPELINE | 解析 → 规划 → 执行 → 副驾，显示当前走到第几步 |
| AGENT | 引擎名、TOKENS 用量、会话数、QUOTA、LAST |
| 模型 | 模型标识、温度、每日预算（如 `¥2.00 / 天`） |
| 输入框 | `交给副驾一个任务...` |

底部输入框回车即发。模型与预算是可调的 —— 预算耗尽会停下，不会偷偷烧钱。

### 3.4 工作台 · `Super+Shift+A`

![工作台](guide/05-workbench.png)

副驾是"对话"，工作台是"看执行"。三个页签：

- **输出** —— 完整对话与结果
- **执行过程** —— 步骤与工具调用的时间线，能看到它到底跑了哪些命令
- **模型连接** —— 引擎配置、连通性检查

长任务建议开着工作台盯执行过程，比在副驾里等更清楚。

### 3.5 系统台（控制中心）· `Super+E`

![系统台](guide/06-control.png)

右侧滑出，五个面板合在一处：

| 面板 | 能做什么 |
|---|---|
| **音频** | 输出设备选择、音量 |
| **网络** | 有线 / 无线状态、扫描、连接、断开、网络设置 |
| **蓝牙** | 开关与配对 |
| **显示** | 亮度、缩放 |
| **电源** | 电源模式 |

还有 `TAILSCALE` 远程接入开关，以及 `WI-FI` 一键开关。

### 3.6 速览 · `Super+G`

![速览](guide/07-glance.png)

全屏 overlay，三块并排：

- **世界时钟** —— 上海 / 东京 / 新加坡 / 柏林 / 伦敦 / 纽约 / 洛杉矶，带 UTC 偏移与"今天"标记
- **天气** —— 走 Open-Meteo（免 API Key），显示当前温度、体感、湿度、风速与四天预报；离线时显示"暂无天气数据"，按 `R` 重试
- **日历** —— 月视图，今天高亮

键盘：`←` `→` 翻月，`T` 回到今天，`R` 刷新天气，`Esc` 关闭。

### 3.7 剪贴板历史 · `Super+V`

![剪贴板](guide/08-clipboard.png)

合成器自己维护最近 **50 条**文本历史，持久化在 `~/.local/state/aos/clipboard.json`，重启不丢。

操作：`↑` `↓` 选择，`Enter` 粘贴，`Del` 删除单条，顶部输入框可直接检索，`Esc` 退出。

### 3.8 通知与勿扰

![通知卡片](guide/09-notify.png)

*图为一次测试通知的卡片特写（`notify-send -a test hover-hold`）。卡片出现在屏幕右上角。*

通知走标准 D-Bus `org.freedesktop.Notifications`，任何程序 `notify-send` 都能弹。卡片结构是：**来源名** `[test]` / **序号** `#2` / **关闭按钮** `×` / **正文** `> hover-hold`。悬停可操作，点卡片执行默认动作。

| 操作 | 效果 |
|---|---|
| `Super` + `,` | 执行最新一条通知的默认动作 |
| `Super` + `Shift` + `N` | 勿扰模式开关（开了就不再弹） |

系统自身也用通知做即时反馈，比如语音输入时的「正在聆听 / 没有听清 / 已发送」。

### 3.9 主题 · `Super+Shift+T` / `Super+Shift+D`

![主题选择器](guide/10-theme.png)

内置 **8 套**主题，每套都有暗 / 明两态：

`Deep Field`（默认）、`catppuccin`、`dracula`、`gruvbox`、`nord`、`solarized`、`tokyo-night`、`tron`

选择器里能预览配色、字体（显示字体 / 界面字体 / 数据字体），`←` `→` 切换、`T` 轮换、`Enter` 应用。

- `Super+Shift+D` 在明暗之间**即时**切换，不打开选择器
- 社区主题：`aos-theme install <git-url>`

### 3.10 文件抽屉与呈现位

![文件抽屉](guide/11-files.png)

**文件抽屉**从底部拉起，左侧是目录树与文件列表（名称 / 大小），右侧是**预览**，支持 `..` 返回上级、双击打开、拖拽。打开方式有两种：点底部胶囊的 `+`，或点底栏的文件按钮；再点一次关闭。它走 IPC `ToggleFilesDrawer`，由合成器拉起 `aos-hud --region bottom`。

**呈现位**是另一回事，专门给智能体交付内容用：

| 快捷键 | 效果 |
|---|---|
| `Super` + `Shift` + `F` | 把**文件**铺到右坞半屏 |
| `Super` + `Shift` + `M` | 把**媒体**铺到右坞半屏 |

智能体做完东西可以直接"摆"到屏幕上给你看，命令行入口是 `aos-show file|media|web|close`。

### 3.11 Quake 下拉终端 · ``Super+` ``

![Quake 终端](guide/12-quake.png)

从顶部滑下的终端，再按一次收起。写命令、看日志用这个最快，不占窗口位。顶栏会显示 `foot` 表示焦点在它上面。

### 3.12 截图与录屏 · `Super+Ctrl+C`

![截图菜单](guide/13-capture.png)

四个选项：

| 选项 | 实现 |
|---|---|
| **区域截图** | slurp 选范围 → grim 保存 |
| **窗口截图** | 截当前焦点窗口 |
| **全屏截图** | 保存并复制到剪贴板 |
| **开始录屏** | wf-recorder 录制当前输出 |

`Super+Ctrl+Alt+C` 跳过菜单，直接全屏截图。

### 3.13 锁屏 · `Super+Ctrl+L`

![锁屏](guide/14-lock.png)

以 `ext-session-lock-v1` 客户端身份接管会话，锁屏期间下层内容既不显示也不接收输入。显示当前账户名，输入密码 `Enter` 解锁，`Backspace` 删除。

### 3.14 语音输入 · `Super+Ctrl+Space`

![语音输入](guide/17-voice.png)

按一次录 **6 秒**，识别完直接把文字当提问发给副驾，全程不用回车。三态反馈走通知：

- `正在聆听` —— 说完就发，不用按回车
- `没有听清` —— 再说一次试试
- `已发送` —— 附上识别出的原文

引擎在用户目录（`~/.local/share/aos/voice/venv` + 模型），系统侧只放 `/usr/libexec/aos/aos-voice` 入口。**没装 venv 时这个功能不可用**，会静默失败。

另外 `aos-voiced` 守护还负责**朗读**：副驾回复完成时把结果念出来，开关和副驾坞共用 `~/.config/aos/voice`。

### 3.15 输入法与语言 · `Super+I`

一键在中文 / 英文输入态之间切换，同时切换界面语言。输入法候选窗在所有 layer 之上，可以鼠标点选候选词。

### 3.16 运行普通应用

![Chromium 运行中](guide/15-app-chromium.png)

AOS 是标准 Wayland 合成器，`xdg-shell` 应用直接跑。Chromium 用 `--ozone-platform=wayland` 原生运行，不是 XWayland 转译。X11 应用走内置 XWayland。

窗口默认平铺，`Super+T` 转浮动，`Super+F` 全屏。

---

## 4. 智能体体系

这是 AOS 和普通 Linux 桌面最大的差别，值得单独说。

| 组件 | 作用 |
|---|---|
| `aos-agentd` | 资讯守护：定时抓取各智能体配置的资讯源，按人格筛选，把「接受」的条目推进星图 |
| `aos-agent-chat` | 对话后端：面板/工作台的提示词经 IPC 到这里，转成 OpenCode 会话 |
| `aos-agent-panel` | 副驾面板（只做展示与输入，不自己跑模型） |
| `aos-agent-console` | 工作台三页：输出 / 执行过程 / 模型连接 |
| `aos-voiced` | 语音：朗读副驾回复 + 一次性语音输入 |
| `aos-skills` | 技能仓库：带 frontmatter 的目录（`SKILL.md` + 资源），让智能体学会特定流程 |
| `aos-capsule` | 底部输入胶囊（观测台布局下的主入口） |
| `aos-starmap` | 知识库星图，把 agentd 的知识画成动态背景 |
| `aos-crash` | 崩溃诊断：从 `coredumpctl` 读崩溃，生成 Markdown 报告，可交给智能体分析 |

数据流大致是：你输入 → `aos-ipc` → 引擎 → 工具调用 → 结果回面板/工作台 → 需要展示就用 `aos-show` 铺到呈现位。

---

## 5. 安装与首次启动

### 5.1 Windows 免 U 盘安装（推荐路径）

不需要 U 盘、不需要虚拟机、不用分区工具，**Windows 分区与引导文件全程不被改写**。

1. 下载 `aos-install.exe`，右键 **以管理员身份运行**
2. 向导四步：**下载**（内网源优先、公网兜底，断点续传 + SHA256 校验，失败自动换源）→ **磁盘与空间**（选盘，展示可压缩量与缺口，优先用空闲区）→ **BitLocker**（自动暂停，回 Windows 自动恢复）→ **摘要确认**（列出分区变更 diff）
3. 写盘完成后点「立即重启」

工具实际做的事：在磁盘末尾建 `AOSSTAGE` 暂存分区并流式写入镜像、在 ESP 写签名引导链（`\EFI\BOOT\BOOTX64.EFI`）、预留根分区空间。**不碰 Windows 的 BCD 和启动项**。

> 重启后若仍回 Windows，说明固件忽略了新启动项：开机按 `F12`（部分机型 `F11`/`F8`/`Esc`），选 **HDD / UEFI 默认启动项**，别选 Windows Boot Manager。

### 5.2 安装向导六步

| 步骤 | 内容 |
|---|---|
| 语言 / 键盘 / 时区 | 中文（简体）/ English；常用布局；Asia/Shanghai 等 |
| 磁盘 | 分区简图，默认用预留空间，可调整 |
| 加密 | 默认 **LUKS2 全盘加密**，解锁口令默认复用账户口令；双启动可改不加密 |
| 账户 | 用户名（小写字母开头）+ 口令 |
| 网络 / SSH | 有线自动 DHCP / Wi-Fi（填名称口令，装好自动连）/ 跳过；**SSH 默认开启** |
| 摘要确认 | 列出全部选择；整盘模式需输入 `erase` 确认 |

确认后执行，界面实时显示 11 个步骤：

```
创建 AOSBOOT/AOSROOT 分区 → LUKS 加密与 btrfs 根 → 载荷校验与展开
→ 写入 fstab → 生成 BLS 引导条目 → 首启配置 → ESP 引导链落位
→ 引导断言 → ESP 引导接管 → UEFI 启动项 → 删除暂存并扩容合并
```

根文件系统是预构建镜像 zstd 直写，全程离线，通常 **3–6 分钟**。

两个安全设计值得知道：

- **引导断言失败会立即终止且不接管引导** —— 重启自动回 Windows 或回到本向导，不会出现"装完进不去"的黑屏
- **中途断电直接重启再进向导**，已完成步骤自动跳过续跑

过程日志在 `/run/aos-setup/install.log`，向导内可查看导出（重启后暂存环境消失，要留日志得在完成前导出）。

### 5.3 磁盘解锁

![LUKS 解锁](guide/18-luks-unlock.png)

首次启动先要求输入磁盘解锁口令（默认与账户口令相同）：

```
Please enter passphrase for disk luks-3ed647d3-...: (press TAB for no echo)
```

输入时不回显，输完回车。之后进入登录界面。

### 5.4 首次登录向导

安装后第一次登录由 `aos-welcome.service` 拉起 `aos-welcome`：选界面主题与默认应用，点完成后进入桌面。

---

## 6. 命令行工具

界面之外，AOS 带一组 CLI，脚本里也能用。

| 命令 | 用途 |
|---|---|
| `aos-update check` / `upgrade` / `rollback` | 基于 bootc 的原子更新与回滚 |
| `aos-update channel stable` / `edge` | 切换发布通道 |
| `aos-update firmware` | 走 fwupd 更新固件 |
| `aos-security ssh on` / `off` | 开关 SSH |
| `aos-security firewall` | firewalld 入站策略 |
| `aos-security sudo` | sudo 是否需要密码 |
| `aos-theme list` / `apply` / `current` / `picker` | 主题管理 |
| `aos-theme install <git-url>` | 装社区主题 |
| `aos-show file <path>` / `media` / `web` / `close` | 把内容摆到呈现位（给智能体用） |
| `aos-skills list` / `install` / `doctor` | 技能仓库管理 |
| `aos-crash list` / `diagnose` | 崩溃诊断，生成 Markdown 报告 |
| `aos-capture info` / `kill` | 截图/录屏进程状态与终止 |
| `aos-idle` | 空闲动作（调暗 / 锁屏 / 挂起）配置与触发 |
| `/usr/libexec/aos/aos-voice speak\|listen` | 朗读 / 录音识别 |

安全这块分两层，别混淆：

- **安装向导**默认**开启** SSH（`ssh: true`），装完就能远程连
- **`aos-security`** 是加固 CLI，它的配置基线是：SSH 关闭、firewalld 拒绝入站、sudo 需要密码

`aos-security ssh on` 写入的 sshd 配置是**仅公钥登录 + 限速**：

```
PasswordAuthentication no
KbdInteractiveAuthentication no
PermitRootLogin no
PubkeyAuthentication yes
MaxAuthTries 3
MaxStartups 3:30:10
LoginGraceTime 20
```

也就是说开 SSH 之后要用密钥登录，密码登不上。配置写完会先 `sshd -t` 校验，不通过自动回滚。

---

## 7. 已知限制

| 限制 | 说明 |
|---|---|
| 单桌面 | 当前只有一个桌面，`Super`+数字不切工作区（代码保留能力，未绑定） |
| 语音输入需自备模型 | 用户目录没装 venv + 模型时不可用 |
| 天气需联网 | 离线时显示「暂无天气数据」，按 `R` 重试 |
| 屏保 / 挂起 | 华为 DRR-WXX 的 DSI OLED 挂起后无法恢复（下游补丁已知缺陷），已主动禁用合盖与空闲挂起 |
| 多显示器 | 支持多输出，但布局与热插拔场景仍在完善 |

硬件适配与踩坑细节见 [让华为 MateBook E 2023 的内屏亮起来](bringup-drr-wxx-dsi-oled.md)，问题台账见 [已知问题](known-issues.md)。

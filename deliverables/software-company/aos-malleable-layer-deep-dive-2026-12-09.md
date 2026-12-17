# AOS 可塑配置层深挖：Omarchy 机制解剖 + "OS 即 Agent" 代码级落地设计

> 日期：2026-12-09 ｜ 架构师：高见远（Gao）
> 工作区：`/Users/amyyu12/Documents/aos`
> 本文性质：架构深挖 + 代码级落地设计。不是 PRD、不是里程碑、不是需求池、不是风险登记表。
> 取证方法：Omarchy 侧全部为真实联网读取一手源码（每条结论附 URL），AOS 侧全部为真读源码（每条结论附 `文件:行号`）。

---

## 引子：本轮要回答的那句话

用户拍板的锚点：

> "现在的 agent 都是活在了固定的程序里，我希望 AOS 是一个操作系统也是一个 agent。"

翻译成可落地的判据（贯穿全文）：

- **今天**：AOS 里 agent 是一个**独立进程**（`aos-agent-chat`，`aos-agent-chat.service`，从 `main.rs` 的 `loop` 起，靠 IPC 收 `AgentPrompt`），和系统状态权威（`aos-comp` 的 `AosState`）之间隔一条 socket。用户要改系统，走的是**人点 UI / 快捷键 → 合成器改状态**；agent 只产出文本与授权卡，是"被询问的客人"。
- **目标**：agent 拥有**系统级持续身份**，配置层是它表达意志的接口——agent 的每个决策落盘成系统新状态，系统立即变成新样子；系统同时是一台可运行的 OS 与一个持续在场的 agent。

对应 Omarchy 的四句心智模型，在 AOS 里的落点：

| 心智模型 | Omarchy 实现 | AOS 现状落点 |
|---|---|---|
| 状态即记忆 | `~/.local/state/omarchy/current/theme*` 等状态文件 | `AosState` + `~/.local/state/aos/*`（`state.rs:145`） |
| 服务即感官 | worker / systemd 服务 | `SystemBridge` worker（`system.rs:198-240`） |
| 应用即手脚 | `omarchy-*` 命令族（`bin/omarchy`） | IPC `Request` + `launch.rs` |
| 配置即 agent 意志接口 | `~/.config/**` 纯文本 + skills 驱动改写 | **缺失**——这是本轮核心设计对象 |

### 目标的三层递进（地基优先）

用户追加的终极目标，把上面这句锚点放进一个更硬的优先级序列里：

> "我的终极目标是，aos是在一套完全开源可控的linux代码上，我们进行的完整编译发布的。"

| 层 | 目标 | 性质 |
|---|---|---|
| **地基（硬约束）** | 完全开源可控的 Linux 代码 + 我们自己完整编译/验证/发布整机，不拼装别人的二进制 | 不满足则上层无意义 |
| 中层 | 功能矩阵全对齐 Omarchy | 在地基之上的对齐 |
| 顶层 | OS 即 Agent（本文主题） | 在对齐之上的形态跃迁 |

**"地基默认优先"的操作含义**（贯穿后文所有取舍）：当中层/顶层功能与地基冲突时，默认选择保地基——功能降级为可选层、找开源替代、或放弃；绝不为了对齐功能而把不可控二进制写进"默认开机即依赖"的底座。这条约束会直接改写 §3.4 的编译发布链设计，并在 §1.10 逐项列出 Omarchy 功能与地基的冲突面。

---

# 第一部分：Omarchy 可塑配置层机制解剖

所有 URL 均为 2026-12-09 实测可访问的 `quattro` 分支一手源码（该分支是当前主线，比 4.6 更新）。

## 1.1 配置存储位置与格式：三层分离是可塑性的地基

Omarchy 把"系统能改的东西"严格分成三层，这是理解它一切可塑机制的前提：

| 层 | 位置 | 谁拥有 | 能否被 agent 改 | 证据 |
|---|---|---|---|---|
| 不可变底座 | `/usr/share/omarchy/`（即 `$OMARCHY_PATH`） | omarchy 包 | **禁止**，`omarchy update` 会覆盖 | [SKILL.md L42-56](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/agents/skills/omarchy/SKILL.md) |
| 用户配置 | `~/.config/`（`hypr/`、`omarchy/`、`alacritty/`、`foot/`…） | 用户 / agent | 可以，唯一合法落点 | [SKILL.md L64-68](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/agents/skills/omarchy/SKILL.md) |
| 运行时状态 | `~/.local/state/omarchy/current/` | 系统自己 | 由命令维护 | [omarchy-theme-set](https://raw.githubusercontent.com/omacom/omarchy/quattro/bin/omarchy-theme-set) |

SKILL.md 对 agent 的硬约束原文："**For end-user customization tasks, NEVER modify anything in `/usr/share/omarchy/`** … Any local changes will be overwritten on the next `omarchy update`."（[同 URL L42-45](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/agents/skills/omarchy/SKILL.md)）

格式全是纯文本 —— "everything is a text file" 的具体化：

- Hyprland 配置是 **Lua**：`~/.config/hypr/bindings.lua`、`looknfeel.lua`、`monitors.lua`（[SKILL.md L170, 207-219](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/agents/skills/omarchy/SKILL.md)）。
- Shell / 菜单是 JSON：`~/.config/omarchy/shell.json`、`~/.config/omarchy/extensions/omarchy-menu.jsonc`（[SKILL.md L107-108](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/agents/skills/omarchy/SKILL.md)）。
- 主题调色板是 **TOML**：`colors.toml`（[catppuccin/colors.toml](https://raw.githubusercontent.com/omacom/omarchy/quattro/themes/catppuccin/colors.toml)）。
- 模板是 `{{ variable }}` 占位文件：`default/themed/*.tpl`（[AGENTS.md 配置结构段](https://raw.githubusercontent.com/omacom/omarchy/quattro/AGENTS.md)）。

`$OMARCHY_PATH` 由 uwsm session environment 顶层设置，runtime 代码一律依赖它、禁止从 HOME 反推（[AGENTS.md 运行时环境段](https://raw.githubusercontent.com/omacom/omarchy/quattro/AGENTS.md)）。这是"底座路径单一权威"的约定。

## 1.2 命令族：一个路由器 + 630 个原子命令

`bin/omarchy` 是元数据驱动的路由器：它扫描 `bin/` 与 `/usr/share/omarchy/bin` 下所有 `omarchy-*` 文件，读取每个文件头部的 `# omarchy:group=… / name=… / summary=… / requires-sudo=…` 注释（[bin/omarchy `register_command`/`store_command_metadata`](https://raw.githubusercontent.com/omacom/omarchy/quattro/bin/omarchy)），把 `omarchy <group> <action>` 映射到二进制。权威分组表是脚本内的 `GROUP_DESCRIPTIONS`（`theme / plugin / refresh / restart / toggle / agent / hook / snapshot / update / voice …`，[同 URL](https://raw.githubusercontent.com/omacom/omarchy/quattro/bin/omarchy)）。

`bin/` 实测有约 630 个命令，与可塑性直接相关的几组：

- `omarchy-refresh-config`：把 `$OMARCHY_PATH/config/<相对路径>` 复制到 `~/.config/<相对路径>`，先备份 `.bak.<时间戳>` 再覆盖，并拒绝绝对路径与 `..`（[bin/omarchy-refresh-config](https://raw.githubusercontent.com/omacom/omarchy/quattro/bin/omarchy-refresh-config)）。这就是"改坏了能一键回默认且保留我的版本"。
- `omarchy theme set/current/list/install/refresh`、`omarchy theme bg-*`、`omarchy theme set-*`（约 30 个 retint 子命令）。
- `omarchy plugin add/clone/enable/disable/validate/update/remove`、`omarchy bar move/put/set`、`omarchy hook install <event> <script>`。
- `omarchy toggle-*`、`omarchy restart-*`、`omarchy default agent/browser/terminal/editor`。
- `omarchy reinstall-configs` / `omarchy reinstall`（核选项，[SKILL.md L266-274](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/agents/skills/omarchy/SKILL.md)）。

**关键洞察**：agent 不需要理解"系统怎么实现"，只需要理解这套**动词表**。SKILL.md 的 Decision Framework 就是给 agent 的分派规则："是自带命令→直接用；是配置编辑→改 `~/.config/`；是主题→overlay；是自动化→hook；是装软件→`omarchy install/pkg add`"（[SKILL.md L276-288](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/agents/skills/omarchy/SKILL.md)）。命令族 = agent 的"手脚 API"。

## 1.3 "改完立即生效"的三种机制

Omarchy 没有统一热重载，而是按对象分三种，这是研究 AOS 时最值得抄的分层：

1. **保存即热重载（事件驱动 watcher）**：`~/.config/omarchy/shell.json` 与 `~/.config/omarchy/plugins/` 下的 QML 保存即生效，无需重启；强制重载用 `omarchy-shell shell reloadPlugins`（[shell.md](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/agents/skills/omarchy/shell.md)、[make-plugin SKILL.md L397](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/agents/skills/omarchy-make-plugin/SKILL.md)）。Hyprland 保存 Lua 自动 reload，但要求用 `hyprctl reload` + `hyprctl configerrors` 验证（[SKILL.md L215-218](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/agents/skills/omarchy/SKILL.md)）。
2. **IPC 推送活动状态给常驻进程**：主题切换时把 `colors.toml`/`shell.toml` base64 编码，通过 `omarchy-shell shell applyTheme <payload>` 推给常驻 Quickshell 进程立即换色（[omarchy-theme-set 的 `colors_payload`/`shell_payload` 与 `shell_ipc`](https://raw.githubusercontent.com/omacom/omarchy/quattro/bin/omarchy-theme-set)）。`omarchy-shell` 自己是一个带 socket 的 IPC 客户端，shell 侧还有更快的 socat socket（[bin/omarchy-shell](https://raw.githubusercontent.com/omacom/omarchy/quattro/bin/omarchy-shell)）。
3. **重启 / retint 进程**：终端用 `omarchy-restart-terminal`，其余按组处理；`visible_theme_commands`（图标、终端、btop、helix、hyprctl reload）前台并行执行并等待，`other_theme_commands`（GTK、浏览器策略、boot splash、编辑器、agent、键盘背光）后台并行且写日志（[omarchy-theme-set L604-713](https://raw.githubusercontent.com/omacom/omarchy/quattro/bin/omarchy-theme-set)、[docs/theming.md 主题激活流](https://raw.githubusercontent.com/omacom/omarchy/quattro/docs/theming.md)）。

AGENTS.md 甚至写死了架构原则："长时间运行的代码应**响应事件而非定时器轮询**，轮询是最后手段"（[AGENTS.md 后台工作段](https://raw.githubusercontent.com/omacom/omarchy/quattro/AGENTS.md)）。这一点 AOS 恰好相反（见 §2.3 D-SHELL-2）。

## 1.4 主题系统的数据结构：一个 TOML 驱动全系统

一个主题 = `~/.config/omarchy/themes/<slug>/` 目录，核心是 `colors.toml` + `backgrounds/`（[make-theme SKILL.md L344-351](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/agents/skills/omarchy-make-theme/SKILL.md)）。`colors.toml` 是**语义色板**而非具体文件：

```toml
mode = "dark"
accent = "#89b4fa"; selection = "#45475a"; muted = "#585b70"
background = "#1e1e2e"; dark_background = "#161622"; darker_background = "#101019"; lighter_background = "#313244"
foreground = "#cdd6f4"; dark_foreground = "#6c7086"; light_foreground = "#bac2de"; bright_foreground = "#cdd6f4"
red / yellow / orange / green / cyan / blue / magenta / brown / bright_*
```

（[catppuccin/colors.toml](https://raw.githubusercontent.com/omacom/omarchy/quattro/themes/catppuccin/colors.toml)）`omarchy-theme-color` 负责别名/回退级联（legacy `color0..15` ↔ 语义名）、`mix()` 派生色、mode 自动推断（[bin/omarchy-theme-color](https://raw.githubusercontent.com/omacom/omarchy/quattro/bin/omarchy-theme-color)）。

一条命令改多少文件：`default/themed/` 下实测 **22 个 `.tpl` 模板**（`alacritty.toml.tpl / btop.theme.tpl / chromium.theme.tpl / claude.json.tpl / foot.ini.tpl / ghostty.conf.tpl / hyprland.lua.tpl / neovim.lua.tpl / shell.toml.tpl / vscode-theme.json.tpl / keyboard.rgb.tpl …`，[目录 API](https://api.github.com/repos/omacom/omarchy/contents/default/themed?ref=quattro)）。`omarchy-theme-set-templates` 用**一次 awk pass**把 `{{ key }}`/`{{ mix }}`/`{{ hypr_gradient }}` 全部替换，渲染到 staging 目录（[bin/omarchy-theme-set-templates L1075-1182](https://raw.githubusercontent.com/omacom/omarchy/quattro/bin/omarchy-theme-set-templates)）；模板示例 `hyprland.lua.tpl` 用 `{{ hypr_gradient hyprland_active_border accent }}`（[同路径](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/themed/hyprland.lua.tpl)）。

**核心设计**：`colors.toml` 是"意图"，22 个生成文件是"投影"。用户/agent 只写意图，投影由系统生成——这正是"配置即 agent 意志接口"的雏形。用户模板 `~/.config/omarchy/themed/*.tpl` 优先于内置模板，实现"改投影规则也能改"（[docs/theming.md](https://raw.githubusercontent.com/omacom/omarchy/quattro/docs/theming.md)）。

## 1.5 安全与隔离：clone 主题的代码过滤

`omarchy theme install <git-url>` 把陌生人的 git 仓库 clone 进 `~/.config/omarchy/themes/`；`omarchy-theme-set` 用 `.git` 目录判断"这是 clone 的"，对其**丢弃一切可执行内容**：所有 `*.lua`（Hyprland/Neovim 启动加载）、`alacritty.toml/foot.ini/ghostty.conf/kitty.conf`（指定终端启动程序）、`vscode.json`（指定 VS Code 扩展=任意 JS），并从 `colors.toml` 重新生成（[omarchy-theme-set `INSTALLED_THEME_DENIED`/`stage_installed_theme` L78-88, 328-423](https://raw.githubusercontent.com/omacom/omarchy/quattro/bin/omarchy-theme-set)、[docs/theming.md "What an installed theme may not ship"](https://raw.githubusercontent.com/omacom/omarchy/quattro/docs/theming.md)）。这是"允许 agent/第三方改系统"时必须配套的信任边界设计，AOS 设计要借鉴。

## 1.6 插件系统：插件即 Git 仓库 + manifest

插件是 `~/.config/omarchy/plugins/<plugin-id>/` 下一个带 `manifest.json` 的 QML 目录，跑在**同一个常驻 Quickshell 进程**里。manifest 示例（`schemaVersion / id / kinds / entryPoints.barWidget / barWidget.defaultSection`，[make-plugin SKILL.md L400-415](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/agents/skills/omarchy-make-plugin/SKILL.md)）：

```json
{ "schemaVersion": 1, "id": "alice.counter", "kinds": ["bar-widget"],
  "entryPoints": { "barWidget": "BarWidget.qml" },
  "barWidget": { "defaultSection": "right", "allowMultiple": false } }
```

`omarchy plugin add <git-url>` clone 第三方插件、`omarchy plugin clone omarchy.workspaces` 把内置插件复制进用户目录并自动改写 id（[bin/omarchy-plugin-clone](https://raw.githubusercontent.com/omacom/omarchy/quattro/bin/omarchy-plugin-clone)）、`omarchy plugin validate` 校验 manifest、`omarchy bar put <id> --section right` 上栏（[make-plugin SKILL.md L505-512](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/agents/skills/omarchy-make-plugin/SKILL.md)）。保存 QML 即热重载。SKILL 还规定插件把网络/文件/IPC 输入当**不可信**，禁止绑定到 `Text.AutoText`（[同 URL L514-531](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/agents/skills/omarchy-make-plugin/SKILL.md)）。

## 1.7 Skills：agent 如何驱动系统改写

7 个官方 skills 位于 `default/agents/skills/<name>/SKILL.md`：`omarchy / omarchy-make-theme / omarchy-make-plugin / omarchy-make-app / omarchy-make-game / omarchy-contribute / omarchy-diagnose-crash`（[目录 API](https://api.github.com/repos/omacom/omarchy/contents/default/agents/skills?ref=quattro)）。结构是 YAML frontmatter（`name` + `description` 里写满触发词）+ Markdown 正文。

**skill 如何 instal 到每个 agent 框架**：`omarchy-agent-skills-link` 把 skills 目录**软链**到 `~/.agents/skills ~/.claude/skills ~/.codex/skills ~/.pi/agent/skills ~/.gemini/config/skills ~/.hermes/skills`（[bin/omarchy-agent-skills-link](https://raw.githubusercontent.com/omacom/omarchy/quattro/bin/omarchy-agent-skills-link)）。`omarchy-agent-instructions` 把统一的 `~/.agents/AGENTS.md` 链到每个 harness 的全局指令文件（`~/.claude/CLAUDE.md`、`~/.codex/AGENTS.md`…）（[bin/omarchy-agent-instructions](https://raw.githubusercontent.com/omacom/omarchy/quattro/bin/omarchy-agent-instructions)）。

**这是 Omarchy 与"普通 agent 工具"最关键的分野**：它不是给某一个 agent 装一个插件，而是**把同一份系统知识注入所有 agent 框架**——无论用户用 Claude/Codex/本地模型，读到的都是同一套"怎么改这台机器"的规则。系统知识（skills）与 agent 实现解耦。

崩溃诊断闭环：`omarchy-agent-crash <pid>` 从 systemd-coredump 收集事实（进程/二进制/信号/时间），拼一段 prompt 让默认 agent 用 `omarchy-diagnose-crash` skill 分析（[bin/omarchy-agent-crash](https://raw.githubusercontent.com/omacom/omarchy/quattro/bin/omarchy-agent-crash)）。即"通知 → 点击 → agent 诊断"的活链路。[SKILL.md 正文](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/agents/skills/omarchy-diagnose-crash/SKILL.md) 要求证据优先、不编造符号名、诊断只读不改系统。

## 1.8 完整链路：从"agent 说一句话"到"系统状态改变"

```mermaid
flowchart TD
    U["用户：'把主题换成 catppuccin，加个快捷键 Super+E 打开文件管理器'"] --> P["默认 agent<br/>omarchy-agent / 语音 / 面板<br/>bin/omarchy-agent"]
    P --> SK["读系统知识 skills<br/>~/.agents/skills → omarchy SKILL.md<br/>(agent-skills-link 软链到所有 harness)"]
    SK --> DF{"Decision Framework<br/>分派：自带命令 / 配置编辑 / 主题 / hook / 包"}
    DF -->|"自带命令"| CMD["omarchy theme set catppuccin<br/>omarchy-refresh-config hypr/hyprland.lua"]
    DF -->|"配置编辑"| EDIT["Edit ~/.config/hypr/bindings.lua<br/>(禁止碰 /usr/share/omarchy)"]
    DF -->|"主题定制"| OV["overlay ~/.config/omarchy/themes/catppuccin/"]
    DF -->|"自动化"| HK["omarchy hook install theme-set <script>"]

    CMD --> THEME["omarchy-theme-set:<br/>1 staging next-theme<br/>2 colors.toml → 22×tpl 渲染<br/>3 原子 mv 成 current/theme<br/>4 base64 推 shell applyTheme<br/>5 并行 retint ~30 app<br/>6 hyprctl reload + hook"]
    EDIT --> HR["保存即重载：Hyprland 自动 reload<br/>shell.json/plugins watcher<br/>或 omarchy-restart-terminal"]
    OV --> THEME
    HK --> HOOKD["~/.config/omarchy/hooks/theme-set.d/<br/>主题切换后触发"]

    THEME --> ST["系统状态改变<br/>~/.local/state/omarchy/current/theme*<br/>+ 全系统颜色/壁纸/字体/终端/图标变了"]
    HR --> ST
    HOOKD --> ST
    ST --> IMM["立即生效；无需重启<br/>不可变底座 /usr/share/omarchy 全程未动"]
    IMM --> UPD["下次 omarchy update：<br/>包更新底座；~/.config 与 ~/.local/state 保留 → 定制不丢"]
```

## 1.9 更新与用户配置的隔离（机制侧结论）

- 底座 `/usr/share/omarchy/` 由 pacman 包拥有，`omarchy update` 重装覆盖；SKILL 明令 agent 不得写这里（[SKILL.md L42-56](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/agents/skills/omarchy/SKILL.md)）。
- 用户定制全部在 `$HOME`：`.config/`、`.local/state/omarchy/`、`.config/omarchy/themes|plugins|hooks|themed/`，天然不被包更新触及。
- 迁移框架 `migrations/` + `omarchy-migrate` 在更新时处理**格式变更**，但改的是"如何解读用户配置"，不是覆盖用户配置（[AGENTS.md 任务指南](https://raw.githubusercontent.com/omacom/omarchy/quattro/AGENTS.md)）。
- 需要回到出厂时，用 `omarchy refresh <app>`（单文件备份恢复）或 `omarchy reinstall configs`（`/etc/skel` 全量重铺，破坏性，需用户确认）（[bin/omarchy-reinstall-configs](https://raw.githubusercontent.com/omacom/omarchy/quattro/bin/omarchy-reinstall-configs)）。

## 1.10 目标冲突面：Omarchy 功能矩阵 vs "完全开源可控 + 自主完整编译"

这是必须诚实处理的一节：**Omarchy 全功能对齐**与**地基硬约束**之间存在真实张力，不能用"以后再说"糊过去。Omarchy 的许多能力建立在闭源或二进制 blob 之上；把这些东西纳入"默认开机即依赖"的底座，就直接违背"完全开源可控、我们自己完整编译发布"的终极目标。

| Omarchy 功能 / 组件 | 与开源可控地基的冲突 | 取舍选项（放弃 / 开源替代 / 隔离为可选层） | 本文推荐 |
|---|---|---|---|
| 20+ 商业 CLI agent（Claude/Codex/Grok/Cursor…） | 闭源商业订阅，二进制不可控、密钥与遥测不可审计 | 放弃默认内置；保留 agent 抽象协议；用户自行登录时按需拉取 | **隔离为可选层**：协议对齐、二进制不进镜像 |
| 本地模型权重（多数非全开源/带许可限制） | 权重不是"可编译源码"，许可参差 | 开源权重（如 Apache/MIT 许可模型）优先；其余用户自带 | **开源替代 + 可选层** |
| Chrome / Steam / Proton / Windows VM | 二进制 blob / 闭源运行时，无法源码级验证 | Flatpak 沙箱内按需装、不进 base 镜像 | **隔离为可选层**（AOS 已装 `flatpak`，`os/packages/net.list`） |
| NVIDIA 专有驱动 | 闭源内核模块，与"完整编译"直接矛盾 | 只支持 AMD/Intel 开源栈；NVIDIA 用户知情自装 | **地基默认放弃**，可选层提示 |
| 主题背景/字体等资源 | 多为开源资源，但需逐一核许可 | 保留开源许可资源，纳入源码树与校验 | **保留**（纳入可控源码） |

AOS **自己**当前也不满足地基（必须同样诚实）：

- 基础镜像是 `quay.io/fedora/fedora-bootc:44`（`os/Containerfile:11-12`）——直接 FROM 别人构建好的镜像，非"我们完整编译"。
- 内核 `kernel-7.2.15` 从 koji 历史构建的 RPM 本地安装（`Containerfile:43-52`），i915 模块是下游补丁在 Fedora 源码树上编译（`Containerfile:55-70`）——仍是"拼装发行件"，不是从我们验证过的源码树全量编译。
- Intel GPU 固件 blob（`adlp_dmc.bin.xz`/`adlp_guc_70.bin.xz`，`Containerfile:29-30`、`build/verify-image.sh:20-23`）、Broadcom `wl.ko` 来自 RPM Fusion **nonfree**（`Containerfile:88-100`）——闭源 blob 已进入默认底座。
- OpenCode 引擎是 npm 下载的独立二进制（`build/fetch-opencode.sh:31-45`、`os/vendor/opencode.lock`），mise 来自官方 CDN（`Containerfile:103-110`）——"拼装别人的二进制"的实证。

**"地基默认优先"在这份设计里的落点**：§3.4 把"编译发布链的可复现性"作为可塑配置层的前置约束；§3.7 明确 agent 意志只能作用于"可控源码输入"，不可把不可控二进制当作系统状态写入。

---

# 第二部分：AOS 现状差距（代码级，逐点对照）

## 2.1 AOS 的配置/状态/生效机制现状

AOS 用 bootc 不可变底座（Fedora 44，`os/Containerfile:3,22`），交互层二进制在 `/usr/libexec/aos/`、软链到 `/usr/bin/`（`Containerfile:114-122`），skills 与 themes 在 `/usr/share/aos/{skills,themes}`（`Containerfile:125-126`）——**结构与 Omarchy 的"不可变底座 + 可写 home"同构**，这是好消息。差距不在分层，在于**配置层没有成为 agent 的意志接口**。

可写配置散落在 home，没有统一入口：

| 配置 | 位置 | 读写方 | 证据 |
|---|---|---|---|
| 当前主题名 | `~/.config/aos/theme` | `aos-theme` CLI / 合成器 | `aos-ipc/theme.rs:490-509` |
| 明暗模式 | `~/.local/state/aos/theme` | 合成器 | `state.rs:145-159, 815-825` |
| 语言 | `~/.config/aos/locale` | 合成器 + 各 shell 进程各自读 | `locale.rs:49-93`, `i18n.rs`, `panel/main.rs:443-458` |
| 显示拓扑 | `~/.config/aos/display.conf` | 合成器 | `scale.rs:49-58` |
| 副驾策略/预算 | `~/.config/aos/copilot.json` | **panel 独占写** | `panel/settings.rs:3`, `agent-chat/main.rs:726-736` |
| 终端配色 | `~/.config/foot/foot.ini` | 合成器 retint | `aos-ipc/theme.rs:576-583` |
| 首启选择 | `~/.config/aos/welcome.json` | `aos-welcome` | `aos-welcome/main.rs:247-262` |

**关键缺口**：这些写入方各不相同（CLI、合成器、panel、welcome 各写各的），没有"一个意志接口统一落盘 + 广播 + 回滚"。Omarchy 的 `~/.config/**` 虽然也是散文件，但有 skills 给 agent 明确的"写哪里、用什么命令写、写完怎么生效"的统一规则；AOS 的 `skills/aos-theme/SKILL.md` 是**面向开发者改源码**（`theme.slint`）的，不是面向 agent 改运行时配置的。

## 2.2 "agent 活在固定程序里"的代码证据

这是用户最在意的一点，逐条落地：

1. **agent 是独立进程 + 独立 systemd 服务**：`aos-agent-chat` 有 `[[bin]]`（`aos-agent-chat/Cargo.toml`）、有自己的 `main()` 主循环（`main.rs:72-412`）、`aos-agent-chat.service` 里 `ExecStart=/usr/libexec/aos/aos-agent-chat; Restart=on-failure`，并被 `aos-shell.target` 编排（[aos-agent-chat.service](file:///Users/amyyu12/Documents/aos/os/rootfs/usr/lib/systemd/user/aos-agent-chat.service)）。它 `PartOf=aos-shell.target`——合成器退出它就得退。
2. **agent 与状态权威之间是 socket 边界**：agent 只能 `IpcClient::connect(default_socket_path())` 后 `send(Request::…)`（`agent-chat/main.rs:96-105`），所有意图穿越 `proto.rs` 的 `Request` 枚举（当前 67 变体，`proto.rs:263-482`）。它**不是** `AosState` 的一部分（对比 `AosState` 字段列表 `state.rs:220-395`，里面只有 `copilot_mode/task/detail/observe/permissions/budget` 这些**被动缓存**，见 `state.rs` 副驾字段段），没有 `agent_identity`、`agent_will` 之类"系统级主体"字段。
3. **agent 能做的事被钉死在协议里**：agent 上报 `AgentReply/AgentStatus/AgentStep/AgentTrace/AgentUsage`，请求授权 `AgentPermissionReply`，改模型 `AgentModelSave`——全是"对话/状态"类。协议里**没有任何 `Request` 让 agent 写系统配置**：没有 `Request::SetTheme`（主题是 `ApplyTheme`，由 UI/picker 发起，agent 不天然持有）、没有 `Request::WriteConfig`、没有 `Request::InstallPlugin`。agent 就算"想"改系统，也没有动词。
4. **agent 的工具权限策略是"只读/拒绝"二选一**：`auto_reply()`（`main.rs:708-722`）对 `deny` 全拒、对 `read-only` 只放行 `read/list/glob/grep/webfetch/websearch/todoread`（`main.rs:719-723`）。**没有"system-mutate"这一类被显式建模**——改系统配置的动作要么走不到，要么被当作普通 shell 命令而无法审计。
5. **能改配置的是"人点 UI"**：主题切换入口是 `aos-theme picker`（`aos-theme/main.rs:470-479`）或快捷键 `Super+Shift+T`（`skills/aos-theme/SKILL.md`），链路 `picker → Request::ApplyTheme → ipc_bridge::apply_theme → set_current_name + broadcast ThemeChanged`（`ipc_bridge.rs:81-94, 347-348`）。agent 在这条链里缺席。

一句话：AOS 的 agent 是**坐在副驾座位上、只能说话和举手的乘客**；"OS 即 agent"要求它成为**持有方向盘、每个决策落到车辆状态上的驾驶员**。

## 2.3 生效机制差距：状态广播做得好，但缺"意志落盘 → 投影 → 回滚"闭环

AOS 其实已经有一个**做得不错**的热更新骨架，应复用而非重造：

- 主题广播：`Request::ApplyTheme/ToggleTheme` → `apply_theme()/toggle_theme()` → 改 `state.theme` / `state.theme_dark` → `set_current_name()` 落盘 → `apply_theme_side_effects()`（写 foot.ini + `aos-ime theme` 同步输入法）→ `broadcast_theme()` 发 `Event::ThemeChanged`（`ipc_bridge.rs:67-94, 222-227`）。
- 所有 shell 进程订阅后由 `apply_theme!` 宏把 `ActiveTheme` 写进 Slint `Theme` global（`aos-shell-kit/src/theme.rs:50-80`），**无需重启**。
- 语言热切换：合成器写 `~/.config/aos/locale`，各 shell 进程每个 Tick 读文件比对，变了就切（`panel/main.rs:443-458`）。

差距在于：

| 维度 | Omarchy | AOS 现状 | 证据 |
|---|---|---|---|
| 意图/投影分离 | `colors.toml` 意图 → 22 模板投影 | `theme.toml` 直接含全部具体色，无模板层；改一个主题要理解 `ThemeColors` 18 字段 | `aos-ipc/theme.rs:25-47` |
| 配置写入主体 | skills 教 agent 写；命令族统一 | 4+ 个主体各写各的，无统一入口 | §2.1 表 |
| 跨进程一致性 | hook + 事件 + watcher | 500ms 固定 Tick 轮询 IPC/文件，非事件驱动 | `aos-shell-kit/run.rs:311-314`（分析文档 D-SHELL-2） |
| 原子切换 | staging `next-theme` → `mv` 原子替换 + generation 令牌防竞态 | 直接改内存 `state.theme`，无 staging、无版本号 | `ipc_bridge.rs:81-94` vs [omarchy-theme-set L468-572](https://raw.githubusercontent.com/omacom/omarchy/quattro/bin/omarchy-theme-set) |
| 回滚 | `omarchy refresh` 备份 + 重铺；bootc 无关 | 主题/配置无快照；只有 bootc `rollback` 管系统镜像 | `aos-update/main.rs:249-255` |
| agent 改系统的信任边界 | clone 主题过滤可执行内容 | 无"第三方配置过滤"机制 | §1.5 vs 全文搜索无对应实现 |

## 2.4 bootc 不可变与可写配置的边界（现状判断）

- 不可变：`/usr/libexec/aos/*`、`/usr/share/aos/{skills,themes}`、`/etc/aos/*`（`Containerfile:114-131`，`os/rootfs/etc/aos/*`）。`aos-update upgrade/rollback` 走 `bootc upgrade` / `bootc rollback`，重启生效（`aos-update/main.rs:234-255`）。
- 可写：`~/.config/aos/*`、`~/.local/state/aos/*`（bootc 的 `/var`/home 在部署间保留）。**这意味着 home 下的配置天然不会被 bootc 更新覆盖**——与 Omarchy 的隔离思路一致，可直接继承。
- **冲突点**：bootc 冻住 `/usr`，而"OS 即 agent"要 agent 持续改写系统状态。解法不是让 agent 写 `/usr`，而是明确 **agent 的意志只作用于 home 的可写配置层 + IPC 广播的活动状态**，systemd 服务与二进制保持不可变。这条边界要在设计里写死（见 §3.4）。

## 2.5 编译发布链现状缺口（对照终极目标，代码级）

"完整编译发布"要求整机从**我们验证过的源码**构建、可复现、可验证。对照 AOS 现有 `build/` 链，逐条代码级缺口：

| 环节 | 现有代码 | 满足"完整编译"吗 | 缺口 |
|---|---|---|---|
| 基础镜像 | `os/Containerfile:11-12` `ARG AOS_BASE=quay.io/fedora/fedora-bootc:44; FROM ${AOS_BASE}` | 否 | FROM 别人构建好的 bootc 镜像，非自编译；`--build-arg AOS_BASE=localhost/...` 只是换源，仍是二进制底座 |
| 内核 | `Containerfile:43-52` 装 koji 历史 `kernel-*.rpm` | 否 | 内核是发行件 RPM，非本机源码树编译 |
| i915 模块 | `Containerfile:55-70` 下游补丁编译，覆盖一个 `.ko.xz` | 部分 | 有源码编译动作，但基线是发行内核源码树 + 第三方补丁，未纳入我们的 reproducible 校验 |
| 闭源固件 | `Containerfile:29-30` Intel GPU blob；`Containerfile:88-100` RPM Fusion **nonfree** `wl.ko` | 否 | blob 与非自由模块进入默认底座 |
| 自研 shell | `build/build-shell.sh:58` `cargo build --workspace`，`:63` install 到 `build/shell/` | 是 | 这是唯一真正自编译的部分；`build-image.sh:44-48` 有"产物比源码旧"的防呆警告但非强校验 |
| Agent 引擎 | `build/fetch-opencode.sh:31-45` 从 npm 下载 tarball + SHA256 校验 | 否 | 引擎是二进制 blob，仅哈希锁定、无源码编译；`os/vendor/opencode.lock` 记版本/哈希 |
| 工具链 | `Containerfile:103-110` mise 从 CDN tarball | 否 | 唯一哈希校验缺失（`MISE_URL` 仅内网镜像，非源码） |
| 镜像验证 | `build/verify-image.sh:17-145` buildah chroot 内查文件存在、`ldd` 缺库、命令可用 | 部分 | 只验"装齐了没"，不验"是否源码可复现 / blob 占比 / 许可证" |
| 发布校验 | `build/release.sh:41-44` 对 ISO/qcow2/raw 做 `sha256sum` | 部分 | 有校验和，但无签名、无 SBOM、无 source-to-image 映射 |

**结论**：现状是"自编译 shell + 拼装发行底座"的混合链，满足"可用/可回滚"，**不满足"完全可控 + 完整编译"**。要达到地基目标，编译链需要补的不是可塑配置层本身，而是 §3.4 列出的三项前置能力。

---

# 第三部分：OS 即 Agent 的可塑配置层设计（核心产出）

## 3.1 架构总览：把"agent"从进程提升为系统主体

设计一个贯穿全程的概念：**AgentSelf（系统级 agent 身份）** —— 它不是新开一个进程，而是把"agent"变成 `AosState` 里一个**持续存在的主体**，与"用户"平级，拥有可被授权的配置写入权。配置层是它的意志接口。

三层结构（对应 Omarchy 的"底座 / 用户配置 / 状态"）：

```mermaid
flowchart LR
    subgraph IMM["不可变底座 bootc（agent 只读）"]
        BIN["/usr/libexec/aos/*<br/>/usr/share/aos/{skills,themes}<br/>/etc/aos/*"]
    end
    subgraph WILL["可塑意志层（新设计，落 home）"]
        SCHEMA["aos-config schema<br/>~/.config/aos/state.toml<br/>单一意图文档 + JSON Schema"]
        LEDGER["变更账本 ledger<br/>~/.local/state/aos/will.jsonl<br/>每次意志落盘=一条带签名的变更"]
        TPL["投影模板<br/>~/.config/aos/templates/*.tpl<br/>(借鉴 default/themed)"]
    end
    subgraph RUNTIME["活动状态（现有，复用）"]
        AOSSTATE["AosState<br/>+ agent_self 字段（新增）<br/>ThemeChanged/LocaleChanged 广播"]
    end
    BIN -->|"只读: skills/主题/命令"| WILL
    SCHEMA -->|"校验后 apply"| LEDGER
    LEDGER --> TPL --> AOSSTATE
    AOSSTATE -->|"IPC Event"| SHELL["所有 shell 进程<br/>apply_theme! 宏即时换色"]
```

## 3.2 模块划分与数据模型

### 3.2.1 配置 schema：单一意图文档 `state.toml`

借鉴 Omarchy `colors.toml` 的"意图驱动投影"，但把范围从主题扩到整个可塑层。新增 `aos-ipc/src/will.rs`，定义强类型 schema（AOS 已有 `ThemePackage`/`ActiveTheme` 可复用为其中 `theme` 段）。

```rust
// compositor/crates/aos-ipc/src/will.rs（新增）
pub struct WillState {                    // ~/.config/aos/state.toml 的强类型映射
    pub version: u32,                     // schema 版本，迁移用
    pub theme: ThemeSelection,            // { package: String, dark: bool } —— 复用 theme.rs
    pub locale: String,                   // zh/en
    pub display: DisplaySelection,        // scale/mode，复用 scale.rs 的解析
    pub bar: BarSelection,                // 布局，对齐 shell.json
    pub bindings: BindingOverrides,       // 快捷键覆盖（对齐 hyprland.lua 思路）
    pub defaults: DefaultApps,            // browser/terminal/editor/agent
    pub plugins: Vec<PluginRef>,          // { id, source(git), enabled, section }
    pub hooks: Vec<HookRef>,              // { event, path, sha256 }
}

pub struct WillMutation {                // 一条意志 = 一次原子变更（写进 ledger）
    pub id: u64,                          // 单调递增，= generation
    pub ts: String,                       // RFC3339
    pub actor: Actor,                     // User | Agent { model, session }
    pub path: String,                     // "theme.package" 之类点分路径
    pub old: serde_json::Value,
    pub new: serde_json::Value,
    pub reason: String,                   // agent 给出的自然语言理由（可审计）
    pub signature: Option<String>,        // 高权限变更的签名/hmac
}
```

理由：`ThemePackage` 的 18 个语义色槽（`theme.rs:25-47`）继续作为"主题意图"，`state.toml` 只存**选择**（哪个包、明暗），不存具体色值——这样 agent 说"换主题"只写一个字符串，投影由系统生成，和 Omarchy 完全同构。

### 3.2.2 模块清单

| 模块 | 位置 | 职责 | 复用/新增 |
|---|---|---|---|
| `will.rs` schema + 解析 | `aos-ipc/src/will.rs` | 定义 `WillState`/`WillMutation`，TOML 读写、点分路径 patch、JSON Schema 导出 | **新增** |
| `AgentSelf` 主体 | `aos-comp/src/state.rs` 增字段 | 记录 agent 身份、授权范围、当前 session；让 agent 从"客人"变"主体" | 改现有 `AosState` |
| 意志网关 | `aos-comp/src/ipc_bridge.rs` 增分支 | 收 `Request::Will*` 请求，校验授权 → 写 state.toml → 追加 ledger → 应用投影 → 广播 | 改现有 |
| 投影器 | `aos-comp/src/will_apply.rs` | 把 `WillState` 差异转成具体副作用（改 theme/locale/display/bar、写 foot.ini、调 hook） | **新增**，复用 `ipc_bridge::apply_theme` 等 |
| 账本 | `aos-ipc/src/will.rs` + `aos-comp` 写 | `~/.local/state/aos/will.jsonl` append-only，支持快照与回滚 | **新增** |
| CLI `aos-will` | `compositor/crates/aos-will/` | 给 agent/用户用：`aos will get/set/patch/diff/rollback/snapshot`，--json 输出 | **新增 crate** |
| 出厂默认声明 | `os/rootfs/etc/aos/will.default.toml` | 源码树声明的默认值，编译链可验证；`aos-welcome` 据此派生用户配置 | **新增**（地基契约，见 §3.4.2） |
| skills 更新 | `skills/aos-*/SKILL.md` + 新增 `skills/aos-will/SKILL.md` | 告诉 agent：意图写 `state.toml`、用 `aos will`、禁止改 `/usr` | 改 + 新增 |

### 3.2.3 读写路径与事件流

```mermaid
sequenceDiagram
    participant A as agent (aos-agent-chat<br/>或任意 harness)
    participant GW as 意志网关<br/>aos-comp ipc_bridge
    participant W as WillState<br/>~/.config/aos/state.toml
    participant L as ledger<br/>~/.local/state/aos/will.jsonl
    participant AP as 投影器 will_apply
    participant ST as AosState
    participant SH as 所有 shell 进程

    A->>GW: Request::WillPatch {actor, path, new, reason}
    GW->>GW: 校验 Actor 授权(auto_reply 策略扩展 system-mutate)
    GW->>W: 读旧值 → 点分 patch → 原子写(temp+rename)
    GW->>L: append WillMutation{id=generation, old,new,reason}
    GW->>AP: apply(diff)
    AP->>AP: theme→写 foot.ini + reload wallpaper<br/>locale→写 locale 文件<br/>plugin→clone/enable<br/>hook→执行 theme-set.d
    AP->>ST: 更新权威字段 + agent_self.last_will=id
    ST->>SH: broadcast Event::WillChanged {generation, patch 摘要}<br/>+ ThemeChanged/LocaleChanged(现有)
    SH->>SH: apply_theme! 宏即时换色 / sync_lang 换语言（无需重启）
    GW-->>A: Event::WillApplied{id, ok}（带关联 id，见 D-IPC-4）
```

**关键**：agent 不再"产出一段文本让 UI 去改"，而是**直接提交一条带身份和理由的意志变更**，系统校验后落盘、投影、广播。这就是"agent 每个决策落盘成系统新状态"。

## 3.3 协议需要的改动

在 `proto.rs` 的 `Event`（`proto.rs:61-258`）与 `Request`（`proto.rs:263-482`）各加最小集合：

```rust
// Request（新增）
WillGet,                                              // 回复 WillState 快照
WillPatch { actor: Actor, path: String, new: Value, reason: String },
WillSnapshot { label: String },                       // 存一帧到 ledger
WillRollback { to_generation: u64 },
WillRegisterHook { event: String, path: String },     // 借鉴 omarchy hook install

// Event（新增）
WillChanged { generation: u64, actor: Actor, path: String, reason: String },
WillApplied { request_id: u64, generation: u64, ok: bool, error: String },
```

顺带修两项现存的协议债（来自分析文档，非本轮新发现但本项目强相关）：

- **D-IPC-4：无 request-reply 关联 id**。`WillApplied` 必须带 `request_id`；建议给整个 `Request` 枚举加 `#[serde(default)] request_id: u64`，回复 Event 携带，避免多个 agent 并发写配置时串扰。这是"agent 改系统"正确性的前提。
- **D-IPC-2：`String` 弱类型**（`proto.rs` 中 117 次）。新增路径用强类型枚举 `WillPath`（编译期约束可写字段），别再加裸 `String`。

## 3.4 与不可变 bootc 底座 + 自主编译链的兼容策略（核心冲突的解法）

这里有**两个**冲突要同时解：① bootc 不可变 vs agent 持续改写；② 地基"完整编译发布" vs 配置层"agent 可改写且可复现/可回滚/可验证"。解法是划清作用域，并把配置纳入编译链的信任模型。

### 3.4.1 agent 意志与不可变镜像的边界（同原设计）

1. **agent 永不写 `/usr`**：二进制、skills、内置主题、systemd 单元保持 bootc 不可变（`Containerfile:114-131`）。agent 的意志只落在 `~/.config/aos/state.toml` 与 `~/.local/state/aos/will.jsonl`——bootc 部署间保留，天然隔离更新。这把 Omarchy 的"NEVER edit /usr/share/omarchy"规则**制度化**为协议校验（网关拒绝任何指向 `/usr` 的 patch）。
2. **配置也要 git 化 / 快照化，与 bootc 回滚对齐**：`will.jsonl` 是 append-only 账本，每条 = 一次系统状态变更 + actor + reason；`aos will snapshot` 打标签。`bootc rollback` 换镜像后，`aos will rollback --to-generation N` 把配置层恢复到对应帧。**镜像回滚 + 配置回滚成对执行**才不会"新镜像 + 旧配置"错配。
3. **生效方式分层**（抄 Omarchy 三机制）：
   - **热重载**（不重启）：theme / locale / bar / bindings → 广播 `WillChanged` + 现有 `ThemeChanged`/`LocaleChanged`，shell 进程 apply 宏即时生效（复用 `theme.rs:50-80`、`panel/main.rs:443`）。
   - **轻量副作用**：写 `foot.ini`（已有 `aos-ipc/theme.rs:576-583`）、`aos-ime theme`（已有 `locale.rs:111-115`）、壁纸重载（`state.rs:841-843`）。
   - **需重启的服务**：systemd 单元变更、内核/驱动——**agent 不允许直接改**（不在 `WillPath` 枚举里），只能提出建议由人执行，保持不可变底座的尊严。
4. **原子性**：`state.toml` 写入用 temp + rename；ledger 先写后 apply（WAL 思路），崩溃后重放 ledger 可恢复到一致的 `WillState`。这补上 Omarchy 的 generation 令牌/atomic mv 思路（`omarchy-theme-set L468-572`）。

### 3.4.2 地基硬约束：可塑配置层必须是"可被编译链验证/复现/回滚"的

终极目标要求"我们自己完整编译发布整机"。这不是把 agent 排除在配置之外，而是给配置层加一个**双向契约**：运行时 agent 可写 home 配置；编译链能把这些配置当作**源码输入**纳入可控构建与验证。

**配置作为源码输入到镜像构建（config-as-source）**：

- 镜像内出厂默认配置来自镜像内的**可控源码树**（`os/rootfs/etc/aos/*`、`themes/*.toml`、`skills/*`，`Containerfile:125-131`）。这些文件在 git 里、有 hash、随镜像一起被验证。
- 用户/agent 的运行时配置在 `~/.config/aos/state.toml`，不进镜像。但**首次启动的默认值**由构建时写入 `os/rootfs/etc/aos/will.default.toml`（新增），编译链可验证其内容 = 源码树声明值。`aos-welcome` 现有的"写 `~/.config/aos/theme`"逻辑（`aos-welcome/main.rs:247-262`）改为从 `will.default.toml` 派生，形成"源码默认 → 用户配置"的可追溯链。
- **可复现**：同一份源码 + 同一份 `will.default.toml` + 锁定的依赖版本 → 同一镜像。`build/build-image.sh:44-48` 已有"产物比源码旧则告警"的雏形，升级为强校验：把 `git rev-parse HEAD` 与所有 `.lock`/`.tpl`/`themes` 的 hash 写进镜像标签与 `RELEASE.txt`（`build/release.sh:45-50` 已有 `RELEASE.txt`，扩展字段即可）。

**"编译发布链本身"要达到地基目标的前置改造**（对照 §2.5 的代码级缺口，三项最小集）：

1. **可控源码底座**：把 `FROM quay.io/fedora/fedora-bootc:44`（`Containerfile:11-12`）替换为"从我们验证过的源码树构建的 base"——短期可保留 bootc 形态但固定到自托管的、已审源的镜像并附 SBOM；中期实现内核与关键包从源码构建，摆脱 koji RPM（`Containerfile:43-52`）与第三方 blob（`Containerfile:29-30`、`88-100`）。闭源驱动/固件按 §1.10 降级为可选层，不进默认底座。
2. **agent 引擎可编译化**：`build/fetch-opencode.sh` 目前下载 npm 二进制（`:31-45`）。要么改为从源码构建引擎并纳入 workspace，要么明确标注为"可选层、哈希锁定、SBOM 记录"，绝不宣称"完整编译"。这是地基与功能对齐冲突的最尖锐点（§1.10）。
3. **验证链升级**：`build/verify-image.sh`（`:17-145`）当前只查"文件在不在、ldd 缺不缺库"。扩展为：① 校验所有 blob/非源码组件的 SBOM 清单与许可证；② 校验镜像内 `will.default.toml` == 源码树声明值；③ source-to-image 映射（每个 `/usr/libexec/aos/*` 对应一个 `compositor/crates/*` 的 commit）。`build/release.sh:41-44` 的 SHA256SUMS 升级为签名 + SBOM 附件。

**集成关系**（配置层与编译链如何咬合）：

```mermaid
flowchart TD
    SRC["可控源码树<br/>compositor/crates/*<br/>themes/*.toml · skills/*<br/>os/rootfs/etc/aos/will.default.toml"] --> BUILD["编译发布链<br/>build-shell.sh(cargo build)<br/>→ Containerfile → build-image.sh<br/>→ verify-image.sh(扩展) → release.sh(签名+SBOM)"]
    BUILD --> IMG["bootc 不可变镜像<br/>含 will.default.toml<br/>+ SBOM + source映射"]
    IMG --> BOOT["开机：aos-welcome 从<br/>will.default.toml 派生<br/>~/.config/aos/state.toml"]
    BOOT --> AGENT["运行时：agent 通过<br/>WillPatch 改写 state.toml<br/>+ will.jsonl 记账"]
    AGENT --> REVERT["aos will rollback 回滚到<br/>任意 generation 或出厂默认"]
    REVERT -->|"回到 will.default.toml"| BOOT
    BUILD -.->|"git HEAD + hash 锁定<br/>保证可复现"| IMG
```

**一句话**：agent 的意志作用于 home 的运行时配置层（可变、可回滚），编译链作用于镜像的出厂默认层（可控、可复现、可验证），二者通过 `will.default.toml` 这一"源码声明的默认值"衔接——既不牺牲 agent 可塑性，也不破坏"完整编译发布"的地基。

## 3.5 复用 / 新增 / 改协议 一览

- **直接复用**：`aos-ipc::theme::{ThemePackage, ActiveTheme, apply_terminal, current, set_current_name}`（整个主题子系统）；`apply_theme!` Slint 宏；`ipc_bridge::{apply_theme, toggle_theme, broadcast_theme}`；`AosState` 权威与订阅模型；`aos-shell-kit::run` 的 Tick + IPC 框架；`scale.rs`/`locale.rs` 的配置解析。
- **新增**：`aos-ipc/src/will.rs`（schema + ledger + patch）、`aos-comp/src/will_apply.rs`（投影器）、`aos-will` crate（CLI）、`skills/aos-will/SKILL.md`；地基侧新增 `os/rootfs/etc/aos/will.default.toml`（出厂默认声明，§3.4.2）。
- **改协议**：`proto.rs` 的 Event/Request 加 `Will*` 系列 + `request_id`（§3.3）；`theme.rs` 增"从 `WillState` 读取选择"的入口；`ipc_bridge.rs` 增网关分支；`state.rs` 增 `agent_self`/`will_generation` 字段。
- **改编译链**（地基硬约束，§3.4.2）：`aos-welcome/main.rs:247-262` 改为从 `will.default.toml` 派生默认配置；`build/verify-image.sh` 增 SBOM/许可证校验、`will.default.toml` 一致性校验、source-to-image 映射；`build/release.sh:41-44` 的 SHA256SUMS 升级为签名 + SBOM；`build/fetch-opencode.sh` 与 `Containerfile:11-12,43-52,88-100` 的二进制/闭源依赖按 §1.10 降级为可选层或替换来源。此项不改变 `Request` 协议，但改变"什么算一次合格发布"。

## 3.6 关键设计决策（备选 + 推荐）

**决策 A：agent 身份放哪？**
- 方案 1：新起常驻 `aos-agent-self.service` 与合成器并列。利：隔离；弊：又多一个"活在固定程序里"的进程，违背用户原话。
- 方案 2（**推荐**）：`AgentSelf` 作为 `AosState` 的一等字段，agent-chat 只是它的"执行器之一"。利：agent 与状态权威同址，符合"OS 即 agent"；不同 harness 的 agent 通过 IPC 挂到同一个 `AgentSelf`。
- 方案 3：纯内核态/独立守护。过重，否决。

**决策 B：配置落点用单文件还是散文件？**
- 方案 1：完全照抄 Omarchy 散文件（`~/.config/aos/theme`、`locale`…现状即是）。利：兼容性好；弊：无统一入口、无原子性、agent 要懂 N 种格式。
- 方案 2（**推荐**）：新增单一意图文档 `~/.config/aos/state.toml` 作为权威，旧散文件作为**投影**保留兼容（现有进程照读，无需改动）。利：agent 只写一处、可校验可回滚、平滑迁移；弊：需写一次双向同步。
- 方案 3：SQLite。破坏"everything is a text file"与 git 化，否决。

**决策 C：agent 写配置的授权模型？**
- 方案 1：完全信任 agent，随意写。风险不可接受（clone 插件/主题的代码执行面，见 §1.5）。
- 方案 2（**推荐**）：扩展现有 `auto_reply()` 策略（`main.rs:708-722`）加第三类 `system-mutate`：低风险字段（theme/locale/bar）可由 agent 直接提交并记账；高风险字段（bindings/plugin/source/snapshot）需人确认；`/usr` 路径与 systemd/内核字段一律拒绝。第三方插件/主题同样套用 Omarchy 的"过滤可执行内容"规则。
- 方案 3：全需人确认。安全但让"OS 即 agent"退化为"agent 提建议"，否决。

## 3.7 开源可控地基与 Omarchy 功能矩阵的冲突及取舍

本节正面回答终极目标与"功能全对齐"的冲突，给后续决策提供依据。证据级语言，不做规划。

### 3.7.1 地基硬约束与优先级

用户原话："**我的终极目标是，aos是在一套完全开源可控的linux代码上，我们进行的完整编译发布的。**" 这是**地基硬约束**，优先级高于"功能矩阵全对齐 Omarchy"（中层）与"OS 即 Agent"（顶层）。当三者冲突时，默认按**地基优先**处理：功能降级为可选层、找开源替代、或放弃；绝不为对齐功能把不可控二进制写进"默认开机即依赖"的底座（§1.10 已列出 AOS 自身当前不达标的证据）。

### 3.7.2 冲突项逐条取证与取舍

| Omarchy / 功能矩阵项 | 冲突证据 | 取舍选项（放弃 / 开源替代 / 隔离可选层） | 默认（地基优先） |
|---|---|---|---|
| 20+ 商业 CLI agent（Claude/Codex/Grok/Cursor 等） | 闭源商业订阅，二进制与遥测不可源码审计（[omarchy-agent-usage-*](https://github.com/omacom/omarchy/tree/quattro/bin)） | 放弃默认内置；保留 agent 抽象协议；用户自行登录时按需拉取 | **隔离为可选层**：协议对齐、二进制不进默认镜像 |
| 本地模型权重（Inkling/Qwen 等） | 权重非"可编译源码"，license 与权重开源程度不一（有 Apache/MIT 也有带使用限制的） | 只内置开源许可权重；其余用户自带 | **开源替代 + 可选层**：默认只放可自由分发的权重 |
| Steam / Proton / Chrome | 二进制 blob / 闭源运行时，无法源码级验证 | Flatpak 沙箱内按需装，不进 base 镜像 | **隔离为可选层**（AOS 已装 `flatpak`，`os/packages/net.list`） |
| NVIDIA 专有驱动 | 闭源内核模块，与"完整编译"直接矛盾 | 只支持 AMD/Intel 开源栈；NVIDIA 用户知情自装 | **地基默认放弃**，可选层提示 |
| Windows VM | 依赖闭源 Windows 客户机镜像/授权 | 支持开源客户机（Linux 虚拟机）；Windows 由用户自带介质 | **隔离为可选层**，默认镜像不含 Windows |
| AOS 现状：Fedora bootc 底座 | `FROM quay.io/fedora/fedora-bootc:44`（`Containerfile:11-12`）为别人构建的二进制底座 | 短期固定到自托管已审源镜像；中期从源码全量构建 | **地基缺口**，见 §3.4.2 前置改造① |
| AOS 现状：i915 / Intel GPU 固件 blob | `adlp_dmc.bin.xz`/`adlp_guc_70.bin.xz`（`Containerfile:29-30`、`verify-image.sh:20-23`）；`intel-gpu-firmware`（`os/packages/base.list`）为闭源固件 | 保留必要固件但标注例外；推动开源固件替代 | **地基缺口**，显式列入 SBOM 例外清单（§3.4.2） |
| AOS 现状：OpenCode 引擎 | npm 下载的独立二进制（`build/fetch-opencode.sh:31-45`、`os/vendor/opencode.lock`） | 源码编译替代，或明确标"可选层 + 哈希锁定 + SBOM" | **地基缺口**，见 §3.4.2 前置改造② |

### 3.7.3 两个"编译发布"概念必须区分（不可混为一谈）

这是本节最容易被混淆、也最关键的一点：

1. **整机镜像由我们 bootc 完整编译发布** —— 这是**构建交付链**：`build/build-shell.sh:58`（cargo 编译自研 crate）→ `os/Containerfile`（组装）→ `build/build-image.sh`（podman build）→ `build/build-iso.sh` / `build-root-image.sh`（安装载荷）→ `build/release.sh`（产物 + SHA256SUMS）。**AOS 现状已经在做这条链**（§2.5 已逐环节取证）。它解决的是"我们能否自己产出并签名一个整机镜像"，答案是能。
2. **上层 agent / 模型 / 应用是源码可编译，还是引入二进制 blob** —— 这才是"**完全开源可控**"的真正缺口。整机链再完整，只要默认镜像里含 npm 二进制引擎（`fetch-opencode.sh`）、别人构建的 bootc 底座（`Containerfile:11`）、闭源固件（`Containerfile:29-30`），就不能宣称"完全开源可控"。

**结论**：概念①已达标（链存在、可签名、可回滚）；概念②是当前真正的地基缺口（§2.5 逐条判定）。地基优先意味着优先补概念②，而不是继续在概念①上堆功能。

### 3.7.4 给后续决策的依据（可直接对齐 / 找替代 / 只进可选层）

- **可直接对齐**（本身开源可控或纯文本/协议）：主题与配色（`themes/*.toml`，纯文本）、config-as-source 意图文档（§3.4.2）、skills/AGENTS 知识注入（纯文本）、agent 抽象协议（`aos-ipc/proto.rs`）、shell/HUD/菜单自研 crate（cargo 源码编译）、hook 机制。这些都是**地基与功能对齐的交集**，应优先做（MVP 正在此列）。
- **必须找开源替代**：agent 引擎（OpenCode 二进制 → 源码可编译引擎）、基础镜像（fedora-bootc FROM → 自托管审源或源码构建）、i915 固件（推动开源替代，暂列 SBOM 例外）、本地模型权重（只保留自由许可）。
- **只能进可选层**：商业 CLI agent 订阅、Steam/Proton/Chrome、NVIDIA 驱动、Windows VM、带使用限制的模型权重——不进默认镜像，用户知情按需启用。

这条分界线直接约束 §3.4 的兼容策略：**agent 的意志接口（`WillPath`）里只允许写入"可控源码输入"派生的配置字段**，任何需要引入不可控二进制的"配置"（如 `plugin.source` 指向闭源仓库、`agent.engine` 指向 npm blob）必须走可选层授权，不进默认底座。

---

# 第四部分：落地切片 —— 第一个可验证的最小闭环

**目标**：`agent 说一句"换成 Tokyo Night" → 全系统即时变色，且这次决策落盘为一条可回滚的意志记录`。

选它作为 MVP 的理由：AOS 已有完整的主题广播与即时换色链（`ipc_bridge.rs:81-94` + `apply_theme!`），本切片只需补上**"agent 能发起 + 落盘记账 + 可回滚"**三件缺口，不重写渲染，风险最低、验证最直观。

## 4.1 要改的文件与函数（精确落点）

| 文件 | 改动 | 具体函数/位置 |
|---|---|---|
| `compositor/crates/aos-ipc/src/proto.rs` | 加 `Request::WillPatch{actor,path,new,reason}`、`Request::WillRollback{to_generation}`、`Event::WillChanged{generation,…}`、`Event::WillApplied{request_id,…}`；给 `Request` 加 `request_id` 字段 | `Event` 枚举 `proto.rs:61-258`、`Request` 枚举 `proto.rs:263-482` 末尾追加 |
| `compositor/crates/aos-ipc/src/will.rs`（新增） | 定义 `WillState`（只先含 `theme` 段）、`WillMutation`、点分 patch 与 ledger append/read | 新文件；`WillState` 复用 `crate::theme::ThemePackage` |
| `compositor/crates/aos-comp/src/state.rs` | `AosState` 增 `will_generation: u64`、`agent_self: AgentSelf` 两字段并初始化 | 字段区 `state.rs:220-395`；`AosState::new` `state.rs:393-515` |
| `compositor/crates/aos-comp/src/ipc_bridge.rs` | 新增网关分支：收 `WillPatch{path:"theme.package"}` → 校验 → 写 `state.toml` → 追加 ledger → 调 `apply_theme()` → broadcast `WillChanged` + `WillApplied` | `dispatch` 的 match `ipc_bridge.rs:347-348` 附近；复用 `apply_theme`（`ipc_bridge.rs:81-94`） |
| `compositor/crates/aos-agent-chat/src/main.rs` | 在 `dispatch()` 里识别"主题变更"意图（agent 输出结构化 tool call 或解析 `AgentReply` 指令），构造 `Request::WillPatch` 发给合成器；授权走 `auto_reply()` 扩展的 `system-mutate` 分支 | `dispatch()` `main.rs:474-571`；`auto_reply()` `main.rs:708-722` |
| `compositor/crates/aos-agent-chat/src/engine.rs` | （可选）给引擎注册一个 AOS 原生 tool `aos.will.patch`，使模型能结构化调用 | `Engine` `engine.rs:20-42`、prompt 路径 `engine.rs:116` |
| `compositor/crates/aos-will/`（新增 crate） | CLI：`aos will get / patch theme.package "Tokyo Night" --actor agent --reason "…" / snapshot / rollback` | 新 crate + `Cargo.toml`，加入 workspace 与 `Containerfile` 二进制清单（`Containerfile:117`） |
| `skills/aos-will/SKILL.md`（新增） | 教 agent：意图写 `state.toml`、用 `aos will`、禁止改 `/usr`、授权分级 | 新文件，参照 [omarchy SKILL.md](https://raw.githubusercontent.com/omacom/omarchy/quattro/default/agents/skills/omarchy/SKILL.md) 结构 |

## 4.2 数据流（本切片）

```mermaid
sequenceDiagram
    participant U as 用户
    participant C as aos-capsule / agent-panel
    participant AC as aos-agent-chat<br/>(AgentSelf 执行器)
    participant GW as 意志网关<br/>(ipc_bridge 新分支)
    participant W as state.toml + will.jsonl
    participant ST as AosState
    participant SH as Slint shell 进程

    U->>C: "换成 Tokyo Night"
    C->>AC: Event::AgentPrompt{text}
    AC->>AC: dispatch() 识别主题意图<br/>auto_reply(system-mutate)=允许
    AC->>GW: Request::WillPatch{actor:Agent, path:"theme.package", new:"Tokyo Night", reason, request_id:7}
    GW->>W: patch state.toml(原子写) + append WillMutation{id=++generation}
    GW->>GW: apply_theme("Tokyo Night")<br/>= load → set_current_name → foot.ini → side effects
    GW->>ST: state.theme=新包; agent_self.last_will=generation
    ST->>SH: Event::ThemeChanged{ActiveTheme} + Event::WillChanged{generation}
    SH->>SH: apply_theme! 宏即时换色（无需重启）
    GW-->>AC: Event::WillApplied{request_id:7, ok:true, generation}
    AC->>SH: Event::AgentReply{"已切换，记录为第 N 次意志"}
```

## 4.3 验收方式（怎么证明生效）

1. **即时性**：切前/切后各执行一次 `aos-capture --full`（`compositor/crates/aos-capture/src/main.rs:4-8`，截图落在 `~/Pictures/Screenshots/Screenshot-<时间戳>.png`），比对两张图里顶栏/HUD/面板/Agent 面板颜色一致改变；**不重启任何 shell 进程**（用 `systemctl --user status` 前后比对 PID 不变）。
2. **落盘**：`cat ~/.config/aos/state.toml` 见 `theme.package = "Tokyo Night"`；`tail ~/.local/state/aos/will.jsonl` 见一条含 `actor:Agent`、`reason:"用户请求"`、`generation=N` 的记录。
3. **身份闭环**：`aos-agent-panel` 显示"已切换，记录为第 N 次意志"——证明 agent 知道自己的决策变成了系统状态（用户要的"agent 是 OS"）。
4. **可回滚**：`aos will rollback --to-generation N-1` 后主题变回旧值并广播换色；证明意志层可逆。
5. **不可变底座未破**：`grep -R "Tokyo Night" /usr/share/aos/themes` 仍是原有内置主题、无 agent 写入；`bootc status` 部署 ID 不变。
6. **编译与测试**：`cargo test -p aos-ipc -p aos-comp -p aos-agent-chat` 通过；新增 will.rs 单测（patch/rollback/ledger 往返）、网关授权单测（agent 写 `/usr` 被拒、未授权字段被拒）。

---

# 第五部分：未取证 / 存疑项（诚实标注）

1. **Omarchy `quattro` 分支的 `omarchy update` 完整实现未逐行读**：只读了头部（`bin/omarchy-update` 的 keyring 同步段）与 SKILL/AGENTS 的约束描述。"包更新不覆盖 `~/.config`"这一结论来自文档明示与目录分层推断，**未拿到 update 脚本中逐文件保留 home 配置的直接代码行**。若要 100% 坐实，需通读 `bin/omarchy-update` 全文与 `migrations/`。
2. **Omarchy 当前实际发行版版本号**：官网与团队口径提到 4.6 / 2.51 秒安装 / systemd-boot + 自签 Secure Boot；`quattro` 分支的提交里出现 Voice、V4 router、Grok Build 等新特性，说明主线已演进。**本轮机制结论以 `quattro` 源码为准，官网 4.6 的描述仅作背景**，二者是否同一发布线未完全对齐。
3. **AOS 的 `/home` 持久化（已取证，结论明确）**：读 `installer/core/src/fstab.rs:6-12`，`render()` 只生成三条——`/boot`(ext4)、`/boot/efi`(vfat)、`/ostree/deploy/{os}/var → /var`(bind)，**没有任何 `/home` 挂载项**；`installer/core/src/partition.rs:20-23` 的 AOS 分区只有 `AOSESP/AOSBOOT/AOSROOT/AOSSTAGE`，**无独立 HOME 分区**；`installer/setup/src/engine.rs:581-584` 的 `ensure_mounts` 只挂 root/boot/esp；`os/rootfs/` 下只有 `etc/` 与 `usr/`（find 实测），**AOS 自己没有创建 `/home` 或 `/var/home` 软链**。结论：**AOS 没有独立 `/home` 分区，home 位于 AOSROOT 的 ostree 部署内；其跨部署持久性完全继承基础镜像 `quay.io/fedora/fedora-bootc:44`（`Containerfile:11-12`）的 `/home → /var/home` 标准软链，而 `/var` 由 fstab 显式 bind 到 `/ostree/deploy/{os}/var`。** 对设计的影响：`state.toml` 落 `~/.config/aos/` 在现有 bootc 底座下可跨升级保留；但 §3.4.2 自主编译若替换基础镜像，**必须显式保留 `/home → /var/home` 软链**，否则配置层跨升级丢失。更稳妥的选择：`will.jsonl` 账本改放 `/var/lib/aos/`（已被 `aos-update/main.rs:25` 的 `STATE_FILE` 使用、fstab 显式 bind、语义即持久状态），把持久性从"依赖基础镜像软链"升级为"AOS 自己掌控"。
4. **OpenCode 是否支持注册自定义 tool / MCP**：`engine.rs` 只实现了 HTTP `prompt_async` + SSE `/event`，未在本轮验证 OpenCode 引擎是否暴露 tool 注册接口。§4.1 的"给引擎注册 `aos.will.patch`"是可选项；MVP 也可退化为解析 `AgentReply` 中的结构化指令，不依赖引擎能力。
5. **`aos-agent-chat` 之外的 harness 如何接入 `AgentSelf`**：Omarchy 用 skills 软链把同一规则注入所有框架（§1.7）；AOS 的 skills 目前只在 `~/.local/share/aos/skills`（`aos-skills/main.rs:93-139`）。"任意 harness 的 agent 通过 IPC 挂到同一 AgentSelf"是设计目标，**未验证各 harness 是否都能发自定义 IPC Request**（多数 CLI agent 只能读写文件/执行命令，故 `aos-will` CLI 是必要适配层）。
6. **三方主题/插件过滤的哈希与签名**：Omarchy 用 `.git` 目录判断来源（`omarchy-theme-set`），AOS 设计里 `PluginRef`/`HookRef` 带 `sha256`（§3.2.1）——签名校验的密钥管理与 trust root 未在本轮展开，属后续安全设计。
7. **"完全开源可控"的可达程度未定量**：§1.10 与 §2.5 判定现状不满足地基，但"内核/基础镜像从源码全量自建"的工作量、可获得的开源替代组件清单、许可证合规性均未逐项取证——本文只给取舍框架与代码级缺口，不承诺某个具体开源替代一定可用。
8. **OpenCode 是否有可编译的开源替代**：`os/vendor/opencode.lock` 锁定 npm 二进制（`build/fetch-opencode.sh:31-45`）；是否存在功能等价、可源码编译的 agent 引擎未在本轮联网核实。§3.4.2 的"引擎可编译化"因此只列为前置改造项，未指定具体替代实现。
9. **SBOM / 签名的现有工具链**：`build/release.sh:41-44` 只有 SHA256SUMS，没有 SBOM 生成器或签名密钥管理；§3.4.2 扩展为签名+SBOM 需要的工具（syft/cosign 等）与密钥托管未在本轮验证环境可用性。

---

**前五部分完。** Omarchy 侧每条机制均有可访问的 GitHub 一手 URL；AOS 侧每条判断均可用 `文件:行号` 复核；未取证项已逐条标注，未做臆测。

---

# 第六部分：Agent 自己的知识层（2026-12-09 追加）

> 本部分接在第五部分之后，是同一份架构设计的追加章节，专门回答用户的新判断：
>
> > "agent 的知识是从哪里来的？我个人认为大模型只是给agent提供了一个逻辑单元，现在的agent都是等大模型的反馈，所以只是一个大模型的交互器，并不是一个真正的agent。"
>
> 性质同上：只到架构与代码级设计，不写代码、不写 PRD/里程碑/人日。取证仍以 AOS 真读源码（`文件:行号`）为准；业界一手结论引用主理人本轮联网查证结果，并诚实标注我未独立复核的部分（§6.6）。
>
> **一句预告**：AOS 其实已经有一块"agent 自己的知识"的雏形——`knowledge.jsonl`，由 `aos-agent-chat/src/learn.rs` 与 `aos-agentd` 共享、跨会话持久、agent 自己写、下一轮检索注入（`learn.rs:1-9,108-140,143-186`；`agentd/main.rs:270-275`）。本部分不是从零造知识层，而是**把这块雏形升级成三类结构化知识，并从 home 提升进 OS 源码树与编译链**。

## 6.0 为什么" augmented LLM "不是 agent 的知识

主理人查证的一手结论（我在此落实为架构约束，未独立复核原文，见 §6.6）：

- Anthropic《Building effective agents》："They are typically just LLMs using tools based on environmental feedback in a loop." 与 "LLMs dynamically direct their own processes and tool usage"——**控制中心是 LLM**。
- 其 "augmented LLM = LLM + retrieval + tools + memory" 中：检索是**现查**（每次 query 去外部库取）、工具是**现调**、memory 是**会话上下文、结束即失**。三者都不是"属于 agent 自身、跨会话积累、随这台机器的 OS 一起分发"的知识体。
- OpenAI file search / vector stores 同为外挂知识库，每次查询即时检索，归属权在平台/账户，不在 OS。
- **Reflexion（2303.11366）的核心思想正好是用户判断的学界版本**："固定模型参数 + 可更新的语言记忆"——模型不变，agent 下次看到的上下文变了，行为就变了。这正是"LLM=逻辑单元、知识属 OS（可替换 CPU + 可写硬盘）"的论文表述，可直接引用给用户作为背书。

> 业界自进化 agent 综述（主理人查证，本文作为**参考坐标**而非重查论文）：https://cloud.tencent.com/developer/article/2730778 ；一手论文：Reflexion 2303.11366 / ExpeL 2308.10144 / Agent Workflow Memory 2409.07429 / ReasoningBank 2509.25140 / EvolveR 2510.16079 / AgentEvolver 2511.10395 / Voyager 2305.16291。

**关键比喻（本部分的组织原则）**：

| 计算类比 | 对应 | 归属 | 断电 / 换实现后 |
|---|---|---|---|
| CPU（逻辑单元） | LLM | 模型厂商，可替换 | 换一个 CPU，程序还在 |
| 内存 | 会话 context | 会话级，结束即volatile | 断电即失 |
| 硬盘 | **agent 的知识** | **OS / 这台机器** | 换模型不变，重启仍在 |
| 持续运行的进程 | agent（有身份/生命周期/状态） | OS | 崩溃后从硬盘恢复 |

程序不是 CPU 的交互器；同理，agent 不该是 LLM 的交互器。**当 LLM 这个"CPU"不在线时，agent 的身份与知识必须仍在硬盘上**——这是本部分所有设计的判据。

## 6.1 定位与定义：什么才算"agent 自己的知识"

### 6.1.1 四种知识来源与归属

| 知识类别 | 内容 | 现在存在哪 | 归属 | 是否"agent 自己的" |
|---|---|---|---|---|
| 世界知识 | 通用语言/推理/常识 | 模型权重（OpenCode 引擎加载的外部模型，`engine.rs:116-134`） | 模型厂商 | ❌ 属模型，可替换 |
| **陈述性知识** | 这台机器是什么样：主题/locale/显示/已装技能/拓扑 | AosState（`state.rs:300-302`）散文件（`~/.config/aos/*`） | **OS** | ✅ 应属 OS |
| **程序性知识** | 怎么改这台机器：skills | `/usr/share/aos/skills`（`aos-skills/main.rs:21`、`Containerfile:125`） | **OS** | ✅ 应属 OS |
| **情节记忆** | 发生过什么：谁在何时因何改了什么、成功还是回滚 | `will.jsonl`（上一轮设计，尚未实现）+ 已有的 `knowledge.jsonl`（`learn.rs:31-33`） | **OS** | ✅ 应属 OS |

**结论**：后三类应属于 OS、跨模型持久，才是 agent 自己的知识；世界知识属模型厂商，是与 agent 解耦的"可替换 CPU"。

### 6.1.2 可判定标准（六条，缺一不可）

一条信息要算"agent 自己的知识"，必须同时满足：

1. **跨会话持久**：会话结束、桥重启、引擎重启后仍在（`learn.rs` 已满足——写盘）。
2. **跨模型不变**：换 provider/model（`main.rs:270-306` 的模型保存链）后内容不变。
3. **属于 OS 主体**：所有权在这台机器的 OS，而非某个 harness/账户；随整机编译发布、可审计、可回滚（用户本轮拍板边界）。
4. **agent 可写**：不只人能写，agent 能从自己的行动结果沉淀（现有 `learn.rs:143-186` 是雏形，但只沉淀对话摘要）。
5. **可结构化查询**：能被按相关度取切片，而非每次全量塞进 context（对应已知问题 `docs/known-issues.md:62-70` 的 7869 token 固定开销）。
6. **是"活出来"的**：由 agent 的行动—结果闭环归纳而来，不是只有人写的说明书。

### 6.1.3 与上一轮 AgentSelf / 可塑配置层的关系（诚实指出上一轮的不足）

- **关系**：可塑配置层（AgentSelf + `state.toml` + `will.jsonl` + skills，第三/四部分）是**意志接口**——agent 如何表达意志、把决策变成系统新状态；本部分的知识层是**认知基础**——agent 知道这台机器是什么、能怎么改、改过什么。配置层是"手"，知识层是"脑中的地图与记忆"。二者共用 `AgentSelf` 主体与 `will.jsonl` 账本。
- **上一轮设计的不足（必须承认）**：`AgentSelf + state.toml + skills + will.jsonl` 看着像知识层，但仍是**静态、被动**的：
  - `state.toml` 只是一个文件，agent 读它写它，**文件本身不理解任何东西**；
  - `skills` 是**人写给 agent 的说明书**，不是 agent 自己积累的知识（现有 `skills/aos-theme/SKILL.md` 通篇是"开发者改 `theme.slint` 源码"的步骤，不是运行时 agent 沉淀）；
  - `will.jsonl` 只是**流水账**，不归纳成"我学到了什么"。
  - 控制流仍是"拼 context → 等 LLM 反馈 → 执行 → 等反馈"（`main.rs:528-531`），中心还是 LLM（§6.4 取证）。
- 本部分把这三样从"被动文件"升级为"活的知识"：**会增量建模机器的心智模型、从成败改动中自沉淀的 skills、从流水账归纳出的经验**。

### 6.1.4 AOS 现状取证：知识雏形与其三处不足

```mermaid
flowchart LR
    subgraph EXIST["AOS 已有的知识雏形（真读源码）"]
        L["learn.rs<br/>context_block() L108-140<br/>remember() L143-186"]
        K["knowledge.jsonl<br/>learn.rs:31-33 与 agentd 共享<br/>agentd/main.rs:270-275"]
        AD["aos-agentd<br/>store.rs:26-39 StoredItem<br/>score.rs:14-24 Verdict<br/>config.rs:43-54 人格四轴"]
        SK["aos-skills<br/>main.rs:217-244 扫描<br/>main.rs:253-273 frontmatter"]
    end
    L -->|"写 source=conversation"| K
    AD -->|"写 source=feed + 去重/隔离/冲突"| K
    K -->|"字符二元组 overlap 取 top3"| L
    SK -->|"人写 SKILL.md，软链 OpenCode"| LLM["OpenCode 引擎<br/>engine.rs:116-134"]

    L -.-> GAP1["不足①：只沉淀对话摘要<br/>not 机器模型/做法/经验"]
    K -.-> GAP2["不足②：落 home 随机器各自积累<br/>not OS 源码树/编译链"]
    SK -.-> GAP3["不足③：人写只读<br/>not agent 自己长出来"]
```

三处不足的证据：`learn.rs:159-169` 写入的 `record` 只有 `title/summary/key/source=conversation`——是问答摘要，不是"怎么改主题"；`learn.rs:23-33` 路径在 `XDG_STATE_HOME/HOME` 下——不进镜像；`aos-skills/main.rs:283-324` 的 `template()` 把技能正文写死为固定步骤——由人生成，无沉淀回路。

## 6.2 三类 OS 侧知识的架构设计（核心产出）

### 6.2.0 总览与模块清单

```mermaid
flowchart TD
    subgraph SRC["OS 源码树（随镜像编译发布，可审计可回滚）"]
        BASE["os/rootfs/etc/aos/mind/baseline.toml<br/>出厂心智模型基线"]
        SKILLS["skills/*/SKILL.md<br/>含 distilled 命名空间"]
        EXP["os/rootfs/etc/aos/mind/experiences.jsonl<br/>出厂经验基线（可空）"]
    end
    subgraph RT["运行时（home / /var，bootc 升级保留）"]
        CUR["~/.local/state/aos/mind/current.json<br/>心智模型物化视图"]
        DRAFT["~/.local/state/aos/skills-drafts/<br/>skill 草稿"]
        LEXP["~/.local/state/aos/mind/experiences.jsonl<br/>运行时经验"]
        LEDGER["~/.local/state/aos/will.jsonl<br/>意志账本（上一轮设计）"]
    end
    subgraph SVC["新增/改造的知识服务"]
        MIND["aos-mind<br/>陈述性投影 + 情节归纳"]
        DISTILL["aos-skilldistill<br/>程序性沉淀"]
        CTX["context builder<br/>改造 augment_prompt"]
    end
    BASE -->|"首次物化"| CUR
    SKILLS -->|"可写 /usr 只读"| DRAFT
    EXP --> LEXP
    LEDGER --> DISTILL --> DRAFT
    LEDGER --> MIND --> LEXP
    CUR --> CTX
    DRAFT --> CTX
    LEXP --> CTX
    CTX -->|"相关切片，非全量"| LLM["LLM 逻辑单元<br/>被调用，非常驻中心"]
    DRAFT -.->|"review 采纳后回流"| SKILLS
```

**新增/改造模块清单**：

| 模块 | 位置 | 职责 | 复用基础 |
|---|---|---|---|
| 知识类型定义 | `compositor/crates/aos-ipc/src/mind.rs`（新增） | `MachineMind/ConfigView/Capability/Experience/EventRef` schema + 切片查询 | 复用 `aos-ipc/src/will.rs`（上一轮）的 `WillState/WillMutation` |
| 心智模型投影器 | `compositor/crates/aos-comp/src/mind_project.rs`（新增） | 订阅 `WillChanged/ThemeChanged/LocaleChanged` 增量更新 `current.json` | 复用 `ipc_bridge.rs:67-94` 广播、`state.rs:827-829 active_theme()` |
| 经验归纳器 | `compositor/crates/aos-agentd/src/distill.rs`（新增） | 读 `will.jsonl` + `knowledge.jsonl`，归纳 `Experience` | 复用 `store.rs:155-165 append()`、`score.rs:14-24 Verdict`、`learn.rs:78-94 overlap()` |
| Skill 沉淀器 | 并入 `distill.rs` | 成功改动 → `SKILL.md` 草稿；失败 → pitfalls | 复用 `aos-skills/main.rs:253-273 parse_meta()`、`:283-324 template()` |
| 统一上下文构建 | `aos-agent-chat/src/learn.rs` 改造 | `context_block()` 扩展为 `knowledge_context()`，三类知识按相关度出切片 | 现有 `learn.rs:108-140` |
| 直达执行器 | `aos-agent-chat/src/main.rs` `dispatch()` 改造 | 已知 skill / 纯查询不经 LLM 直接执行（§6.4） | 现有 `main.rs:474-571`、`auto_reply()` `main.rs:708-724` |
| 出厂基线 | `os/rootfs/etc/aos/mind/*`（新增） | 陈述性/情节性基线，编译链校验一致性 | 对照 `Containerfile:125-131` |

### 6.2.1 机器心智模型（陈述性）：从"每次现读散文件"到"持续更新的结构化认知"

**数据模型**（放 `aos-ipc`，供所有 crate 共享，强类型避免 `proto.rs` 的 `String` 弱类型债）：

```rust
// compositor/crates/aos-ipc/src/mind.rs（新增）
pub struct MachineMind {              // 这台机器"是什么样"的可查询快照
    pub version: u32,                 // schema 版本
    pub identity: AgentIdentity,      // 复用上一轮 AgentSelf：agent 的系统级身份
    pub config: ConfigView,           // 从 WillState + AosState 投影，不现读散文件
    pub capabilities: Vec<Capability>,
    pub observed_at: String,          // RFC3339 UTC，口径对齐 store.rs:196-198
    pub generation: u64,              // = 上一轮 will_generation，防止读旧快照
}
pub struct ConfigView {
    pub theme: String, pub dark: bool, pub locale: String,
    pub display: String, pub bar: String,
    pub installed_skills: Vec<String>, pub enabled_plugins: Vec<String>,
    pub immutable_base: String,       // bootc 部署 ID，只读底座标记
}
pub struct Capability {               // agent 的"动词表"，对齐 Omarchy 命令族
    pub name: String,                 // "theme.set" / "will.patch" / "skill.install"
    pub will_path: WillPath,          // 强类型可写路径（上一轮 §3.3），非裸 String
    pub risk: RiskLevel,              // Low | High | Forbidden（对应 auto_reply 分级）
    pub origin: String,               // "skill" | "ipc" | "baseline"
}
pub enum MindQuery {                  // 查询式注入，避免全量塞 context
    Field(String), Capability(String), ChangedSince { generation: u64 },
}
pub struct MindSlice { pub facts: Vec<String>, pub generation: u64 }
```

**五问回答**：

| 问 | 答 |
|---|---|
| 存哪 | 出厂基线 `os/rootfs/etc/aos/mind/baseline.toml`（源码树/git）；运行时物化视图 `~/.local/state/aos/mind/current.json`（home，bootc 跨部署保留，见第五部分 §5-3 的 `/var/home` 结论）。 |
| 谁写 | `aos-comp::mind_project`——合成器订阅自己的状态变更时增量更新（它已是状态权威，`state.rs:300-362`）；`current.json` 用 temp+rename 原子写（照抄 `store.rs:228-243 write_field()`）。agent 不直接写基线，只能通过 `Request::MindNote` 补充"观察"（进运行时层）。 |
| 谁读 | `aos-agent-chat` 的 `knowledge_context()`；`aos-hud`/`aos-starmap` 可读它做 UI（现有 `field.rs:92,254-268` 已在读 `knowledge.jsonl`）。 |
| 随系统事件更新 | 订阅现有 `Event::WillChanged`（上一轮）+ `Event::ThemeChanged/LocaleChanged`（`ipc_bridge.rs:67-94,222-227`），做**增量 patch** 而非每次全量重读散文件——这正是"不是每次现读"的落点。 |
| 进入 LLM context | `MindQuery::Field("theme")/ChangedSince{gen}` → 只返回相关 `MindSlice`（几条事实），由 `augment_prompt()`（`main.rs:649-667`）拼成 `[这台机器] theme=dark, locale=zh …` 前缀。任务不涉及机器配置时**不注入**，直接省掉 token（呼应 `known-issues.md:62-70`）。 |

**为什么不用向量库**：`learn.rs:8-9` 已判断"条目几十到几百行，直接读文件足够"；心智模型字段有限、强类型、可点名查询，用 `MindQuery` 精确切片比 embedding 更省、更可审计、更符合"纯文本/git 化"地基。

### 6.2.2 自沉淀 skills（程序性）：从"人写说明书"到"agent 从成败中固化做法"

**沉淀规则（可判定，不靠 LLM 自评）**：

| 信号（来自账本/事件，结构化） | 来源 | 归纳动作 |
|---|---|---|
| `WillApplied{request_id, ok:true}` 且 5 分钟内无反向 patch/rollback | 上一轮 §3.3 的 Event；`ipc_bridge.rs` 网关 | 记一条 `Success` 经验，`path` 计数 +1 |
| `WillRollback{to_generation}` 或随后出现反向 patch | 网关 / `will.jsonl` | 记 `Failure` + `Pitfall`："改 `path` 导致回滚" |
| 同一 `path` 成功 ≥3 次且失败 ≤1 次 | 扫描 `will.jsonl` | 生成 `SKILL.md` **草稿**（`origin: distilled`），含证据 generation 列表 |
| 同一 `path` 连续失败 ≥2 次 | 扫描 `will.jsonl` | 标记高风险路径，`Capability.risk=High`，退回人确认 |
| 草稿被采纳并随镜像发布 | review 流程（§6.3） | 进入 `skills/` 源码树，`Capability.origin` 升为 `baseline` |

关键点：**"这次成功/失败"由账本与事件判定，LLM 只负责把结构化证据写成通顺的 SKILL.md 正文**——防止模型自吹自擂把失败写成成功。

**存储格式（复用现有 skills 目录约定，`aos-skills/main.rs:217-244,253-273`）**：

```yaml
# skills/aos-theme-change/SKILL.md —— agent 自沉淀的草稿，经 review 后入源码树
---
name: aos-theme-change
description: 修改 AOS 主题并验证立即生效。当用户要求换主题/调明暗时使用。
origin: distilled                 # 新增字段：区分 human / distilled
success: 7                        # 新增：成功证据计数（来自 will.jsonl）
failure: 1
source_generations: [12, 15, 23, 31, 44, 58, 61]   # 新增：可回溯到账本每条
pitfalls:                         # 新增：失败沉淀的坑
  - "先确认目标包在 /usr/share/aos/themes 内；否则 apply 静默回退"
---
# 何时使用 / 步骤 / 约束 / 验收（正文照现有 template() 四段式，aos-skills/main.rs:311-324）
```

`aos-skills::parse_meta()`（`aos-skills/main.rs:254-273`）目前只读 `name/description`，扩展为解析 `origin/success/failure/source_generations/pitfalls`，`list` 加一列 `ORIGIN`（human/distilled），让"哪些是 agent 自己长的"可视。

**五问回答**：

| 问 | 答 |
|---|---|
| 存哪 | 草稿落 `~/.local/state/aos/skills-drafts/<name>/SKILL.md`（运行时 home，不写 `/usr`）；采纳后进仓库 `skills/<name>/SKILL.md`，由 `Containerfile:125 COPY skills/ /usr/share/aos/skills/` 随镜像发布。 |
| 谁写 | `aos-agentd::distill` 的服务端逻辑写结构化草稿；LLM 经一次受控调用润色正文（可选）；**采纳**由 review 流程（§6.3）执行，不由 agent 自批准。 |
| 谁读 | agent-chat 经 `aos-skills list/path`（现有 `aos-skills/main.rs:67-91,327-338`）+ 现有 OpenCode 软链（`aos-skills/main.rs:118-137`）加载；`knowledge_context()` 按任务相关度注入 skill 的 `name/description` 一行摘要，不注入全文。 |
| 随系统事件更新 | 每次 `Event::WillApplied`/`WillRollback` 追加账本 → `distill` 增量扫描新增 generation（复刻 `aos-agentd/main.rs:270-275` 的"每轮重新读盘看新条目"思路）。 |
| 进入 LLM context | `[可用做法] - name: description (distilled, 7✓/1✗)` 的 top-K 列表；真正执行时由 §6.4 的直达器直接调用 skill 的动作，LLM 只在动作有歧义时介入。 |

### 6.2.3 归纳经验记忆（情节）：从 will.jsonl 流水账到可复用经验

**数据模型**（同放 `aos-ipc/src/mind.rs`）：

```rust
pub struct Experience {              // 一条"我学到了什么"——有账本、可治理，不是纯 append
    pub id: String,                  // FNV-1a，口径对齐 store.rs:185-193
    pub layer: ExpLayer,             // Reflection(单次解释) | Insight(多轨迹规律) | Principle(带边界的一般规律)
    pub kind: ExperienceKind,        // Success | Failure | Pitfall | Insight
    pub subject: String,             // 点分路径/域，如 "theme.package"
    pub situation: String,           // 来自 WillMutation.reason + old（当时什么情况）
    pub action: String,              // 来自 WillMutation.new（做了什么）
    pub outcome: String,             // 来自 WillApplied{ok}/rollback（结果如何）
    pub boundary: String,            // 适用边界/失效条件——四道门之"抽象是否合适"的落点
    pub evidence: Vec<EventRef>,     // 可回溯，不做无证据的"记忆"
    pub effect_score: f32,           // 历史效果分：受益 +1 / 受害 -1 累计（ExpeL 口径），可为负
    pub upvotes: u32,
    pub downvotes: u32,
    pub lifecycle: ExpLifecycle,     // Candidate | Active | Downweighted | Retired
    pub valid_from_generation: u64,  // 环境版本：此后若硬件/路径/主题包变更需重验
    pub last_hit_generation: u64,    // 最近被检索且实际受益的代——"后续是否受益"门的落点
    pub confidence: f32,             // 成功/(成功+失败)，复用 score 的 0..1 口径
    pub ts: String,
}
pub enum ExpLayer { Reflection, Insight, Principle }
pub enum ExpLifecycle { Candidate, Active, Downweighted, Retired }
pub struct EventRef { pub generation: u64, pub verdict: Verdict, pub ts: String }
```

**治理而非只追加（校准自 ExpeL 2308.10144）**：Insight 不是只 append，而是 **ADD / EDIT / UPVOTE / DOWNVOTE / RETIRE** 五种操作，每条带 `effect_score` 历史效果分——由 `aos-agentd::distill` 的 `govern(&mut Experience, EventRef)` 统一裁决（不新增独立 crate）：

| 操作 | 触发 | 落点 |
|---|---|---|
| ADD | 周期归纳产出新 `Insight`/`Principle` | 先入 `lifecycle=Candidate`，不进 context |
| UPVOTE | 该经验被 `knowledge_context()` 注入后任务成功、且无回滚 | `effect_score += 1`、`upvotes += 1`、更新 `last_hit_generation` |
| DOWNVOTE | 注入后任务失败/回滚，或归因被判不成立 | `effect_score -= 1`、`downvotes += 1`；跌破阈值转 `Downweighted` |
| EDIT |  Env 变更（`valid_from_generation` 落后）后现场重验 | 重验通过改 `boundary` 与 `valid_from_generation`，保留 `id` |
| RETIRE | `effect_score` 持续为负、或连续 N 代无受益 | 转 `Retired`，检索时过滤；**不物理删除**（审计需要，见 §6.3.2 可回滚） |

**失败 Reflection 不能直接喂给 Insight（ExpeL 的反直觉发现）**：把失败的 Reflection 纳入 Insight 提炼，效果**反而可能下降**——因为Reflection 常把失败归错因。故 §6.2.3 触发点 1 产生的失败/Pitfall 只标记为 `Reflection` 层并**隔离**，只有经 §6.3.3 四道门中"归因正确"那道确认后，才允许 `distill` 把它提炼成 Insight。这是"防止学错"的第一道内部闸。

**归纳触发点**（事件驱动 + 周期兜底，照 AGENTS.md"响应事件而非定时器轮询"精神，周期只作兜底）：

1. **立即**：每次 `WillApplied{ok:false}` 或 `WillRollback` → 生成一条 `Pitfall`（失败信号最宝贵，不等批量）。
2. **增量**：每次 `WillApplied{ok:true}` → `subject` 的 `Success` 计数 +1，更新 `confidence`。
3. **周期兜底**：每 N 条账本或每日一次（沿用 `aos-agentd` 的 `poll_seconds`/人格节奏，`config.rs:14-15,259-264`）跑一次批量归纳，把 Success 聚成 `Insight`（"改主题通常先备份再 apply"）。
4. **按需**：agent 显式 `aos mind recall "<关键词>"` 时现场归纳 + 检索。

**五问回答**：

| 问 | 答 |
|---|---|
| 存哪 | 出厂基线 `os/rootfs/etc/aos/mind/experiences.jsonl`（可空）；运行时 `~/.local/state/aos/mind/experiences.jsonl`，**按 `id` upsert 覆盖写**（治理需要 EDIT/DOWNVOTE/RETIRE，纯 append 做不到照抄 `store.rs:155-165`；改为 temp+rename 整文件原子替换，复刻 `store.rs:228-243 write_field()` 的原子写），格式与 `knowledge.jsonl`（`store.rs:26-39 StoredItem`）同构，便于星图复用。 |
| 谁写 | `aos-agentd::distill` 归纳器——`situation/action/outcome/evidence` 全取自账本结构化字段，只有 `outcome` 的自然语言表达可由 LLM 生成，防幻觉；治理操作（ADD/EDIT/UPVOTE/DOWNVOTE/RETIRE）由 `distill::govern()` 统一裁决，不交由 LLM 自评。 |
| 谁读 | `knowledge_context()` 检索注入；`aos-starmap` 可视化（现有 `field.rs:254-268 read_knowledge()` 可直接读新文件）。 |
| 随系统事件更新 | 见上四个触发点；`agentd/main.rs:270-275` 的"每轮重新载入"模式保证它看得到 agent-chat 新沉淀的条目。 |
| 进入 LLM context | 复用 `learn.rs:78-94 overlap()` 字符二元组（中文友好）+ 结构化过滤（`kind/subject`），取 top3 拼成 `[我记得] 上次改 theme.package 导致 X 回滚（gen=58）…`。 |

### 6.2.4 三类知识的关系（classDiagram）

```mermaid
classDiagram
    class AgentSelf {
        +identity: AgentIdentity
        +will_generation: u64
        +permissions: RiskLevel
    }
    class MachineMind {
        +version: u32
        +identity: AgentIdentity
        +config: ConfigView
        +capabilities: Capability[]
        +observed_at: String
        +generation: u64
        +query(q: MindQuery) MindSlice
        +patch(events: Event[]) void
    }
    class ConfigView {
        +theme: String
        +dark: bool
        +locale: String
        +installed_skills: String[]
    }
    class Capability {
        +name: String
        +will_path: WillPath
        +risk: RiskLevel
        +origin: String
    }
    class Experience {
        +id: String
        +layer: ExpLayer
        +kind: ExperienceKind
        +subject: String
        +boundary: String
        +evidence: EventRef[]
        +effect_score: f32
        +upvotes: u32
        +downvotes: u32
        +lifecycle: ExpLifecycle
        +valid_from_generation: u64
        +last_hit_generation: u64
        +confidence: f32
        +govern(op: GovOp, ev: EventRef) void
    }
    class DistilledSkill {
        +name: String
        +origin: String
        +success: u32
        +failure: u32
        +source_generations: u64[]
        +pitfalls: String[]
        +trigger: String
        +valid_from_generation: u64
    }
    class WillMutation {
        +id: u64
        +actor: Actor
        +path: String
        +old: Value
        +new: Value
        +reason: String
    }
    class KnowledgeContext {
        +build(question: String) String
        +mindSlice(q: MindQuery) MindSlice
        +skillSummaries(task: String) String
        +experiences(task: String) Experience[]
    }
    AgentSelf "1" --> "1" MachineMind : 身份注入
    MachineMind "1" *-- "1" ConfigView : 陈述性
    MachineMind "1" *-- "many" Capability : 动词表
    WillMutation "many" --> "many" Experience : 归纳 evidence
    WillMutation "many" --> "many" DistilledSkill : 成功固化/失败标坑
    Experience "many" --> "many" DistilledSkill : 晋升为做法
    KnowledgeContext --> MachineMind : 查询切片
    KnowledgeContext --> Experience : 检索
    KnowledgeContext --> DistilledSkill : 查可用做法
```

### 6.2.5 六层经验表示：本设计落在哪两层，以及它们的严格区别

主理人提供的业界自进化 agent 综述（综述 URL 与论文见 §6.0）给出一条**经验层级坐标**。它不是"越多越好 / 越抽象越高级"的阶梯，而是一组**用途与数据结构各不相同的表示**：

| 层 | 名称 | 含义 | 代表工作 | 本设计落点 |
|---|---|---|---|---|
| L1 | Trace | 原始轨迹（发生了什么） | — | `will.jsonl` 的 `WillMutation` + `knowledge.jsonl`（原始账本，**未**进 context） |
| L2 | Reflection | 单次成败的语言解释 | Reflexion 2303.11366 | `Experience.layer=Reflection`（刚失败的 Pitfall，隔离观察） |
| L3 | **Insight / Principle** | 多条轨迹归纳出的规律 | ExpeL 2308.10144 / EvolveR 2510.16079 | **§6.2.3 `Experience.layer=Insight\|Principle`**——"改主题通常先确认包在 /usr/share/aos/themes" |
| L4 | Workflow | 去掉实例细节的操作步骤 | AWM 2409.07429 | `DistilledSkill` 正文的"步骤"段（`aos-skills/main.rs:311-324` 四段式） |
| L5 | **Skill** | 带触发条件 + 执行逻辑的能力单元 | Voyager 2305.16291 | **§6.2.2 `DistilledSkill`**——`trigger` + 动作序列 + 验收，可被 §6.4 直达器调用 |
| L6 | Policy | 写进模型行为（微调/权重） | AgentEvolver 2511.10395 | **本设计刻意不做**：模型是厂商的可替换 CPU（§6.0），写权重等于把知识锁进不可控二进制，违背开源可控地基 |

**Insight（L3）与 Skill（L5）的区别必须讲清，否则会设计错**：

| 维度 | Insight / Principle（§6.2.3） | Skill（§6.2.2 / §6.2.5） |
|---|---|---|
| 本质 | **一句话规律/判断**，告诉你"世界是怎样的、该注意什么" | **可执行的步骤单元**，告诉你"具体怎么做" |
| 触发 | 被检索进 context，影响**判断**（"先确认包在不在"） | 被直达器匹配执行，产生**动作**（§6.4 不经 LLM） |
| 数据结构 | `Experience{layer, boundary, effect_score, evidence, lifecycle}`——重**置信度与治理** | `DistilledSkill{trigger, 步骤正文, success/failure, source_generations}`——重**可执行性与验收** |
| 是否带副作用 | 否，纯认知 | 是，会走意志网关改系统状态 |
| 层级关系 | L3 → L4 → L5：**Insight 经"去实例 + 固化步骤"晋升为 Skill**（classDiagram 中 `Experience --> DistilledSkill : 晋升为做法`），不是并列重复 | L5 是 L3 的**可执行化终点** |

**一句话**：L3 是"我记得改主题要先备份"（会影响我怎么想），L5 是"换主题技能：触发条件=用户要换主题，步骤=①②③，验收=截图"（会替我做）。本设计把两类都放进 OS 知识层，但**只有 L5 能直达执行**——这条边界由 §6.4.3 的判定规则 coded 保证。

## 6.3 与编译链 / 开源地基的咬合

用户本轮拍板："知识存在 OS 里、随整机编译发布——作为源码/配置纳入 git 与编译链，可审计、可回滚、可随镜像分发，不是放用户 home 随机器各自积累。"

### 6.3.1 路径约定（源码树 + 运行时分层）

| 知识 | 源码树（git，随镜像） | 运行时（home / var，可写） | 镜像落点 |
|---|---|---|---|
| 陈述性 | `os/rootfs/etc/aos/mind/baseline.toml` | `~/.local/state/aos/mind/current.json` | `Containerfile:131 COPY os/rootfs/ /` → `/etc/aos/mind/baseline.toml` |
| 程序性 | `skills/*/SKILL.md`（含 `distilled`） | `~/.local/state/aos/skills-drafts/` | `Containerfile:125 COPY skills/ /usr/share/aos/skills/` |
| 情节性 | `os/rootfs/etc/aos/mind/experiences.jsonl` | `~/.local/state/aos/mind/experiences.jsonl` | 同 `Containerfile:131` → `/etc/aos/mind/` |
| 意志账本 | （基线声明 `will.default.toml`，上一轮 §3.4.2） | `~/.local/state/aos/will.jsonl`；更稳妥 `/var/lib/aos/`（第五部分 §5-3 结论） | 不进镜像 |

**约定**：源码树里的一切随 `build/release.sh` 的 SHA256SUMS（`:41-44`）与 git HEAD 锁定；运行时层一行都不写 `/usr`。

```mermaid
flowchart TD
    SRC["可控源码树<br/>os/rootfs/etc/aos/mind/baseline.toml<br/>skills/*/SKILL.md（distilled）<br/>experiences.jsonl"] --> VERIFY["build/verify-image.sh 扩展<br/>校验基线 hash == 源码声明<br/>校验每条 distilled skill 有 source_generations"]
    VERIFY --> IMG["bootc 不可变镜像<br/>Containerfile:125/131<br/>可审计 / 可回滚 / 随镜像分发"]
    IMG --> BOOT["开机物化：baseline → current.json<br/>skills → OpenCode 软链"]
    BOOT --> RUN["运行时：agent 行动 → will.jsonl<br/>distill → 草稿/经验（home/var）"]
    RUN --> REVIEW{"review/采纳流程<br/>证据校验 + 人审"}
    REVIEW -->|"采纳"| SRC
    REVIEW -->|"未采纳"| KEEP["留在 home/var，随机器<br/>bootc 升级保留，不进镜像"]
    IMG --> RB["bootc rollback：镜像换版本<br/>基线随之回滚；运行时层不动"]
```

### 6.3.2 出厂基线知识随镜像发布（可审计、可回滚）

- 三类基线都是**纯文本**（TOML / SKILL.md / JSONL），天然满足"everything is a text file"与 git 化，落在地基与功能对齐的交集（上一轮 §3.7.4）。
- `build/verify-image.sh`（现只查"文件在不在、ldd 缺不缺库，`:17-145`”）扩展：① 镜像内 `baseline.toml` hash == 源码树声明；② 每个 `origin: distilled` 的 skill 有非空 `source_generations` 且指向合法 generation；③ source-to-image 映射里登记 `mind/*` 与 `skills/*`（对齐上一轮 §3.4.2 的前置改造③）。
- `bootc rollback`（`aos-update/main.rs:249-255`）换镜像基线；运行时 `current.json` 的 `generation` 字段用于检测"基线比运行时新"并触发重新物化，避免"新镜像 + 旧认知"。

### 6.3.3 运行时新知识如何"回流"到源码树（review/采纳流程）

agent 运行时**不写 `/usr`**（`/usr/share/aos/skills` 由 `Containerfile:125` 拥有、bootc 冻结），因此新知识只能先落 home/var 的草稿层，再显式回流：

1. **草稿**：`distill` 写 `~/.local/state/aos/skills-drafts/<name>/SKILL.md`（带 `origin: distilled` + `source_generations`）。
2. **证据校验**（自动）：`aos-skills doctor`（现有 `aos-skills/main.rs:185-204`）扩展为校验每个 `source_generations` 在 `will.jsonl` 中存在且 verdict 与 `success/failure` 计数一致——**没有账本证据的草稿不得进入 review**。
3. **人审**：维护者在 git 上 review 草稿（正文是否通顺、`pitfalls` 是否真实、是否触碰不可控二进制输入——上一轮 §3.7 的分界线：只接纳"可控源码输入"派生的做法，`plugin.source` 指向闭源仓库之类的做法一律拒绝）。
4. **采纳**：合入仓库 `skills/` 或 `os/rootfs/etc/aos/mind/` → 下一版 `build-image.sh` 随镜像发布 → 所有机器继承。**未采纳的草稿留在各自机器 home/var，不污染基座**。

这是"知识存在 OS 里"与"agent 自己长出来"之间的必要张力解：**agent 有沉淀权，没有直接改不可变基座的权**。

#### 6.3.3.1 防学错四道门：知识进源码树前必须过的闸

上表的 review 骨架回答了"怎么进"，但没回答**"agent 自己长出来的知识凭什么可信"**。业界综述给出四道门，本文把它们**代码级落点化**为 `distill::gate()` 的四个布尔判定，任一不过即停在草稿层、不得进源码树：

```mermaid
flowchart TD
    D["distill 草稿<br/>Experience / DistilledSkill"] --> G1{"门① 反馈可信<br/>任务真的成功了吗？"}
    G1 -->|"仅 exit 0 / 仅 LLM 自述成功 → 不过"| HOLD["留在 drafts + lifecycle=Candidate<br/>不进 context / 不进源码树"]
    G1 -->|"有 WillApplied{ok:true} + 无回滚 + 验收通过"| G2{"门② 归因正确<br/>真是那步导致的吗？"}
    G2 -->|"失败 Reflection 归因未经确认 → 不过"| HOLD
    G2 -->|"evidence 指向具体 generation 且反事实检查通过"| G3{"门③ 抽象合适<br/>有无适用边界？"}
    G3 -->|"偶然路径被当成通用规律 → 不过"| HOLD
    G3 -->|"写出 boundary 限定条件，样例≥3 次"| G4{"门④ 后续受益<br/>新任务有稳定收益吗？"}
    G4 -->|"effect_score≤0 / 注入后无 upvote → 不过"| HOLD
    G4 -->|"effect_score>0 且跨≥2 个新任务受益"| ACC["过门 → 进入 §6.3.3 人审<br/>→ 合入源码树 → 随镜像发布"]

    HOLD -.->|"周期性重验 / downvote 累积"| RETIRE["lifecycle=Retired<br/>检索过滤，不物理删除（可审计）"]
```

四道门与代码的对应（每条都落在 §6.2/§6.3 已有的结构上，不另起炉灶）：

| 门 | 判据（可计算） | 数据/函数落点 |
|---|---|---|
| ① 反馈可信 | **不能只看 exit code 或 LLM 自述**；须 `WillApplied{ok:true}` + 5 分钟内无 `WillRollback` + 该 skill 的"验收"段（截图/测试）通过 | `will.jsonl` 的 `EventRef.verdict`；`aos-skills/main.rs:322-324` 验收段；§6.2.2 沉淀规则第 1 行 |
| ② 归因正确 | `evidence` 必须指向具体 `generation`；对失败 Reflection 做反事实检查（去掉该步是否仍成功）；**未经确认的失败归因不进 Insight**（ExpeL 发现） | `Experience.evidence: Vec<EventRef>`；`distill::govern()`；§6.2.3 "失败 Reflection 隔离"规则 |
| ③ 抽象合适 | 必须写出 `boundary` 适用边界；同一规律样例 ≥3 次才允许从 Trace 抽到 Insight，≥N 次+去实例后才允许升 Skill（L3→L5） | `Experience.boundary`；`DistilledSkill.trigger`；§6.2.5 层级晋升 |
| ④ 后续受益 | `effect_score > 0` 且跨 ≥2 个新任务 upvote；否则停 Candidate/Downweighted，不进源码树 | `effect_score/upvotes/last_hit_generation`；`distill::govern()` UPVOTE 操作 |

**失效/淘汰机制**（对应综述的两类警告）：

1. **"一次偶然路径被固化成能力"** → 由门③的"样例≥3 + boundary 必填"和门④的"跨任务受益"共同拦截；偶发成功只停在 `lifecycle=Candidate`，不会升到可执行 Skill。
2. **"旧经验在环境变化后没失效"** → `valid_from_generation` 绑定环境版本（主题包、路径、硬件、Shell 组件集合）。`mind_project` 订阅到 `ThemeChanged`/IPC 拓扑变更时把相关经验的 `lifecycle` 打回 `Candidate` 触发重验（EDIT 操作）；连续 N 代无 `last_hit_generation` 更新的转 `Retired`，检索时过滤。**Retired 不物理删除**——保留审计链，且 `bootc rollback` 后仍可恢复（咬合 §6.3.2）。

### 6.3.4 bootc 不可变与"知识持续沉淀"的兼容策略

- **写哪**：基线只读（`/etc/aos/mind`、`/usr/share/aos/skills`）；运行时知识写 `~/.local/state/aos/*` 与 `/var/lib/aos/*`（后者由 fstab 显式 bind 到 `/ostree/deploy/{os}/var`，第五部分 §5-3 已取证，持久性由 AOS 自己掌控，不依赖基础镜像 `/home → /var/home` 软链）。
- **如何被下一版镜像继承**：只有经 §6.3.3 review 合入源码树的知识才随新镜像分发；运行时层通过 bootc 的 `/var`/home 保留机制跨升级留存（若替换基础镜像，必须显式保留 `/home → /var/home`——第五部分 §5-3 的硬约束）。
- **有效知识视图**：`出厂基线 ⊕ 运行时增量 = agent 看到的知识`；冲突时基线 `generation` 新于 `current.json` → 重新物化，基线优先（不可变底座的尊严），运行时增量作为 overlay。

## 6.4 控制流的重新定位：LLM 从"中心"降为"被调用的逻辑单元"

### 6.4.1 现状取证：中心确实是 LLM

- `main.rs:98` 主循环每 150ms（`POLL`，`main.rs:24`）轮 IPC；收到 `Event::AgentPrompt`（`main.rs:142`）→ `dispatch()`（`main.rs:183-191`）。
- `dispatch()` 先 `augment_prompt()` 拼知识（`main.rs:528`）→ `engine.prompt()`（`main.rs:531`）**无条件调用 LLM**；`engine.rs:116-134` 只是 HTTP POST 到 `/session/{id}/prompt_async`。
- 结果回来后 `main.rs:353-356` `learn::remember()` 沉淀——**每一轮都过模型**，无论任务是不是"查一下当前主题"这种纯知识查询。
- 这正是 `docs/known-issues.md:62-70` 记载的"每轮对话固定 7869 token 开销"的根因；其"方向：给小事一条轻量通道——短提示词、单轮工具调用，不走完整 agent 循环"与本节的判断一致。

### 6.4.2 目标控制流（必须有图）

```mermaid
flowchart TD
    START["收到任务<br/>Event::AgentPrompt / 系统事件"] --> Q1{"查知识层<br/>KnowledgeContext.build()"}
    Q1 -->|"纯查询：机器状态/已知事实"| DIRECT1["心智模型 MindQuery 直接答<br/>例：当前什么主题"]
    Q1 -->|"命中已沉淀 skill + 授权允许"| DIRECT2["直达执行器：调 skill 动作<br/>→ WillPatch → 网关落盘 → broadcast"]
    Q1 -->|"命中 pitfall：上次这样做崩了"| DIRECT3["直接拒绝/警告<br/>引用 Experience.evidence"]
    Q1 -->|"歧义 / 新情况 / 需推理"| LLM["调用 LLM 逻辑单元<br/>engine.prompt() + 相关切片 context"]

    DIRECT1 --> OUT["回复 / 系统状态改变"]
    DIRECT2 --> OUT
    DIRECT3 --> OUT
    LLM --> EXEC["解析 LLM 决策 → 执行（授权校验）"]
    EXEC --> OUT

    OUT --> FEED["结果回流：WillApplied / Rollback<br/>+ 问答沉淀 learn::remember()"]
    FEED --> DISTILL["distill 增量归纳<br/>Experience + skill 草稿"]
    DISTILL --> UPDATE["更新三类知识<br/>current.json / experiences.jsonl / drafts"]
    UPDATE --> Q1

    LLM -.->|"CPU 可插拔：换 provider/model<br/>不影响知识与身份"| ID["AgentSelf + 三类知识<br/>常在 OS 中"]

    style LLM fill:#fff3cd,stroke:#d39e00
    style ID fill:#d4edda,stroke:#155724
```

### 6.4.3 判定规则（何时**不**调用 LLM）

三类任务直接由知识层/执行器处理，**一次模型调用都不发**：

1. **纯知识查询**："当前主题？/ 装了哪些 skills？/ 上次改 locale 成功吗？" → `MindQuery` / `Experience` 检索命中即答（数据来自 `current.json`/`experiences.jsonl`，非现读散文件）。
2. **已知 skill 直达**：任务匹配某个 `DistilledSkill` 的 `description` 且 `Capability.risk=Low` 且授权策略允许（扩展 `auto_reply()` 的 `system-mutate` 类，上一轮 §3.6 决策 C）→ 直接执行 skill 的固定动作序列（走意志网关落盘），不经模型。
3. **已知坑拦截**：`Experience.kind=Pitfall` 命中当前 `subject` → 直接给出"上次这样做导致回滚（gen=58）"并拒绝/要求人确认。

**只有真正需要推理决策时才调 LLM**：意图歧义、跨新知识组合、没有可复用 skill 的新操作。此时 context 只放相关切片（§6.2 的 `[这台机器]/[可用做法]/[我记得]`），不放全量。

### 6.4.4 "等 LLM 反馈"从缺陷变成正常分工

- 引入知识层后，agent 的主循环是**常驻的控制中心**（进程有身份 `AgentSelf`、有生命周期、有状态），LLM 是它**按需调用的逻辑单元（CPU）**——就像程序调用 CPU 的算术指令，而不是 CPU 的交互器。
- "等 LLM 反馈"仍存在（LLM 慢、要授权卡、`main.rs:167-182` 排队），但**只在需要推理的分支上发生**，不再是所有任务的唯一路径；对已知任务，agent 靠自己的知识当场决策。
- **判据落地**：把引擎停掉（`engine.health()==false`，`main.rs:483-501` 当前直接报错）后，纯查询与已知 skill 仍应可执行——因为知识与身份在 OS 里（`current.json`/`skills`/`experiences.jsonl` + `AgentSelf`），不在引擎会话里。**这是"没有 LLM 时 agent 的知识与身份仍在"的可验收形态**。

## 6.5 MVP 切片：agent 改主题成功后，自己沉淀一条"怎么改主题"的 skill

**目标**：验证"知识是 agent 自己长出来的"最小闭环——agent 执行一次主题改动 → 账本记成功 → 归纳器固化为一条 `distilled` skill → 纳入源码树 → 下一次同类任务**不经 LLM 直达执行**。

**前置依赖**：上一轮第四部分的 `will.rs`/`will.jsonl`/意志网关/ `aos-will` CLI 尚未实现（本轮 `ls` 确认 `aos-ipc/src/will.rs` 不存在）。若前置未落地，MVP 可退化为用现有 `knowledge.jsonl`（`learn.rs:143-186` 已能写）模拟账本，但**验收强度降低**——建议先做前置。

### 6.5.1 精确文件落点

| 文件 | 改动 | 具体函数/位置 |
|---|---|---|
| `compositor/crates/aos-ipc/src/mind.rs`（新增） | 定义 `MachineMind/Experience/EventRef`，复用 `will.rs::WillMutation` | 新文件，类型口径对齐 `store.rs:26-39` |
| `compositor/crates/aos-agentd/src/distill.rs`（新增） | 读 `will.jsonl`（或退化 `knowledge.jsonl`），成功→skill 草稿、回滚→pitfall、计数→`Experience` | 复用 `store.rs:155-165 append()`、`store.rs:185-193 fnv1a_hex()`、`score.rs:14-24 Verdict` |
| `compositor/crates/aos-agentd/src/main.rs` | 在 `ingest_agent()`（`main.rs:266-346`）后挂载 `distill::run()`；`once` 模式也跑一次 | `main.rs:209-216,219-239` |
| `compositor/crates/aos-agent-chat/src/learn.rs` | `context_block()` 扩为 `knowledge_context()`，加 `[这台机器]/[我记得]/[可用做法]` 三段切片 | 现有 `learn.rs:108-140`，复用 `overlap()` `learn.rs:78-94` |
| `compositor/crates/aos-agent-chat/src/main.rs` | `augment_prompt()`（`main.rs:649-667`）改用新 context；`dispatch()`（`main.rs:474-571`）加"命中 distilled skill 且 risk=Low → 直达"分支；授权扩展 `system-mutate` | `main.rs:528,649-667,708-724` |
| `aos-skills/src/main.rs` | `parse_meta()`（`:254-273`）解析 `origin/success/failure/source_generations/pitfalls`；`list()`（`:67-91`）加 ORIGIN 列；`doctor()`（`:185-204`）加证据校验 | 同上 |
| `skills/aos-theme-change/SKILL.md`（新增，review 后） | MVP 产物：`origin: distilled`、`success` 计数、`source_generations`、`pitfalls` | 正文照 `aos-skills/main.rs:311-324` 四段式 |
| `os/rootfs/etc/aos/mind/baseline.toml`（新增） | 出厂心智模型基线 MVP 字段（theme/dark/locale/immutable_base） | 随 `Containerfile:131` 发布 |
| `build/verify-image.sh` | 增 distilled skill 的 `source_generations` 一致性校验 | 现有 `:17-145` 扩展 |

### 6.5.2 数据流

```mermaid
sequenceDiagram
    participant U as 用户
    participant AC as aos-agent-chat<br/>(dispatch 直达器)
    participant GW as 意志网关<br/>ipc_bridge（上一轮）
    participant L as will.jsonl + current.json
    participant D as aos-agentd::distill
    participant S as skills-drafts/<br/>→ review → skills/
    participant CTX as knowledge_context()

    U->>AC: "换成 Tokyo Night"
    AC->>CTX: 查 [可用做法] 命中 aos-theme-change(distilled)
    alt 命中已沉淀 skill 且 risk=Low
        AC->>GW: Request::WillPatch{path:"theme.package", new:"Tokyo Night"}<br/>（不经 LLM）
    else 未命中 / 有歧义
        AC->>AC: 调 LLM（engine.prompt）得决策 → 发 WillPatch
    end
    GW->>L: patch state.toml + append WillMutation{id:7, ok 待回填}
    GW->>GW: apply_theme() → broadcast ThemeChanged + WillApplied{ok:true}
    GW->>L: 回填 ok:true；mind_project 增量 patch current.json
    L->>D: distill 扫描新 generation=7
    D->>D: Success 计数+1；同 path 达阈值 → 生成 SKILL.md 草稿<br/>(origin:distilled, source_generations:[...])
    D->>S: 写 ~/.local/state/aos/skills-drafts/aos-theme-change/
    Note over S: review：doctor 校验证据 → 人审 → 合入 skills/
    S->>AC: 下次同类任务命中该 skill → 直达（本闭环完成）
```

### 6.5.3 验收方式（怎么证明"知识是自己长出来的"）

1. **沉淀发生**：第一次改主题成功后，`~/.local/state/aos/skills-drafts/aos-theme-change/SKILL.md` 出现，`frontmatter` 含 `origin: distilled` 与 `source_generations`（含本次 generation），且 `aos-skills list` 显示 ORIGIN=distilled。
2. **不靠 LLM 自评**：人为制造一次回滚（改到不存在的主题包）→ 草稿 `pitfalls` 增加一条、`success` 不增加；证明成败由账本判定而非模型自述。
3. **直达执行（核心）**：第二次发"换成 Tokyo Night"，**停掉 OpenCode 引擎**（`systemctl --user stop aos-opencode`），任务仍完成、主题仍切换——证明"没 LLM 时知识仍驱动 agent"（§6.4.4 判据）。对照：引擎停掉时一个全新歧义任务应走 error 分支（`main.rs:483-501`），符合分工预期。
4. **进源码树/镜像**：review 合入 `skills/` 后重跑 `build-image.sh`，`verify-image.sh` 对该 skill 的 `source_generations` 一致性校验通过；`grep` 镜像内 `/usr/share/aos/skills/aos-theme-change/SKILL.md` 存在（`Containerfile:125`）。
5. **跨模型不变**：切换模型（`main.rs:270-306`）后重复验收 3，知识内容不变——证明知识属 OS 不属模型。
6. **可回滚**：`bootc rollback` 换镜像后，基线 skill 回到上一版；运行时草稿仍在 home/var（保留），验证 §6.3.4 的"基线回退 + 增量保留"。
7. **治理生效（校准自 ExpeL）**：给验收 1 的 skill 制造一次"注入后回滚" → `effect_score` 下降、`downvotes+1`；连续负分后 `lifecycle` 从 `Active` 转 `Retired`，`knowledge_context()` 不再注入该条，但 `experiences.jsonl` 里该行仍可 grep 到（可审计）。证明"经验不是只追加，能降权淘汰"。
8. **四道门拦截**：人为构造一条"仅 exit 0 但 `WillApplied{ok:false}`"的假成功 → 门①把它挡在 `Candidate`，`aos-skills list` 不显示、直达器不匹配；证明 §6.3.3.1 的"凭什么可信"落地。
9. **测试**：`cargo test -p aos-ipc -p aos-agentd -p aos-agent-chat -p aos-skills` 通过；新增单测覆盖：`Experience` 归纳（成功/失败/坑）、`distill::govern()` 五种操作与 `effect_score` 变号、`gate()` 四门各挡一类假经验、`valid_from_generation` 过期触发重验/退役、`source_generations` 证据校验、`knowledge_context()` 三段非空、`parse_meta()` 解析新字段。

## 6.6 未取证 / 存疑项（诚实标注）

1. **Anthropic / OpenAI 原文未由我独立联网复核**：§6.0 的引用来自主理人本轮查证；我按给定结论落实为架构约束，未逐字核对原文 URL 与上下文。若需 100% 坐实，应补一手 URL 与段落。
2. **前置 `will.rs` / `will.jsonl` 尚未实现**：本轮 `ls` 确认 `aos-ipc/src/will.rs` 不存在（设计见上一轮 §3.2/§4.1）；MVP 的强验收依赖它落地，否则退化为用 `knowledge.jsonl` 模拟账本，证据强度下降。
3. **OpenCode 是否支持注册自定义 tool 仍未验证**：沿用上一轮 §5-4；MVP 的"直达执行"走 `aos-will` CLI / IPC 而非引擎 tool，不依赖引擎能力。
4. **发现的现存 bug（本轮未修）**：`aos-starmap/src/field.rs:123` 用 `agent.name`（如 "ATLAS"）去读 `agents/<name>/knowledge.jsonl`，而写入方 `aos-agentd/src/store.rs:58` 用 `agent.id`（如 "atlas"）建目录——两者不一致，星图很可能读不到对话沉淀的知识条目。本设计若复用星图展示经验，须先修此 id/name 不一致。
5. **LLM 润色 skill 正文的幻觉风险**：`situation/action/outcome/evidence` 取自账本结构化字段，但自然语言正文仍由模型生成；§6.3.3 的 review 是必要兜底，"未审草稿不进基座"是硬规则。
6. **review 治理主体未定**：谁有采纳权（维护者 / 自动阈值 / 用户确认）、草稿与基线的冲突消解策略，本轮只给流程骨架，未定权责与 SLA。
7. **知识量增长后的检索退化**：`learn.rs:8-9` 假设"几十到几百行直接读文件"；若多年沉淀上万条，`overlap()` 全文件扫描的性能与精度需要重新评估（可引入轻量索引，但需权衡 git 化与"纯文本"地基）。
8. **`/var/lib/aos` 与 `~/.local/state` 的最终落点取舍**：第五部分 §5-3 倾向前者（持久性由 AOS 掌控），本部分两类路径并存；MVP 前需定一处为权威，避免知识分裂两处。
9. **业界六层坐标与 ExpeL 治理结论未由我独立复核论文**：§6.0/§6.2.5/§6.3.3.1 引用的 Reflexion/ExpeL/AWM/Voyager/ReasoningBank 等结论来自主理人提供的综述（URL 见 §6.0），我按给定结论校准设计，未逐篇读原文；尤其"失败 Reflection 提炼反而降效"这一反直觉发现，落地为 §6.2.3 的隔离规则，若论文语境不同需复核。
10. **四道门阈值为设计默认值，未经实测标定**：门③的"样例≥3 次"、门④的"跨≥2 任务受益"、`effect_score` 退役阈值都是拍板起点，需在 MVP 后用真实账本数据调参；`distill::govern()` 的权重/阈值应做成配置（放 `os/rootfs/etc/aos/mind/governance.toml`）而非硬编码。

---

**第六部分结束。** 本部分以 AOS 真读源码为据（`文件:行号` 复核），指出已有的 `knowledge.jsonl` 知识雏形与三处不足，给出陈述性/程序性/情节性三类知识的架构、与编译链和 bootc 不可变地基的咬合、LLM 降为被调用逻辑单元的控制流（含 Mermaid 图），以及一个可验证"知识自己长出来"的 MVP 切片。经主理人提供的业界自进化 agent 综述校准后，补充了六层经验坐标（明确 L3 Insight 与 L5 Skill 的区别与数据结构）、ExpeL 式经验治理（ADD/EDIT/UPVOTE/DOWNVOTE/RETIRE + effect_score）、防学错四道门与失效淘汰机制（§6.2.5、§6.3.3.1），并以 Reflexion"固定参数+可更新语言记忆"印证用户判断；未取证项与待标定阈值已逐条标注。

# AOS 首个发行版研发路线与进度

> 目标：对齐 Omarchy 4.5 的日常可用能力，完成 P0 全部 + P1 全部，发布 AOS 0.1 首个可安装版本。
> 本文件是唯一进度看板：每次大节点结束更新状态、验收结果和变更记录。

## 状态图例

- `[ ]` 未开始
- `[~]` 进行中
- `[x]` 已完成
- `[!]` 阻塞 / 待用户确认

## 当前状态

- 当前里程碑：**M7 AI / Agent 集成（P1-1）**
- 上一节点：**M6 安装器与首个发行版**；交互安装向导与双系统按范围裁剪，更新/回滚随发布前复验
- 下一次汇报：M7 资讯流 UI 接入完成时

---

## M0 上一阶段收尾 `[x]`

- [x] eDEX-UI 布局：左侧 SYSTEM + NETWORK 双列、右侧 foot 终端、底栏 FILESYSTEM 图标 + Dvorak 键盘
- [x] 页签式顶栏 `PANEL SYSTEM / NETWORK / TERMINAL`
- [x] 新镜像 + 新 qcow2，虚拟机启动并自动登录
- [x] 注销 → tuigreet → 重新登录，桌面完整恢复
- [x] spec.md / tasks.md 同步新布局

验收：VNC 截图与 eDEX 参考图结构一致；注销/重登无残留。

---

## M1 桌面基础闭环（P0-3 / P0-4 / P0-10 / P0-11）`[x]`

### P0-3 空闲 / 自动锁屏 / 挂起

- [x] 合成器接入 `ext-idle-notify-v1`
- [x] 新增 `aos-idle`：dim → lock → suspend 状态机
- [x] 配置项：空闲分钟数、是否锁屏、是否挂起
- [x] `aos-lock` 与 idle 联动，解锁后重置计时
- [x] 验收：8s 调暗（截图平均亮度 21.59 → 12.09）、20s 自动锁屏、密码解锁后计时重置；`suspend` 走 `systemctl suspend`，QEMU S3 唤醒风险未实测

### P0-4 截图 / 录屏

- [x] 新增 `aos-capture`：`grim`/`slurp` 区域、窗口、全屏
- [x] Capture 菜单 overlay（区域/窗口/全屏/录屏）
- [x] 快捷键：`Super+Ctrl+C` 菜单、`Super+Ctrl+Alt+C` 直接截图
- [x] 保存到 `~/Pictures/Screenshots`，同时写入剪贴板
- [x] `wf-recorder` 录屏，保存 mp4（101KB 实测）
- [x] 验收：区域 300×200、窗口（终端内容 3906B PNG）、全屏、录屏均可用

### P0-10 剪贴板面板

- [x] 复用合成器已有剪贴板历史
- [x] 新增 `Super+V` 历史面板（layer overlay）
- [x] 键盘上下选择、回车粘贴、删除单条
- [x] 验收：历史列表、输入过滤、Enter 粘贴（终端 Ctrl+Shift+V 得到 CLIP-OK）、Delete 删除

### P0-11 通知增强

- [x] 通知 actions 按钮
- [x] 应用图标
- [x] 同应用分组与重复折叠
- [x] 勿扰模式（顶栏铃铛）
- [x] `Super+,` 操作最新通知
- [x] 验收：图标（hints `image-path` 解析 PNG）、动作按钮回发 `ActionInvoked`、默认动作（点摘要 + `Super+,`）、同应用 20s 折叠显示 `×2`、`×` 关闭回发 `NotificationClosed(2)`、超时回发 `NotificationClosed(1)`、顶栏 DND 切换并持久化且不弹卡片、卡片外区域点击穿透

**M1 完成标准**：以上四项全部通过，镜像在 164 虚拟机验证，输出 M1 摘要。

**M1 验收记录（2026-11-16，164 虚拟机灰度部署）**

- 部署方式：release 二进制放 `/tmp`，用 user service drop-in 覆盖 `ExecStart`（`aos-comp` / `aos-shell-bar` / `aos-notifyd`），未重建镜像
- 证据：VNC 截图、`journalctl --user -u aos-notifyd/aos-comp/aos-shell-bar`、`dbus-monitor` 的 `ActionInvoked` / `NotificationClosed` 信号
- 顺带修复：Slint 动态输入区域误清空导致顶栏无法点击（`aos-shell-kit` 对 `None` 改为清除输入区域）；通知图标从 hints 的 `image-path` 读取并由 `image` crate 解码成 RGBA

---

## M2 系统控制中心（P0-2）`[x]`

- [x] 顶栏状态图标：音量、网络、蓝牙、电池、更新、Agent
- [x] 新增 `aos-control` overlay 进程（音频/网络/蓝牙/显示/电源面板）
- [x] IPC：`AudioChanged` / `NetworkChanged` / `BluetoothChanged` / `BatteryChanged` / `BrightnessChanged`
- [x] 后端：`wpctl`、`nmcli`、`bluetoothctl`、UPower、`brightnessctl`、`powerprofilesctl`
- [x] Wi-Fi 连接（`nmcli device wifi connect`，含密码输入与失败提示）
- [ ] 二维码分享、DNS/频段/测速（移入 M10，随网络章节一起做）
- [x] 蓝牙配对/连接
- [x] 音量/麦克风、亮度、电源模式
- [x] 验收：五项系统设置全部可在 Shell 内完成

**M2 验收记录（2026-11-16，164 虚拟机灰度部署）**

- 入口：`Super+E`、顶栏网络状态格点击；`1..5` 切页、`esc` 退出、点遮罩关闭
- 网络：`nmcli radio wifi on/off` 与 UI 同步；以太网、IP 显示正确
- 音频 / 亮度 / 蓝牙 / 电池：VM 无音频设备、背光、蓝牙适配器与电池，
  统一 `available=false`，面板显示 `N/A`、顶栏隐藏图标，无崩溃
- 电源：REBOOT / POWER OFF 二次确认（3 秒内）生效，未误触发
- Wi-Fi 连接与二维码：受 VM 无无线网卡限制，仅完成代码路径与空列表降级；
  真机验证留待 M10 网络章节
- 顶栏未使用状态格自动隐藏；`UPD` 徽标待 M4 事件接入

---

## M3 主题系统（P0-5）`[ ]`

> 主题界面每个部分的功能细节待用户确认；先做基础设施，UI 细节按确认结果落地。

- [ ] 主题包格式：`theme.toml`（颜色/字体/尺寸）
- [x] 底栏右侧：屏幕键盘替换为文件浏览器 + 预览（文本 / 图片 / 音视频占位），左侧目录可导航、翻页
- [x] 左栏代理星座原型：星点状态 / 呼吸光晕 / 协作点线，知识流粒子与生长球，点击星点展开 L2 详情（任务、进度环、四轴性格、权限），底部 CPU+MEM / DISK+NET 仪表弧；全程无列表
- [ ] `aos-theme` CLI：list / apply / current
- [ ] 主题选择器 overlay + `T` 键轮换
- [ ] IPC `ThemeChanged` 广播到 bar / notifyd / HUD / launcher / foot
- [ ] 移植 5–10 套主题（MIT）
- [ ] 明暗变体、壁纸、终端配色联动
- [ ] 验收：切换主题全系统即时变化，重启保持

---

## M4 更新 / 安全 / XWayland（P0-6 / P0-7 / P0-9）`[~]`

### P0-6 更新与维护

- [x] `aos-update`：`bootc upgrade` + 迁移 + `bootc rollback`
- [x] 通道：stable / edge（镜像 tag）
- [x] 顶栏更新徽标
- [x] `fwupdmgr` 固件更新
- [ ] 验收：升级 → 重启 → 回滚成功（需要可用的 `aos-os` 镜像仓库，留待发布前）

### P0-7 安全默认值

- [ ] 安装默认 LUKS（与 M6 联动）
- [x] `firewalld` 默认拒绝入站
- [x] SSH 默认关闭，设置面板一键开启（限速 + 公钥）
- [x] 定时免密 sudo（15m/1h/1d/permanent）
- [~] 验收：SSH 显式开启 / 免密 sudo 已在灰度 VM 验证；默认无开放端口在镜像配置层验证，实际端口扫描随新镜像启动复验

### P0-9 XWayland

> 按用户要求本轮跳过，P0-8 完成后单独安排。

- [ ] 集成 `xwayland-satellite`
- [ ] X11 应用启动、焦点、剪贴板验证
- [ ] 快捷键/X11 窗口平铺回归
- [ ] 验收：运行一个 X11 应用无异常

---

## M5 菜单与默认应用（P0-8）`[x]`

- [x] `aos-menu` overlay：Install / Setup / Update / Trigger
- [x] 命令注册表 `menu.toml`（无新增依赖的 TOML 子集解析，缺失时用内置默认）
- [x] 默认应用：Chromium、Nautilus、LibreOffice、mpv、imv（Obsidian 留待 Flatpak，可选）
- [x] xdg-mime 默认关联（`/etc/xdg/mimeapps.list`）
- [x] 磁盘工具、截图、终端/编辑器选择
- [x] 验收：`Super+Space` 完成安装/设置/更新/截图等操作

**M5 验收记录（2026-11-17）**

- 构建：164 上 fmt / clippy（`-D warnings`）/ test（comp 16 项 + menu 3 项）/ release 通过，`build-shell.sh` 产出 15 个二进制
- 灰度 VM（热部署 `aos-menu`）：菜单面板完整，`INSTALL / SETUP / UPDATE / TRIGGER` 四组切换正常，`Enter` 执行 SCREENSHOT（合成器 IPC 日志 `执行菜单命令 label=SCREENSHOT`），`Esc` 退出；截图 `build/output/m5-menu.png`、`m5-update2.png`
- 合成器快捷键：热部署新 `aos-comp` 后 `Super+Space` 打开菜单、再按一次关闭（journal 记录 `拉起命令菜单` 与独占键盘），截图 `build/output/m5-super-open.png`
- 镜像 `127.0.0.1:5000/aos/os:nightly-20261117-m5` 构建并通过 `verify-image.sh`：15 个二进制依赖齐全、`/etc/aos/menu.toml` 与 `/etc/xdg/mimeapps.list` 存在、8 个默认应用桌面文件齐全，`xdg-mime` 返回 `org.gnome.Nautilus.desktop` / `chromium-browser.desktop`
- 未预装：Obsidian（Fedora 仓库无此包，留待 Flatpak / 官方包）

---

## M6 安装器与首个发行版（P0-1）`[x]`

- [x] `bootc-image-builder` 产 ISO/raw（替代仅 qcow2）
- [~] 安装向导：语言、键盘、用户、磁盘、LUKS 走 kickstart 参数化；交互向导与双系统不在首版
- [x] 无人值守安装配置
- [x] 首启向导 + 主题/Agent 选择
- [~] 首版回归：安装、登录、桌面已验证；更新/回滚留待发布前
- [x] 发布 AOS 0.1 镜像与校验和（`build/output/release`）
- [x] 验收：ISO 启动 → 加密安装 → 重启进桌面

**M6 进展记录（2026-11-17）**

- 安装路线定稿：复用 bootc-image-builder 的 Anaconda ISO，不自研安装器；默认交互安装，`AUTOMATED=1` 走 kickstart
- 新增 `build/build-iso.sh`（ISO）、`build/release.sh`（镜像 + ISO + SHA256SUMS）、`build/install/kickstart.toml.in`
- 无人值守支持语言 / 键盘 / 时区 / wheel 用户 / 清盘 / LVM / LUKS 口令；双系统仅交互安装支持
- 新增 `aos-welcome` 首启向导（THEME / AGENT），写入 `~/.config/aos/`，由 user unit 按完成标记拉起
- `aos-firstboot` 改为仅在无 uid ≥ 1000 用户时创建演示账号，ISO 安装后不再覆盖真实用户
- 镜像 `nightly-20261117-m6` 构建、推送并通过 `verify-image.sh`（16 个二进制 + 首启单元）
- ISO 已产出（`build/output/iso/bootiso/install.iso`，3.3 GB）：VM 从 ISO 启动 → Anaconda 自动部署 → 重启 → greetd → `aos/aos` 登录 → AOS 桌面 → 首启向导自动弹出
- 灰度 VM 验证向导渲染与选择保存（`theme=dark` / `agent=claude`），截图 `build/output/m6-welcome*.png`
- 修正：os-release `VERSION_ID=44`（跟随 Fedora 基础版本，供 osbuild 匹配发行版定义）、新增 `/etc/hostname=aos`
- 加密安装复验通过：`install-luks3` ISO 自动分区（LUKS + LVM）→ 解锁 → 直接进入 tuigreet（`%post` 已恢复 `graphical.target`）→ 登录 → 桌面 → 首启向导；截图 `build/output/m6-final-*.png`
- 发布目录 `build/output/release`：通用安装 ISO + `SHA256SUMS` + `RELEASE.txt`
- 范围裁剪：当前 BIB 的 `anaconda-iso` / `iso` 都是无人值守介质，首版无交互安装向导，也不支持双系统并存
- 发布：`aos-0.1-install.iso`（3.3 GB，sha256 `850eeb13…8f6f`），基于镜像 `nightly-20261117-m6`

---

## M7 AI / Agent 集成（P1-1）`[~]`

- [x] 首启 Agent 选择（仅 OpenCode）：`welcome.json` 的 `agent` 被 agentd 读取并写入用量快照，面板按选择展示
- [x] Agent CLI 懒安装（mise/npm）：`aos-agentd --install opencode`，优先 npm，缺 npm 时用 mise 装 Node LTS，离线给出明确提示
- [~] `aos-agentd` v0：多源资讯摄入 + 人格化筛选 + `knowledge.jsonl` / `field.json`（headless，UI 待接）
- [x] `aos-agentd` 部署：user systemd 单元 + `/etc/aos/agents.json` 默认配置 + 镜像打包
- [x] `aos-agentd`：账号、用量、花费：优先读 OpenCode SQLite 会话库（`session_message` / `message`），回退旧版 JSON 存储；额度无统一来源，保持 `N/A`
- [x] 真实对话后端：新增 `aos-agent-chat`，订阅 `AgentPrompt`，调用 OpenCode，通过 `AgentReply` 回传面板
- [x] Agent 面板显示用量：读 `<state>/agents/usage.json`，显示 AGENT / ACCOUNT / TOKENS / QUOTA / RESET / LAST，TOKENS 行附带本地记录花费
- [x] `Super+~` Quake 控制台：合成器快捷键 + 顶部 45% 下拉终端，再按一次关闭
- [x] 崩溃 → `coredumpctl` → Agent 诊断：新增 `aos-crash`（list / diagnose / latest），生成 Markdown 报告，`--ai` 交给 OpenCode
- [x] Skills 仓库（做应用/插件/主题）：`skills/` 内置 aos-app / aos-plugin / aos-theme，新增 `aos-skills`（list / install / new / doctor），安装时链接到 `~/.config/opencode/skills`
- [x] 验收：选 OpenCode 后可对话、看用量/花费、崩溃可诊断（对话与 SQLite 用量已在灰度 VM 用替身 CLI 验证；真实 OpenCode 登录后复验）

**M7 进展记录（2026-11-17，164 灰度 VM）**

- 新增 `aos-agentd/src/usage.rs`：探测 `claude` / `codex` / `opencode` / `qwen` 是否在 PATH；扫描各自会话日志汇总 token 与最近活动；Claude 读 `.credentials.json` 套餐与 `.claude.json` 邮箱，Codex 区分 API KEY / CHATGPT；额度与重置时间本地不可得时写 `N/A`
- 首启选择：`selected_agent()` 读 `$XDG_CONFIG_HOME/aos/welcome.json`（回退 `~/.config/aos/welcome.json`），实测 `agent=codex` → `usage.json.selected=codex`
- 懒安装：`aos-agentd --install claude|codex|opencode|qwen`，npm 全局失败时回退 `~/.local` 前缀；无 npm/mise 时提示离线需联网
- 面板：右侧新增 USAGE 区块，5 秒轮询 `usage.json`；VM 截图 `build/output/m7-panel2.png`（MISSING 状态与安装提示）
- Quake：`Super+~`（含 Shift）拉起 `foot --app-id=aos-quake`，窗口标记为 quake、整宽 45% 高度置顶；再按关闭。VM 实测输入 `echo quake-ok` 输出正常，日志 `Quake 控制台窗口 id=3`、`关闭 Quake 控制台`
- 灰度验证：164 上 fmt / clippy（`-D warnings`）/ test（agentd 28 项）通过；`build-shell.sh` 产出 16 个二进制；VM 热部署 `/tmp/aos-comp`、`/tmp/aos-agent-panel`、`/tmp/aos-agentd`
- 第二批（2026-11-17）：
  - 新增 `aos-crash`：解析 `coredumpctl list`（兼容 systemd 259 末尾 core 大小列），生成报告到 `~/.local/state/aos/crash/`，写 `latest.json`；`--ai` 映射 claude/codex/opencode/qwen 并注入报告
  - Agent 面板新增 `CRASH` 行（信号 + 可执行文件），高度调整为 196px；截图 `build/output/m7-crash-panel2.png`
  - 新增 `aos-skills` 与 `skills/` 仓库：`aos-app`、`aos-plugin`、`aos-theme` 三份技能；支持 `list / install [--claude] / new / doctor`
  - 打包：`build-shell.sh` 18 个二进制；`os/Containerfile` 软链 `aos-crash`、`aos-skills`，并复制 `skills/` 到 `/usr/share/aos/skills`；菜单新增 `CRASH REPORT` 与 `SKILLS`
  - VM 实测：`kill -SEGV` 触发 coredump → `aos-crash list` 正确显示 PID/SIG/EXE → `diagnose` 生成报告 → 面板显示 `SIGSEGV · bash`；`aos-skills install aos-theme` 安装到用户目录
- 未做：资讯流接入左栏
- 第三批（2026-11-17）：
  - 新增 `aos-agent-chat` 对话后端：订阅 `AgentPrompt`，按 `welcome.json` 选择 CLI（claude `-p` / codex `exec --skip-git-repo-check` / opencode `run` / qwen `-p`），独立线程执行后通过新增的 `Request::AgentReply` 回传，面板追加 `::` 消息
  - 协议新增 `Request::AgentReply` / `Event::AgentReply`，补序列化往返测试；`aos-shell.target` 增加 `aos-agent-chat.service`
  - Claude 额度接入官方 OAuth 用量接口：读取 `~/.claude/.credentials.json` 的 accessToken，curl 拉取 `five_hour` / `seven_day` 利用率与重置时间，缓存 15 分钟；`AOS_QUOTA_OFFLINE=1` 可完全离线
  - 面板 QUOTA/RESET 显示 `5H 42% · 7D 13%` / `11-17 06:00`
  - VM 验证：替身 `claude` 脚本完成 `hello → FAKE-AGENT` 往返（截图 `build/output/m7-chat.png`）；额度用替身 curl 验证解析与面板显示（截图 `build/output/m7-quota.png`）；替身与临时服务已清理
  - 未做：真实 Claude 账号额度未在 VM 登录复验；Codex/OpenCode/Qwen 额度仍为 `N/A`；资讯流 UI 待接
- 第四批（2026-11-17）：收敛为 OpenCode 单一 Agent
  - 首启只提供 `OPENCODE`；`aos-agent-chat` 只映射 `opencode run`；`aos-crash --ai` 只调用 OpenCode；`aos-skills --claude` 改为 `--opencode`，链接到 `~/.config/opencode/skills`
  - 用量改为优先读 OpenCode SQLite（`opencode debug paths db` → `session_message` / `message`），失败回退 `~/.local/share/opencode/storage`；汇总 input/output/reasoning/cache token 与 `cost`，面板 TOKENS 行追加 `$花费`
  - 删除 Claude OAuth 额度、Codex/Qwen 扫描与 `quota.json`；QUOTA/RESET 统一显示 `N/A`
  - 镜像新增 `sqlite` 包（下次镜像构建生效）
  - 验证：164 fmt / clippy（`-D warnings`）/ workspace test 全绿；VM 用替身 `opencode` + `sqlite3` 实测 `usage.json`（205 tokens / 3 会话 / $0.0142）与面板 `205 · 3 SESS · $0.01`，对话 `hello → FAKE-OPENCODE: hello`，首启仅 `OPENCODE`；截图 `build/output/m7-opencode-panel.png`、`m7-opencode-chat.png`、`m7-opencode-welcome.png`；替身与临时服务已清理

---

## M8 开发环境（P1-2）`[ ]`

- [ ] Neovim + LazyVim 默认配置
- [ ] mise + 预置工具（gh/uv/lazygit）
- [ ] 语言栈安装菜单（Node/Rust/Python/Go/Java…）
- [ ] Docker/Compose 或 podman 别名；Docker DB
- [ ] 验收：新机器快速跑起一个项目

---

## M9 本地化与输入法（P1-3）`[ ]`

- [ ] Slint i18n（zh/en 先行）
- [ ] fcitx5 + 拼音，候选窗跟随主题
- [ ] locale/键盘布局切换 `Super+I`
- [ ] 验收：中文输入、界面切换、重启保持

---

## M10 网络 / 远程 / 分享（P1-4）`[ ]`

- [ ] Tailscale 面板（连接/出口节点/Taildrop）
- [ ] LocalSend（防火墙放行）
- [ ] 远程桌面（wayvnc/RDP over SSH）
- [ ] Wi-Fi 门户、DNS、频段、测速、二维码分享
- [ ] 验收：局域网传文件、远程控制、门户登录

---

## M11 P1 收尾 `[ ]`

- [ ] Web Apps / PWA（Chromium `--app` + .desktop 生成）
- [ ] Microsoft 365 Web Apps
- [ ] 世界时钟 / 天气 / 日历面板
- [ ] 通知与剪贴板体验收尾
- [ ] 首版 RC 验收清单

---

## 已知风险 / 待确认

- 主题界面每个部分的功能细节：待用户确认（M3 UI 落地前）
- 安装器 LUKS + 双系统：需要多次虚拟机/真机验证
- 硬件广度（NVIDIA/ARM/Mac）：首个版本不做
- XWayland 与自研合成器的焦点/剪贴板兼容性需要实测
- 50 语言/更多输入法：首个版本只做中英

## 变更记录

- 2026-11-16：M0 完成；建立本看板；进入 M1。
- 2026-11-16：M1 完成（P0-3 / P0-4 / P0-10 / P0-11 全部验收）；新增 `aos-idle`、`aos-capture`、`aos-clipboard`，通知守护支持动作/图标/折叠/勿扰；顺带修复顶栏输入区域回归。进入 M2。
- 2026-11-16：M2 完成（P0-2）；新增 `aos-control` 五面板与顶栏状态区，合成器新增 `system` 后台线程统一执行 wpctl/nmcli/bluetoothctl/upower/brightnessctl；VM 硬件缺失项统一 `N/A` 降级。进入 M3。
- 2026-11-17：M7 后端先行：新增 headless `aos-agentd` v0（JSON Feed / RSS / Atom / 纯文本摄入，人格四轴筛选，按链接或标题去重与冲突标记，`knowledge.jsonl` 追加 + `field.json` 原子快照）；左栏接入与 IPC 留待后续。
- 2026-11-17：`aos-agentd` 部署完成：新增 user systemd 单元并挂入 `aos-shell.target`，镜像内置 `/etc/aos/agents.json` 与示例笔记，`build-shell.sh` / `Containerfile` 纳入打包。
- 2026-11-17：M4 更新与安全落地：新增 `aos-update`（status/check/upgrade/rollback/channel/firmware）与 `aos-security`（SSH 开关 / 定时免密 sudo / 防火墙状态）；更新检查由 systemd 定时器缓存，顶栏 `UPD` 徽标接入；控制中心新增 SECURITY 页；镜像默认启用 firewalld（public zone 零服务）、禁用 sshd、内置加固 SSH 配置。真实升级/回滚验收留待发布前。
- 2026-11-17：M4 灰度验收：新镜像 `127.0.0.1:5000/aos/os:nightly-20261117` 构建并校验通过（14 个二进制、firewalld/timer 已启用、sshd 默认关闭）；灰度 VM 验证 `sshd -T` 加固项、`ssh on/off`、`sudo 15m` 生效与撤销、`aos-update` bootc 解析与降级；顶栏 `UPD 0.1` 与控制中心 SECURITY 页截图存 `build/output/`。firewalld 端口扫描与真实升级/回滚随下次镜像启动复验。
- 2026-11-17：P0-9 XWayland 按用户要求跳过，进入 M5。新增 `aos-menu` overlay 与 `menu.toml` 命令注册表（INSTALL / SETUP / UPDATE / TRIGGER），`Super+Space` 打开菜单、`Super+Shift+Space` 保留启动器；默认应用与 xdg-mime 关联写入镜像；clippy/test 通过，VM 验收待灰度部署。
- 2026-11-17：M5 落地验收：灰度 VM 直接拉起菜单完成渲染/切组/执行/退出验证；热部署新合成器后 `Super+Space` 打开/关闭菜单；镜像 `nightly-20261117-m5` 校验通过（15 个二进制、默认应用桌面文件与 mime 关联齐全）。M5 完成，下一节点 M6 安装器。
- 2026-11-17：M6 安装与首启落地：新增 `build/build-iso.sh` / `build/release.sh` / `build/install/kickstart.toml.in`，复用 Anaconda 交互安装并提供无人值守 LUKS 配置；新增 `aos-welcome` 首启向导与 user unit；`aos-firstboot` 不再覆盖安装器创建的用户；镜像 `nightly-20261117-m6` 校验通过（16 个二进制）。ISO 实际产出与加密安装验收待 sudo 授权后补验。
- 2026-11-17：M6 完成：ISO 实机链路通过（自动安装 → 重启 → 登录 → 桌面 → 首启向导），LUKS 加密安装与解锁通过；修复 os-release `VERSION_ID=44`、`/etc/hostname=aos`、文本安装默认 target 为 multi-user（kickstart `%post` 恢复 graphical）；发布 `aos-0.1-install.iso` 与校验和。受 BIB 能力限制，首版无交互向导/双系统，更新与回滚随发布前复验。进入 M7。
- 2026-11-17：M7 首批落地：`aos-agentd` 新增本地用量探测（claude/codex/opencode/qwen）与 `--install` 懒安装，`welcome.json` 的 Agent 选择写入 `usage.json`；Agent 面板新增 USAGE 区块；合成器新增 `Super+~` Quake 下拉终端。164 上 fmt/clippy/test 通过，灰度 VM 热部署验证面板用量与 Quake 开关，截图 `build/output/m7-panel2.png`、`m7-quake2.png`。
- 2026-11-17：M7 第二批落地：新增 `aos-crash`（coredumpctl 崩溃报告 + `--ai` Agent 分析）与 `aos-skills`（技能仓库 list/install/new/doctor），内置 aos-app / aos-plugin / aos-theme 三份技能；面板增加 CRASH 行；容器打包与菜单入口同步。VM 实测 SIGSEGV 崩溃 → 报告 → 面板显示通过，截图 `build/output/m7-crash-panel2.png`。
- 2026-11-17：M7 第三批落地：新增 `aos-agent-chat`（AgentPrompt → CLI → AgentReply）与协议回复事件，面板可真实对话；Claude 额度接入 OAuth 用量接口并缓存 15 分钟，面板显示 5H/7D 利用率与重置时间。VM 用替身 CLI/curl 验证对话与额度链路，截图 `build/output/m7-chat.png`、`m7-quota.png`。

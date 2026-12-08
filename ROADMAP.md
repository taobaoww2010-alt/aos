# AOS 研发路线与进度

> 阶段目标（1.x，已达成）：对齐 Omarchy 4.5 的日常可用能力，完成 P0 全部 + P1 全部，发布可安装版本。
> 当前产品目标（1.2 起）：把副驾做成桌面的第一入口 —— 用户一句话下任务，Agent 在可见、可控、
> 有预算的前提下执行；凡是影响副驾行为的开关（模型、权限、观察、预算）都要能在界面上改、
> 点击即生效、重启仍保留，而不是去改配置文件。
> 本文件是唯一进度看板：每次大节点结束更新状态、验收结果和变更记录。

## 状态图例

- `[ ]` 未开始
- `[~]` 进行中
- `[x]` 已完成
- `[!]` 阻塞 / 待用户确认

## 当前状态

- 当前里程碑：**M16 副驾设置项：模型入口 / 权限策略 / 观察 / 预算** `[x]`（真机 <device-host> 已热部署验证，见下节）
- 上一节点：**AOS 1.1 打包完成**（镜像 `1.1` + 安装介质 `aos-1.1-installer.img.xz` 3.66G + 写盘器 1.1）
- 下一节点：① 面板设置区的**点击路径回归**（依赖 HiDPI 半画修复，当前用 IPC / 配置注入验证）；
  ② M10 真机项（LocalSend / 门户 / Tailscale 登录）无真机，保持阻塞；③ 下次镜像构建把 M16 二进制带进安装盘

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

## M3 主题系统（P0-5）`[x]`

> 主题界面每个部分的功能细节待用户确认；先做基础设施，UI 细节按确认结果落地。

- [x] 主题包格式：`theme.toml`（颜色/字体/尺寸）
- [x] 底栏右侧：屏幕键盘替换为文件浏览器 + 预览（文本 / 图片 / 音视频占位），左侧目录可导航、翻页
- [x] 左栏代理星座原型：星点状态 / 呼吸光晕 / 协作点线，知识流粒子与生长球，点击星点展开 L2 详情（任务、进度环、四轴性格、权限），底部 CPU+MEM / DISK+NET 仪表弧；全程无列表
- [x] `aos-theme` CLI：list / apply / current
- [x] 主题选择器 overlay + `T` 键轮换
- [x] IPC `ThemeChanged` 广播到 bar / notifyd / HUD / launcher / foot
- [x] 移植 5–10 套主题（MIT）
- [x] 明暗变体、壁纸、终端配色联动
- [x] 验收：切换主题全系统即时变化，重启保持

**M3 验收记录（2026-11-18，164 + 灰度 VM）**

- 主题包：`theme.toml` 支持 `[dark]` / `[light]` / `[terminal]`，内置 6 套 MIT 主题
  （tron / nord / gruvbox / dracula / solarized / catppuccin），镜像安装到 `/usr/share/aos/themes`
- `aos-theme`：`list` / `current` / `apply <name>` / `picker`；`apply` 写
  `~/.config/aos/theme` 并同步运行中的合成器，未运行时提示下次启动生效
- IPC：`Event::ThemeChanged` 改为携带 `ActiveTheme`（完整调色板 + 字体 + 壁纸），
  顶栏 / 通知 / HUD / 启动器 / 菜单 / 控制中心 / 剪贴板 / 截图 / 速览 / Agent 面板
  全部即时换色；`Super+Shift+D` 明暗切换，`Super+Shift+T` 打开选择器
- 选择器：列表 + 三色小样 + 大色块预览，`↑↓` 选择、`T` 即时轮换、`Enter` 应用并关闭
- 终端：合成器把当前变体写入 `~/.config/foot/foot.ini` 的
  `[colors-dark]` / `[colors-light]`，不再产生 foot `[colors]` 弃用警告
- 壁纸：主题可指定图片路径，合成器解码后用 `MemoryRenderBuffer` 铺底；
  未指定时使用当前变体 `bg` 纯色（用 640×400 渐变 PNG 验证通道顺序正确）
- 验收证据：164 fmt / clippy（`-D warnings`）/ test 全绿；`build-shell.sh` 21 个二进制；
  镜像 `localhost/aos-os-dev:m3` 构建并通过 `verify-image.sh`；
  VM 实测 nord 深色、nord 浅色、solarized 选择器、`T` 轮换、壁纸、
  重启后保持 `solarized` 浅色（截图 `build/output/m3-*.png`）

---

## M4 更新 / 安全 / XWayland（P0-6 / P0-7 / P0-9）`[~]`

### P0-6 更新与维护

- [x] `aos-update`：`bootc upgrade` + 迁移 + `bootc rollback`
- [x] 通道：stable / edge（镜像 tag）
- [x] 顶栏更新徽标
- [x] `fwupdmgr` 固件更新
- [x] 验收：升级 → 重启 → 回滚成功（本地 bootc 镜像仓库 + 灰度 VM 全链路通过，见 M15）

### P0-7 安全默认值

- [x] 安装默认 LUKS（TUI / GUI 默认选中 LUKS，并存安装自动关闭；见 M15）
- [x] `firewalld` 默认拒绝入站
- [x] SSH 默认关闭，设置面板一键开启（限速 + 公钥）
- [x] 定时免密 sudo（15m/1h/1d/permanent）
- [~] 验收：SSH 显式开启 / 免密 sudo 已在灰度 VM 验证；默认无开放端口在镜像配置层验证，实际端口扫描随新镜像启动复验

### P0-9 XWayland

> 采用 Smithay 原生 `xwayland` feature（`XWayland::spawn` + `X11Wm`），
> 不引入外部 `xwayland-satellite`。

- [x] 启动 XWayland 并挂接事件源（DRM / winit 两条后端）
- [x] X11 顶层窗口并入 workspace：map 接受、平铺、焦点、关闭
- [x] X11 override-redirect 窗口独立跟踪与渲染
- [x] X11 ↔ Wayland 剪贴板双向桥接
- [x] 应用启动注入 `DISPLAY=:N`
- [x] 包装脚本 `/usr/local/bin/Xwayland`：无 dmabuf 时强制 `-shm -glamor off`
- [x] 灰度 VM：`mpv --gpu-context=x11` 窗口出现并平铺，点击后 `q` 可退出（键盘焦点生效）；
      截图 `build/output/m4-x11-mpv.png`、`m4-x11-quit.png`
- [ ] 剪贴板实测：随 RC1 镜像（含 `xclip`）在干净安装中复验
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
- [x] 安装向导：自研 TUI（语言 / 键盘 / 时区 / 磁盘 / 安装方式 / 账户），整盘与并存安装均可用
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
- 发布：`aos-0.1-install.iso`（3.3 GB，sha256 `850eeb13…8f6f`），基于镜像 `nightly-20261117-m6`

**M6 续（2026-11-19）：自研安装器 + 双启动 + 瘦身**

- 安装介质改为自建 GPT 镜像（p1 ESP + p2 `AOSLIVE` ext4 live 根，grub EFI standalone），整盘 `dd` 到 U 盘即可启动
- 新增 Rust TUI 安装器 `installer/`：七行（Language / Keyboard / Timezone / Disk / Mode / Account / Encryption），`←` `→` 改选项，确认页区分 `erase` 与 `install`
- 整盘安装：`bootc install to-disk --wipe --filesystem xfs --target-transport oci-archive`；系统镜像作为载荷 `/var/lib/aos/payload.tar` 随介质携带，安装全程离线
- 并存安装（双启动）：`sfdisk --append` 在最大空闲区建 `AOSROOT`（≥16 GiB），`mkfs.xfs`，`bootc install to-filesystem --skip-finalize` 复用现有 ESP；不改动已有分区与 Windows 引导文件
- QEMU + OVMF 验证：假 Windows 盘（ESP + OTHEROS 数据分区 + 19.5 GiB 空闲）并存安装五步全通过，原数据保留，目标盘可独立启动进入 AOS 登录界面
- 瘦身：live 根改为 `dnf --installroot` 最小集（分区工具 + bootc + kernel + dracut），桌面镜像仅作载荷；镜像 14G/8.1G → 7.7G/3.5G
- 首启 `aos-firstboot` 修复：从 `/boot/aos-install.conf`（并存时同时写 ESP 副本）读用户名与口令哈希建号，组缺失时降级重试
- 分发：`aos-0.1-installer.img.xz`（3.5 GB，sha256 `aee63574…9c3c8241`）上线 `www.daoyi.xin/downloads/aos/`
- Windows 写盘器 `aos-writer.exe`（490 KB，交叉编译 x86_64-pc-windows-gnu）：列出物理磁盘并拒绝系统盘、`diskpart clean` 后写 `\\.\PhysicalDriveN`、下载走 curl 并校验 SHA-256、支持 `--image` 离线；解压逻辑在构建机上对发布镜像验证一致（7.7 GB / 143 秒）
- 加密：0.1 暂不提供（bootc 引导链限制），移至 0.2

**M6 续（2026-11-19）：图形安装器与 Mac 支持**

- 安装器拆分为核心库 `aos_installer`（disk/engine）+ 两个前端：TUI（crossterm）与 GUI（Slint 1.18，`backend-linuxkms` + `renderer-software`，直接跑在 DRM/KMS 上，不依赖桌面会话）
- GUI 页面：七项设置（语言/键盘/时区/磁盘/方式/账户/加密）→ 确认（勾选后写入）→ 五步进度与日志 → 完成/失败；鼠标与键盘均可操作
- GUI 端到端验证（QEMU + bochs KMS）：鼠标切换语言、点击输入口令、确认页、清空并安装五步全通过，完成页可重启；图形后端不可用时自动回退 TUI
- live 启动脚本 `aos-installer-launch`：有 `/dev/dri/card0` 时先起 GUI，GUI 返回 3（无可用图形后端）自动回退 TUI
- live 根补 `libseat libinput libdrm libxkbcommon fontconfig freetype wqy-zenhei-fonts` 与 `kernel-modules-extra`
- Mac（Intel）：文档补充 Option 键启动、T2 允许外部介质、Apple Silicon 不支持；安装镜像补 `kernel-modules-extra` 提升老机型键盘/触控板兼容；已安装系统补 `kernel-modules-extra` + `linux-firmware`（Broadcom Wi-Fi / i915 / amdgpu）
- 无线：系统镜像内置 Broadcom `wl`（BCM4360，MacBook Air 2013–2017）——构建期用 RPM Fusion `akmod-wl` 编译为 kmod 固化进镜像，工具链用完即删；同时补 `NetworkManager-wifi`、`wpa_supplicant`、`iw`

---

## M7 AI / Agent 集成（P1-1）`[x]`

- [x] 首启 Agent 选择（仅 OpenCode）：`welcome.json` 的 `agent` 被 agentd 读取并写入用量快照，面板按选择展示
- [x] Agent CLI 懒安装（mise/npm）：`aos-agentd --install opencode`，优先 npm，缺 npm 时用 mise 装 Node LTS，离线给出明确提示
- [x] `aos-agentd` v0：多源资讯摄入 + 人格化筛选 + `knowledge.jsonl` / `field.json`；左栏星座与知识流已接入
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
- 第五批（2026-11-17）：资讯流接入左栏，M7 完成
  - `field.json` 每个智能体补充性格四轴与最近 5 条知识（`recent`），`last_item` 在重启后也能从知识库回填
  - 左栏每 2 秒读 `<state>/agents/field.json`，按状态映射星座颜色、按知识量调整星点大小；知识流显示 `N IN · Q Q`、最新条目标题与 `来源 · 智能体 · 相关性`
  - 点击星点的详情浮层使用真实性格四轴与最近条目，`TASK/TOKENS` 环改为 `CORPUS/RELEV.`
  - 文件缺失或损坏时保留原演示星座，不影响系统监控
  - 验证：164 fmt / clippy / test 全绿（HUD 新增 2 项快照映射测试）；VM 用真实 `aos-agentd`（ATLAS / SCOUT / MAKER）验收，左栏显示 `4 IN · 6 Q`、最新条目与详情浮层；截图 `build/output/m7-feed-hud.png`、`m7-feed-detail.png`

---

## M8 开发环境（P1-2）`[x]`

- [x] Neovim + LazyVim 默认配置（`/usr/share/aos/nvim`，会话启动时 `aos-dev init` 复制到用户目录）
- [x] mise + 预置工具（gh / uv / lazygit；mise 固定版本随镜像）
- [x] 语言栈安装菜单（Node / Rust / Python / Go / Java，走 mise 用户级安装）
- [x] podman 别名；本地 PostgreSQL 开发库（`aos-dev db`）
- [x] 验收：从零跑起 Node / Cargo / Go / Python / Java 项目

- 实现（2026-11-17）
  - 新增 `os/packages/dev.list`：Neovim、LazyVim 依赖、Node 22、Python、Go、Rust、Java（含 devel）、gh、uv、lazygit、podman-compose
  - `/usr/share/aos/nvim` 提供 LazyVim 默认配置；`aos-dev-setup.service` 在会话启动时仅在用户没有配置时复制
  - 新增 `aos-dev`：`status` / `stacks` / `install` / `init` / `containers` / `db`；语言栈用 `mise use -g` 装到用户目录，适配 bootc 只读 `/usr`
  - `/etc/profile.d/aos-dev.sh`：`docker` → `podman`、`docker-compose` → `podman-compose`，交互式 shell 激活 mise
  - 菜单新增 DEV 组，`EDITOR` 改为 nvim；mise 固定 2026.11.9 从官方 CDN 安装
  - 验证：164 菜单测试 3/3；开发验证镜像中 `aos-dev status` 列出版本，空 HOME 写入 4 份 LazyVim 配置，Node / Cargo / Go / Python / Java 25 从零跑通，`docker` / `docker-compose` 映射为 podman；完整镜像 `localhost/aos-os-dev:m8` 构建并通过 `verify-image.sh`（19 二进制、开发命令、LazyVim 配置、`aos-dev init/status`）；日志 `build/output/m8-dev-check.log`、`m8-image-verify.log`
  - 未覆盖：LazyVim 插件首次同步（GitHub 带宽下单插件超过 2 分钟，已中止；只验证 lazy.nvim 引导与 Lua 语法）、`aos-dev db` 拉取 PostgreSQL 镜像

---

## M9 本地化与输入法（P1-3）`[x]`

- [x] Slint i18n（zh/en 先行）
- [x] fcitx5 + 拼音，候选窗跟随主题
- [x] locale/键盘布局切换 `Super+I`
- [x] 验收：中文输入、界面切换、重启保持

---

## M10 网络 / 远程 / 分享（P1-4）`[~]`

- [x] Tailscale 面板（连接/出口节点/Taildrop）
- [x] LocalSend（防火墙放行）
- [x] 远程桌面（wayvnc over SSH）
- [x] Wi-Fi 门户、DNS、频段、测速、二维码分享
- [!] 验收：局域网传文件、远程控制、门户登录 —— 无真机可用，暂阻塞；
  VM 内已用替身脚本/宿主转发验证过 wayvnc、Tailscale、共享端口与二维码链路（见 M15）

**M10 进展记录（2026-11-17，164 灰度 VM）**

- 网络页新增 `DNS / GW / BAND` 摘要行与 `SPEED / SHARE QR / LOGIN` 按钮；`NetworkDetail` 事件随 3 秒快照变化广播
- 测速：后台 `curl` 拉 2 MB，实测显示 `2.6 Mbps · 955 ms`（QEMU 用户态网络），失败/超时回 `SystemNotice`
- 二维码：`nmcli -s` 取口令 + `qrencode` 生成 PNG，Slint 以 RGBA 显示浮层；
  实测 `WIFI:T:WPA;S:AosHome;P:aos12345;;` 二维码正常，`CLOSE`/`Esc` 关闭
- 无活动 Wi-Fi 时回退到最近使用的已保存 Wi-Fi；VM 无无线网卡，用临时配置 `AosTest` 验证
- 门户：`nmcli networking connectivity` 判定，`LOGIN` 打开 Chromium 平台门户页（真机门户实测待补）
- 证据：`build/output/m10-net.png`、`m10-speed.png`、`m10-qr.png`
- 打包：`base.list` 增加 `qrencode`；灰度 VM 用 `bootc usroverlay` + `dnf` 临时安装验证
- 新增 `aos-share`：`on/off` 管理 firewalld 53317 tcp+udp，`localsend` 走 Flatpak，菜单新增 SHARE 组；
  VM 实测端口出现/移除，VM 无无线网卡与 LocalSend 客户端，真机互传待补
- 新增 `aos-tailscale`（status --json / up / down / exit-node / taildrop）与 15 秒轮询 `TailscaleChanged`；
  控制中心第 6 页与顶栏 `TS`，替身脚本验证 `Connected / 100.64.0.2 / PEERS 3 / home-gw` 全链路
- 新增 `zwlr_virtual_pointer_manager_v1` 与 `aos-remote`（wayvnc 0.9，固定 127.0.0.1:5900）；
  VM 经 QEMU hostfwd 验证截图、键盘输入、远程点击，证据 `m10-wayvnc*.png`

**M10 镜像与收尾（2026-11-18，164）**

- 镜像 `localhost/aos-os-dev:m10`（`5d9098f24727`）构建并 `verify-image.sh` 通过：
  `qrencode / tailscale / wayvnc / flatpak` 齐全、`tailscaled` 已启用、三个新脚本 `ldd` 无缺失；
  镜像内二进制已确认含 `TailscaleChanged` / `VirtualPointer`
- 踩坑：`SKIP_SHELL_BUILD=1` 复用了 19:14 的旧 `build/shell/`，首轮镜像实为 M9 二进制且校验仍通过；
  重建 Shell 后镜像才真正包含 M10 改动（`verify-image.sh` 不校验版本，构建前须先跑 `build-shell.sh`）
- 首轮校验发现 `flatpak` 缺包（LocalSend 依赖），已补入 `os/packages/net.list`
- 构建救急：mise CDN 限速到 5 KB/s，改由宿主机预取 + 本地 HTTP 源，
  `Containerfile` 增 `MISE_URL` 覆盖项，`build-image.sh` 增 `BUILD_ARGS` 透传
- 修复 `aos-share status` 非 root 误报：polkit 拒绝 `--query-port` 时改读
  `/etc/firewalld/zones/<zone>.xml` 永久配置并标注 `(permanent)`；镜像内 `nobody` 实测通过

---

## M11 P1 收尾 `[x]`

- [x] Web Apps / PWA（Chromium `--app` + .desktop 生成）
- [x] Microsoft 365 Web Apps

**M11 进展记录（2026-11-18）**

- 新增 `aos-webapp`（list / add / remove / open / presets）：生成 `~/.local/share/applications/aos-webapp-<slug>.desktop`，
  `Exec=chromium-browser --app=<url> --class=aos-webapp-<slug>`；内置 M365（word/excel/powerpoint/onedrive/outlook/teams）
  与 notion/figma/slack/gmail/chatgpt 等 19 个预置
- 镜像 `localhost/aos-os-dev:m11`（`de4ed7a3d30d`）校验通过，`verify-image.sh` 覆盖 add/list/remove 往返
- 灰度 VM：`add m365` 后启动器命中 `Microsoft 365`，打开为无地址栏窗口（`m11-vm-m365.png`）
- 顺带修复启动器只渲染前 8 条、第 9 条起不可选的问题（滑动窗口 + `total` 真实条数），
  菜单 INSTALL 组新增 `WEB APPS` / `M365`
- [x] 世界时钟 / 天气 / 日历面板
- [x] 通知与剪贴板体验收尾
- [x] 首版 RC 验收清单

**M11 第二批（2026-11-18）**

- 新增 `aos-glance`：`Super+G` 打开独立 overlay，三列为世界时钟（7 城 / UTC 偏移 / 日期差）、
  天气（Open-Meteo，10 分钟刷新，失败 N/A）、日历（6×7、翻月 / 回今天）
- 世界时钟按系统 tzdata 换算（临时切 `TZ` + `localtime_r`，无新增依赖），缺 tzdata 退固定偏移
- 镜像 `localhost/aos-os-dev:m11`（`48d3cd7b114`）重建，`verify-image.sh` 通过（`aos-glance missing=0`）
- 灰度 VM：`Super+G` 打开 / 关闭、`→` 翻月、`t` 回今天；天气超时降级不影响其余两列；
  本地天气样本驱动下 4 天预报完整（`m11-vm-glance-*.png`）

**M11 第三批（2026-11-18）**

- 通知：卡片悬停暂停倒计时（记录剩余时长，移开后恢复）；点击正文触发默认动作；
  `Super+Shift+N` 切换勿扰，与顶栏 `DND` 同一条 IPC 链路
- 剪贴板：`ThemeChanged` 实时换色；点击条目按原始索引发 `ClipboardPaste` 并退出；
  历史为空 / 过滤无匹配时显示对应提示
- 镜像 `localhost/aos-os-dev:m11`（`61433bf52105`）重建，`verify-image.sh` 通过
- 灰度 VM：2 秒通知悬停 4.5 秒不消失、移开 2.5 秒消失；正文点击日志
  `通知动作 action=default`；勿扰期间通知只进历史；点击剪贴板条目后终端粘出所选文本；
  面板打开时 `Super+Shift+D` 即时换色（`m11-vm-notify-*.png`、`m11-vm-clipboard*.png`）
- 已知问题：`Super+V` 每次都会新建面板进程，连续按键会叠层（待后续加 toggle 语义）

**AOS 0.1-rc1 验收清单（2026-11-18 通过）**

> 每条都要有可复现命令或截图证据；证据统一放 `build/output/rc1-evidence/`。

构建与产物：

- [x] 164 校验：`cargo fmt --check` + `cargo clippy --workspace -- -D warnings` + `cargo test --workspace` 通过（先清理 25 个文件的历史格式漂移）
- [x] `build-shell.sh` 产出 21 个二进制（12:16）
- [x] 镜像 `aos-os:0.1-rc1`（`acdd505b18f5`）构建成功，`verify-image.sh` 78 项 ok、无 MISSING，已推送 `127.0.0.1:5000/aos/os:0.1-rc1`
- [x] 安装 ISO 产出：`build/output/release/aos-0.1-rc1-install.iso`（4.0G，sha256 `948eeacd…e0091`）+ `SHA256SUMS` + `RELEASE.txt`

干净安装（全新 30G 磁盘，LUKS + LVM）：

- [x] Anaconda 自动安装 → 重启 → LUKS 解锁 → tuigreet → 登录
- [x] 首启向导（THEME / AGENT）弹出并保存
- [x] 桌面完整：顶栏、左栏星座、终端、底栏文件浏览器
- [x] 主题：`Super+Shift+T` 选 nord 应用，重启后保持
- [x] X11：会话终端直接 `xterm`（不再报 DISPLAY），窗口平铺、点击聚焦、键盘输入正常；`mpv` 本轮未复测
- [x] 剪贴板：X11 `xclip` 设值出现在剪贴板历史；面板回填的值可被 `xclip -o` 读出（双向）
- [x] 快捷键：`Super+Space` 菜单、`Super+G` 速览、`Super+V` 剪贴板、`Super+E` 控制中心、`Super+Shift+T` 主题；`Super+~` 受 VNC 工具键名限制未复测
- [x] 安全页：sshd 默认关闭、firewalld 运行且无开放服务/端口；`aos-update status` 正常（registry 在 VM 内不可达属预期）
- [x] 已知限制记录：真实 `bootc upgrade/rollback` 依赖可用镜像仓库，首版不作为 RC 阻塞项

---

## M12 副驾：双模式与接管协议 `[x]`

- [x] 顶栏常驻副驾状态点（空闲 / 观察 / 执行 / 待授权 / 暂停 / 你接管）
- [x] 非模态右侧侧坞：打开不抢焦点，点击才输入，`Esc` / `Super+A` 收起
- [x] 任务卡：暂停 / 我来 / 交还
- [x] 观察开关：授权后把焦点窗口标题与 `app_id` 带给 Agent
- [x] 全屏自动勿扰（不覆盖用户持久化设置）

**验收（2026-11-18）**：镜像 `localhost/aos-os-dev:m12`（`5ac7bcc269b`）verify 通过；
灰度 VM 已测非模态侧坞、任务卡三动作、观察上下文、全屏自动勿扰，
证据见 `compositor/tasks.md` T50 与 `build/output/m12-vm-*.png`。

**M12 设计要点（2026-11-18）**

- 交流三通道：唤起式意图栏（发起 / 改范围）、任务卡按钮（批准 / 否决 / 重试 / 接管 / 回滚）、
  任务内对话线程（仅消歧 / 协商 / 探索）；侧坞是任务线程，不是全局聊天窗
- 四条红线：不抢焦点、观察需授权且可见、打扰分级、随时接管
- 工作区即契约：人类工作区默认只读/不可见，智能体工作区可自由执行，跨区流动必须显式
- 全屏视频自动进入勿扰；退出全屏恢复用户原来的勿扰选择

---

## M13 视觉修订：Tokyo Night 三栏 `[x]`

> 用户提供的 `desktop.svg` 设计稿。RC1 保持现状发布，本项在 RC1 之后做。
> 已在灰度 VM 热部署验收；随下一次镜像构建进入安装盘。

- [x] 新增内置主题 `tokyo-night`：底色 `#1a1b26`、前景 `#c0caf5`、强调 `#7dcfff`，
  紫 `#bb9af7` / 绿 `#9ece6a` / 黄 `#e0af68`；默认主题切到 tokyo-night
- [x] 主题格式补语义色 `success` / `warning` / `accent-alt`（旧主题缺省回退现有字段）
- [x] 布局改为比例三栏：左右各 29.4%、中栏 41.2%（1600 宽即 470 / 660 / 470），
  按屏幕尺寸等比缩放；合成器 layer-shell 补 margin 支持
- [x] 文件管理器移入中栏下半区（占屏高 40.2%，36px 标题条 + 列表/预览分栏）；
  副驾仍按需呼出，但落在固定右栏（470 宽、顶栏到底栏之间），Esc 收起
- [x] 新增 38px 底栏模式条（版本 / 智能体场 / 终端 / 副驾 + 日期时间 + 链路状态）
- [x] 关闭四角角标 / 网格 / 扫描线，改为纯 1px 分割线；左栏重做星座、知识流、
  雷达、双仪表与系统日志；顶栏改为扁平页签；foot 关闭 CSD 标题栏
- [x] 证据：`build/output/m13-desktop.png`、`build/output/m13-desktop-copilot.png`

---

## M15 发布前验收：升级/回滚、默认 LUKS、队列与会话、冒烟自动化 `[x]`

- [x] bootc 升级 / 回滚全链路（本地 registry `10.0.2.2:5000`，VM 内 `bootc switch` → 重启 → `aos-update upgrade` → 重启 → `aos-update rollback` → 重启）
- [x] 安装器默认 LUKS（TUI + GUI，整盘安装默认选 LUKS，并存安装自动关闭）
- [x] Agent 多槽队列（`Queue` 单槽 → 8 槽 FIFO，卡片显示条数与首条）
- [x] 会话恢复（会话 id 持久化到 `~/.local/state/aos/agent-session`，桥重启后校验并恢复）
- [x] 底栏版本号改为读 `/usr/lib/aos-release`（升级/回滚后即时反映）
- [x] UI 冒烟脚本 `build/smoke-ui.sh`（HMP 注入快捷键 + 截图 AE 比对，9 个面板 9/9 通过）
- [x] 自动更新改为「只暂存不重启」：drop-in `50-aos-stage-only.conf` 把 `bootc upgrade --apply` 改为 `bootc upgrade`，
  避免 8h 定时器在工作时段直接重启桌面（灰度 VM 18:40 的自动重启即此原因）
- [!] M10 真机项（LocalSend 互传 / 门户登录 / Tailscale 登录）：无真机，保留阻塞标记
  - 替代验证（VM B）：`aos-share status` → firewalld running、53317/tcp+udp closed、localsend 未安装（默认关闭）；
    `aos-tailscale status` → installed / daemon running；`firewall-cmd --list-all` → public 默认区无开放服务

**M15 验收记录（2026-11-20，灰度 VM B / 0.1-20261120 + LUKS 全新安装）**

- 仓库侧：`podman build` 产出 `aos-local`（0.1.0-local）与 `aos-local`（0.1.1）两个派生镜像并推送 `127.0.0.1:5000`，
  VM 内 `registries.conf.d` 加 `10.0.2.2:5000` 的 `insecure = true`（QEMU 用户态网络把 `10.0.2.2` 映射到宿主 loopback）
- `bootc switch` → `/usr/lib/aos-release` 变为 `AOS_VERSION=0.1.0-local`；`aos-update check` 报告「可更新 是」
- `aos-update upgrade` → `Version: 0.1.1`、`Digest sha256:4998d870…`、提示「重启后生效」；重启后 `AOS_VERSION=0.1.1`，`bootc status` booted 版本 0.1.1
- `aos-update rollback` → 「切换回上一个部署」；重启后 `AOS_VERSION=0.1.0-local`，`bootc status` 显示 `rollback: version 0.1.1`
- 证据：`build/output/update-02-rollback-cmd.png`、`build/output/update-03-rollback-verified.png`
- 默认 LUKS：TUI 安装器（整盘安装）Encryption 行默认 `LUKS passphrase · passphrase not set`，切到并存安装显示 `Off — alongside install`，
  截图 `build/output/luks-default-tui.png`；GUI 安装器新增加密行与解锁口令输入（Slint + `Options` 接线，release 构建通过，整盘 GUI 实装未重跑）
- 队列：`aos-agent-chat` `Queue` 改 `VecDeque`（上限 8），卡片 `N 条排队 · 首条`，空闲后逐条派发；新增 4 个队列单测
- 会话恢复：VM 内 `POST /session` 建会话 → 写 `~/.local/state/aos/agent-session` → 重启 `aos-agent-chat` →
  journal 出现「已恢复上次会话 session=ses_e06422315ffeyEDQ14kgvgNK1Y」，截图 `build/output/session-restore.png`
- 底栏：新 `aos-hud --region status` 读镜像标记，VM 底栏显示 `AOS 0.1.0-local`
- UI 冒烟：`build/smoke-ui.sh` 对 menu / launcher / control / clipboard / workspace / theme / glance / capture / files
  逐项开合比对（弹出差异 > 8000 px、关闭回到基线），9/9 通过；截图 `build/output/smoke/`
- 构建检查：164 上 `cargo fmt` / `clippy -D warnings` / `test`（agent-chat 11 项、hud 4 项）全绿；安装器 TUI/GUI `cargo check` + release 构建通过

---

## M16 副驾设置项：模型入口 / 权限策略 / 观察 / 预算 `[x]`

> 设计：`compositor/spec.md` §31；细化任务：`compositor/tasks.md` §M14。
> 真机 <device-host>（AOS 1.1 + usroverlay）热部署验证。

- [x] 协议：`Request/Event::CopilotSettings { observe, permissions, budget }` 取代
      `SetCopilotObserve` / `CopilotObserve`；新增 `Request::ShowAgentModel`；补 roundtrip 单测
- [x] 合成器：缓存三项设置并在 `Subscribe` 补发；`ShowAgentModel` 带 `AOS_CONSOLE_TAB=2`
      拉起工作台（已打开时重启一次），直接停在「模型连接」页
- [x] 面板：新增 `settings.rs` 读写 `~/.config/aos/copilot.json`（0600、临时文件改名原子写、
      非法值回落），设置区含模型行、观察开关、权限三选一、预算 −/+；点击即改内存 → 落盘 → 广播；
      启动连上合成器后主动推一次本地设置，并忽略推送前的回环值，避免缓存旧默认值覆盖文件
- [x] 引擎桥：`ask` 弹卡、`read-only` 只读白名单（read/list/glob/grep/webfetch/websearch/todoread）
      自动允许、`deny` 全部自动拒绝；预算按日账本 `~/.local/state/aos/copilot-spend.json` 累计
      （引擎按美元上报 ×7.2 近似汇率），跨天清零，到额拒绝新任务并在副驾卡提示
- [x] 164：`aos-ipc` 28 项、`aos-agent-chat` 14 项测试通过；`cargo check`（comp / panel / chat / console）
      无新增告警
- [x] 真机验证：默认上报 `副驾设置 observe=false permissions=ask budget=2.0`；预置文件后重启面板
      上报 `observe=true permissions=read-only budget=5.0`；chat 日志
      `副驾设置已更新 observe=true permissions=deny budget=5.0`；账本写 999 元后发任务被拒
      （`今日预算已用完，拒绝新任务 spent=999.0 limit=5.0`）；`ShowAgentModel` 拉起的 console
      环境含 `AOS_CONSOLE_TAB=2`
- [!] 面板按钮点击回归：受 HiDPI 半画已知问题（面板只在左上区域渲染）影响无法点按，
      当前用 IPC 注入与预置配置验证；修复后补点击路径截图

---

## 已知风险 / 待确认

- 主题界面每个部分的功能细节：待用户确认（M3 UI 落地前）
- 安装器 LUKS + 双系统：需要多次虚拟机/真机验证
- 硬件广度（NVIDIA/ARM/Mac）：首个版本不做
- XWayland 与自研合成器的焦点/剪贴板兼容性需要实测
- 50 语言/更多输入法：首个版本只做中英
- 副驾每日预算用 `引擎美元花费 × 7.2` 近似折算人民币，只用于上限提醒，不参与真实结算

## 变更记录

- 2026-11-28：修复 HiDPI 下「整个桌面比例不对 / 只画左上角」（spec §32 / tasks §M15）。先量后改：`grim` 截图 2560×1600 里只有 0..1279×0..799 有内容，1280×800 恰为输出**逻辑**尺寸，而底栏高 76px、顶栏高 88px 都是逻辑值的 2 倍，说明元素按 2 倍绘制、离屏目标却只有逻辑尺寸。根因在截图回读链：`AosState::output_rect()` 返回 `Logical`，`backend/drm.rs` 却把它塞进 `Size<Physical>` 交给 `render::render_offscreen`，纹理只有 1280×800；`screencopy::service` 再按物理 2560×1600 回读，越界部分即纯黑。改动：新增 `render::physical_size()`（逻辑 × 输出缩放，附单测），截屏分支按 `output_scale()` 换算；`screencopy::service` 在帧缓冲小于请求区域时直接 `failed()`，不再静默产出黑图。合成主路径未动：Smithay `DrmCompositor` 用 `OutputModeSource::Auto` 取物理 mode 与 scale=2，元素几何本就正确。真机复验：修复后截屏非黑包围盒 0..2559×0..1599，顶栏 86px、底栏自 y=1524 起、右侧副驾面板 1760..2528（30vw）与设计稿一致（`build/output/after.png`；修复前 `build/output/before.png`）。

- 2026-11-28：M16 副驾设置项落地（spec §31 / tasks §M14）。面板设置区四项——模型入口、权限策略（每次询问 / 只读自动 / 全部拒绝）、观察开关、每日预算——点击即写 `~/.config/aos/copilot.json`（0600）并广播 `CopilotSettings`；`aos-agent-chat` 按策略自动放行只读工具或全拒，预算按日账本累计到额拒单；模型行经 `ShowAgentModel` 打开工作台模型页。协议收敛：移除 `SetCopilotObserve` / `CopilotObserve`。164 单测 `aos-ipc` 28 项 / `aos-agent-chat` 14 项通过；真机 <device-host> 热部署验证设置上报、策略下发、预算拒单与模型页参数，测试后恢复默认配置。面板点击回归待 HiDPI 半画修复。

- 2026-11-21：AOS 1.1 打包完成。版本号统一为 `1.1`（VERSION / Containerfile / os-release / 安装器默认 imgref / 安装介质文件名）；镜像 `127.0.0.1:5000/aos/os:1.1` 已构建推送（`AOS_VERSION=1.1`）；安装介质 `aos-1.1-installer.img`（10.48 GiB，sha256 `6509c8a0…02ce36`）与 `aos-1.1-installer.img.xz`（3.66 GiB，sha256 `77774ea3…64f0308`）已生成；Windows 写盘器重建为 1.1（`aos-writer.exe`，sha256 `f16121e0…54c52`）；`release.sh` 推送补 `--tls-verify=false`。安装文档与官网下载页同步到 1.1。

- 2026-11-21：修复切回英文后拼音预编辑残留：`aos-capsule` 收到普通按键时清空预编辑（fcitx 退出组合时未必补发空串），避免「ni hao」卡在输入框里挡住输入和发送。截图 `build/output/capsule-ime-en.png`、`capsule-ime-cn.png`。

- 2026-11-21：定位「句点 `_.` 打不进去」：默认输入法是拼音，`.` 被当作中文标点/候选提交吃掉（实测 VNC 真键盘路径：拼音态输入 `ab.` 得到「阿宝」，句点消失；终端里 `ab.` 变成中文并把后续命令打乱）。把 AOS 默认输入法组改为 `keyboard-us`（英文优先），`Ctrl+Space` 切拼音；`os/rootfs/usr/share/aos/fcitx5/profile` 同步修改，VM 内已停 `aos-ime` 写入 profile 再启动验证：默认英文下 `ab.` 完整输入，`Ctrl+Space` 后拼音候选正常。

- 2026-11-21：底栏右端移除语音占位按钮（`◉` 只是未接入的占位，点按只提示"未接入"，容易误解），现在右端只保留模型标签与发送键；输入框仍为整屏宽，`＋` 在左端外侧。截图 `build/output/capsule-wide.png`。

- 2026-11-21：底部输入栏改为整屏宽度：层表面左右同时锚定、宽度交给合成器拉伸，`＋`、模型标签、语音、发送全部移到独立输入框**外面**（左一右三），输入框吃掉中间全部剩余宽度（1024 屏下 740px、另有 128px 模型标签）。底栏高度 56px，内部输入框 36px 独立描边，焦点时整格变信号色；长文本/光标/IME 逻辑沿用。`clippy -D warnings`（shell-kit + capsule）通过，灰度 VM 热部署验证输入与发送（截图 `build/output/capsule-wide.png`、`capsule-typing.png`、`capsule-send.png`）。

- 2026-11-21：底部胶囊重新设计为固定分区输入条：`＋ / 文本输入区 / 模型标签 / 语音 / 发送` 五段宽度固定，输入区吸收剩余空间，打字时整行不再左右跳动；输入区改为自绘文本模型（光标下标、方向键/Home/End/Delete、Ctrl+Backspace 删词、Ctrl+←/→ 跳词），长文本按光标位置向左滚动而不是从尾部裁切。`aos-shell-kit` 新增 `zwp_text_input_v3` 客户端：焦点进入时 `enable` 并上报光标矩形，`preedit_string` / `commit_string` 成帧后以 `ShellEvent::Preedit/Commit` 交给组件，中文拼音可以组合与上屏；组件失焦自动 `disable`。发送后胶囊显示 3 秒回执（「已交给副驾 · 面板已打开」），空输入回车给出提示。`clippy -D warnings` 与全量测试通过；灰度 VM 验证英文输入、长文本滚动、中文组合与上屏、发送排队（截图 `build/output/capsule-typing.png`、`capsule-ime.png`、`capsule-long.png`、`capsule-send.png`）。

- 2026-11-21：底部输入胶囊成型：回车提交后先 `ShowAgentPanel`（幂等，不重复开关）再发 `AgentPrompt`；`＋` 打开文件抽屉，麦克风明确提示「语音输入尚未接入」，模型帽读 `~/.config/aos/opencode-engine.json` 显示当前模型；焦点时尾部闪烁光标，提示语缩短避免裁切。布局上文件架与胶囊合并为同一行（`shelf_height()` = 胶囊高度、`shelf_bottom()` 对齐），窗口可用区止于工具条顶部；文件架只避让左侧悬浮观测条。灰度 VM 验证：输入 task → 面板显示任务、忙时自动排队（截图 `build/output/capsule-typing.png`、`capsule-send.png`、`capsule-files.png`）。
- 2026-11-21：主桌面取消主副区切分（`workspace.rs`）：所有平铺窗口独占输出可用区、按聚焦顺序叠放，移除 `Split` / `Super+J`；需要并排时用浮动窗口（`Super+T`），Copilot 面板作为浮动层悬于其上。`fmt` / `clippy -D warnings` / `aos-comp` 27 项测试通过，灰度 VM 热部署验证：Chromium 与终端均整屏叠放（截图 `build/output/layout-fullscreen.png`）。
- 2026-11-21：发现可复现的终端字符丢失：命令输出的首字符不显示（`printf abc` 只显示 `bc`），且 Enter 后输入的首字符偶尔被吞（`ls /usr` 变成 ` s /usr`），但 `history` 记录的命令文本完整，怀疑合成器键盘事件或 foot 重绘，待专项排查。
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
- 2026-11-18：M10 镜像与收尾：`localhost/aos-os-dev:m10`（`5d9098f24727`）构建成功并通过 `verify-image.sh`（qrencode / tailscale / wayvnc / flatpak、`tailscaled` 启用、三个新脚本无缺失、二进制含 M10 符号）；补 `flatpak` 进包清单；`Containerfile` 增 `MISE_URL`、`build-image.sh` 增 `BUILD_ARGS` 以便 CDN 限速时走本地源；修复 `aos-share status` 非 root 误报（改读 zone XML 永久配置）。M10 剩余真机项：LocalSend 互传、门户登录、真实 Tailscale 登录。
- 2026-11-18：M11 第一批（Web Apps / PWA）：新增 `aos-webapp`（`--app` 窗口 + `.desktop` 生成，19 个预置含 Microsoft 365），菜单 INSTALL 组加 `WEB APPS` / `M365`；镜像 `m11`（`de4ed7a3d30d`）校验通过，VM 实测启动器打开 M365 无地址栏窗口；顺带修复启动器只显示前 8 条、第 9 条起不可选的问题（滑动窗口 + 真实条数）。
- 2026-11-18：M3 主题系统完成：6 套内置主题、`aos-theme` 选择器、明暗变体与壁纸/终端配色联动、重启保持；镜像 `localhost/aos-os-dev:m3` 校验通过。
- 2026-11-18：M4 XWayland 完成：Smithay 原生 `XWayland` + `X11Wm`，X11 窗口并入平铺与焦点；修复 map 接受与 `wl_surface` 关联的死锁；镜像内置 `-shm -glamor off` 包装。镜像 `localhost/aos-os:m4`（`7a572d568b0`）`verify-image.sh` 退出 0（`/usr/local/bin/Xwayland`、`xterm`、`xclip` 均存在），日志 `build/output/m4-image-verify.log`；灰度 VM 用 `mpv --gpu-context=x11` 验证窗口平铺与键盘焦点。剪贴板实测随 RC1 干净安装复验。
- 2026-11-18：M13 视觉修订完成：新增默认主题 `tokyo-night` 与语义色 `success/warning/accent-alt`，三栏按屏幕比例切分（29.4% / 41.2% / 29.4%），文件管理器移入中栏下半区，新增 38px 底栏，顶栏扁平化，去掉角标/网格/扫描线；合成器 layer-shell 支持 margin 并按主边累计独占区。164 上 fmt/clippy/test 全通过，灰度 VM 热部署截图 `build/output/m13-desktop.png`、`m13-desktop-copilot.png`。
- 2026-11-20：M14 OpenCode 深度融合（Engine Bridge；spec §30 / tasks M13）：内置 `opencode 1.19.6`（npm `opencode-linux-x64`，tarball sha256 锁定），`fetch-opencode.sh` + `Containerfile` 打包到 `/usr/libexec/aos/vendor/opencode`，`aos-opencode.service` 常驻 `127.0.0.1:4096`；`aos-agent-chat` 重写为 HTTP+SSE 桥（`engine/settings/bridge/main`），新增步骤/授权/用量/队列/轨迹/模型等 IPC 事件并缓存补发；新增 `aos-agent-console` 工作台（输出 / 执行过程 / 模型连接三页，`Super+Shift+A` 或面板「查看日志」打开）；面板接入真实步骤、授权卡、排队、计时与 USAGE，顶栏回退文案跟随真实状态。164 上 fmt/clippy/test 全绿，引擎协议冒烟（session → prompt → delta → idle）通过；灰度 VM 实测引擎 active、工作台三页、模型「测试连接」、`say hi → Hi` 流式往返、执行过程 done/120 tok。遗留：授权允许/拒绝、暂停/接管、队列入队待真实工具任务复核；测试 VM 需 `-cpu host`（Bun 要求 SSE4.2），截图 `build/output/m13-vm-*.png`。
- 2026-11-20：M14 灰度补验（授权 / 暂停 / 队列）：VM 内 `permission.asked` → 面板「允许本次」→ chat 记录 `权限回复已提交 response=once` 后任务继续；「暂停」→ 顶栏 `已暂停`、任务卡 `已暂停当前任务`，「我来」→ `你接管`，IPC `handback` → `空闲`；忙碌时第二条提示词显示排队卡，空闲后自动派发（`提示词已下发 len=6`）。同时修复面板顶栏把所有非空闲状态都显示成「工作中」的问题（改为按 `copilot-mode` 显示 `执行中/待授权/已暂停/你接管` 等），并为 `IpcClient` 增加 `is_closed()`，chat / panel 在合成器重启后自动重连；新增 `client_detects_server_shutdown` 与面板状态单测，164 上 fmt/clippy/test 全绿。拒绝路径由单测覆盖，本地模型未稳定复现第二次工具授权。
- 2026-11-20：工作台模型页补齐键盘输入：`Tab` / `Shift+Tab` / `↑↓` 切换字段、可打印字符直接写入、退格删除、回车等于「测试连接」（不重启引擎），字段点击即聚焦并用信号色描边；补 `step_focus` 焦点循环单测，`clippy -D warnings` 通过，VM 实测输入本地模型地址后提示「local/Bonsai-2-27B 可用」。
- 2026-11-20：全新安装的 ISO 系统上逐项验收桌面功能（命令菜单、速览、Quake 终端、文件抽屉、剪贴板、主题、副驾面板、锁屏、终端、平铺等 12 项，截图见 `build/output/feature-*.png`）。发现 `Super+Shift+A` 打不开工作台：`keybindings.rs` 的 Shift 分支提前 `return`，`0x61` 的 `AgentConsole` 分支永远不可达，按键穿透到终端。修复为在 Shift 分支内直接匹配 `a`，删除死代码，补 `super_a_toggles_panel_and_shift_a_opens_console` 单测，并在灰度 VM 热部署 `comp-m14` 复验工作台可正常打开（`feature-09-agent-console-fixed.png`）。
- 2026-11-20：补修遗留问题并重出 ISO。① 全新安装首次在终端输入时，fcitx5 弹出「Enable Cloudpinyin」询问框并吞掉首个按键：镜像预置 `/usr/share/aos/fcitx5/conf/cloudpinyin.conf`（`EnableCloudPinyin=False`），`aos-ime init` 改为复制 `$DEFAULT_DIR/conf/*.conf`，`verify-image.sh` 增加校验（容器内实测生效）。② 工作台快捷键修复随镜像重出：镜像 `0.1-20261120` 重建并推送，ISO 重新生成 `build/output/release/iso/aos-0.1-install.iso`（4.4G，SHA256 `adcee194…cd5f11`）。另复核：Quake 终端实际是顶部 45% 下拉带（深色壁纸下易误判为整窗）；终端 `AOS-OK` 首字符异常在灰度 VM 复测未复现，判定为偶发重绘残影，暂不单独立项。
- 2026-11-21：排查「桌面突然重启」：非崩溃。`bootc-fetch-apply-updates.service`（timer 8h±2h）以 `bootc upgrade --apply` 自动升级并重启，18:40 把 0.1.0-local 升级到 0.1.1 后重启，停在 tuigreet 登录界面。已加 `/etc/systemd/system/bootc-fetch-apply-updates.service.d/50-aos-stage-only.conf`，改为只暂存不重启。
- 2026-11-20：M15 发布前验收①：本地 bootc registry 灰度验证升级/回滚全链路（`switch 0.1.0-local` → `upgrade 0.1.1` → 重启生效 → `rollback` → 重启回到 0.1.0-local），`bootc status` 与 `/usr/lib/aos-release` 双向一致；底栏版本号改为运行时读镜像标记。②：TUI/GUI 安装器默认 LUKS（整盘安装），并存安装自动关闭加密。③：`aos-agent-chat` 队列由单槽改 8 槽 FIFO，会话 id 落盘并在桥重启后自动恢复（journal 实证「已恢复上次会话」）。④：新增 `build/smoke-ui.sh`，9 个面板开合自动比对 9/9 通过。⑤：M10 真机项因无硬件保持阻塞。
- 2026-11-20：产出首个 M14 安装 ISO 并完成 LUKS 实装验收：`build-image.sh`（rootless podman）构建 `127.0.0.1:5000/aos/os:0.1-20261120` 并推送本地 registry，`build-iso.sh`（rootful）经 `bootc-image-builder` 生成 `build/output/release/iso/aos-0.1-install.iso`（4.4G，可引导 ISO 9660）。另用 `AUTOMATED=1 LUKS=…` 生成加密 ISO，在全新 24G 磁盘上无人值守安装：自动创建 LUKS + LVM、安装完成重启后输入口令解锁、以 `aos` 登录进入桌面与首启向导；截图 `build/output/iso-luks-install.png`、`iso-luks-unlock.png`、`iso-luks-desktop.png`。
- 2026-11-27：修复高 DPI 屏「字体与鼠标小到看不见」。根因两条：① 合成器所有输出恒定 `Scale::Integer(1)`，2560×1600 面板上逻辑像素等于物理像素，13px 字号只有 1/2 视觉尺寸；② 合成器从不绘制光标（`cursor_image` 回调为空、渲染元素里没有 cursor），纯 layer-shell 桌面又没有客户端 `set_cursor`，等于完全看不到指针。改动：新增 `aos-comp::scale`（按面板毫米尺寸算 DPI 选 1/2/3 整数档，支持 `AOS_SCALE` 环境变量与 `~/.config/aos/display.conf`、`/etc/aos/display.conf` 的 `scale = auto|1|2|3`，并由 `min(宽/1024, 高/640)` 兜底防止逻辑分辨率过小）；`OutputEntry::size()` 改为 `物理 ÷ 缩放`，渲染元素原点统一换算成物理坐标、尺寸交给渲染器按 scale 放大；新增 `aos-comp::cursor` 用多边形现场栅格化 24 逻辑像素白箭头黑描边，优先渲染客户端 `set_cursor` 位图，缺失时回退内置箭头；指针相对位移按 `delta ÷ scale` 换算保持手感一致。Shell 侧 `aos-shell-kit` 与 `aos-lock` 先探测 wl_output 缩放，再用 `ScaleFactorChanged` 事件把缩放交给 Slint，并按 `set_buffer_scale` 放大 wl_shm 缓冲。验证：`build-shell.sh` 20 个二进制构建通过；Xvfb 2560×1600 + winit 嵌套后端 `AOS_SCALE=2` 截图（`/tmp/win.png`、`/tmp/bar2x.png`、`/tmp/center2x.png`）确认逻辑分辨率 640×400、顶栏文字清晰放大一倍、箭头光标可见。

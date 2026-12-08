# AOS 交互层 Shell 模块架构

版本：0.4
状态：C0–C4 已实现（真机多输出与 DRM 出图待 VM 验收）
范围：完整 Shell 模块全景 + 分期落地，C0 为第一个可运行里程碑

---

## 1. 设计前提

已定决策（不在此重开）：

- 地基 Fedora 44 + bootc，滚动 nightly 快照
- 自研 Wayland 合成器，Smithay 0.7（Rust）
- Shell UI 用 Slint 1.18，进程内渲染，不用 Quickshell
- Agent 核心 Rust，工具 Python，跑在 podman 沙箱
- 目标 x86_64 通用 PC/笔记本，不做移动端

本架构的核心选择：**Shell 的每个功能模块是独立进程，且都是合成器的标准 Wayland 客户端**。
不发明像素传输协议，不把 Shell 塞进合成器进程。

## 2. 进程拓扑

```
                    ┌──────────────────────────────┐
                    │  aos-comp（合成器，唯一特权） │
                    │  Wayland display / 合成 / 输入 │
                    └───────────┬──────────────────┘
                                │ Wayland 协议
      ┌───────────┬─────────────┼──────────────┬──────────────┐
      │           │             │              │              │
┌─────▼────┐ ┌────▼─────┐ ┌─────▼─────┐ ┌──────▼─────┐ ┌──────▼──────┐
│aos-shell-│ │aos-      │ │aos-notifyd│ │aos-lock    │ │aos-agent-   │
│bar       │ │launcher  │ │           │ │            │ │panel        │
│layer:top │ │layer:    │ │layer:     │ │session-    │ │layer:overlay│
│          │ │overlay   │ │overlay    │ │lock        │ │             │
└────┬─────┘ └────┬─────┘ └─────┬─────┘ └──────┬─────┘ └──────┬──────┘
     │            │             │              │              │
     └────────────┴──────┬──────┴──────────────┴──────────────┘
                         │ aos-ipc（Unix socket, NDJSON）
                    ┌────▼─────────────────────────┐
                    │ 状态权威：aos-comp            │
                    │ 工作区 / 焦点 / 输出 / 快捷键   │
                    └──────────────────────────────┘

外部应用 ──xdg-shell──▶ aos-comp
通知来源 ──D-Bus org.freedesktop.Notifications──▶ aos-notifyd
```

三条通信通道，职责不重叠：

| 通道 | 用途 | 谁用 |
|---|---|---|
| Wayland 协议 | 像素、输入、surface 生命周期 | 所有 Shell 进程 + 外部应用 |
| `aos-ipc` | 语义控制（切工作区、开启动器、查询焦点） | Shell 进程之间 |
| D-Bus | 系统集成（通知、电源、会话锁请求） | notifyd、lock、外部程序 |

## 3. 进程职责

| 进程 | 二进制 | 层 / 角色 | 职责 | 阶段 |
|---|---|---|---|---|
| 合成器 | `aos-comp` | Wayland server | 输出、合成、输入路由、工作区、快捷键、IPC 权威 | C0 |
| 顶栏 | `aos-shell-bar` | layer `top`，独占 40px | 时钟、工作区指示、窗口标题、系统状态、托盘 | C0 |
| 启动器 | `aos-launcher` | layer `overlay` | 应用搜索、启动、最近使用 | C2 |
| 通知 | `aos-notifyd` | layer `overlay` | D-Bus 通知接收、弹窗、通知中心 | C2 |
| 锁屏 | `aos-lock` | `ext-session-lock-v1` | 锁屏、解锁、会话保护 | C3 |
| Agent 面板 | `aos-agent-panel` | layer `overlay` | 对话、任务状态、工具调用展示 | C3 |
| HUD | `aos-hud` | layer `top`（左侧双列 + 底栏） | eDEX-UI 复刻：SYSTEM / NETWORK / FILESYSTEM + Dvorak 屏幕键盘 | C4 |

共享库（非进程）：

| 库 | 作用 |
|---|---|
| `aos-shell-kit` | 把「一个 Slint 组件」变成「一个 layer-shell 客户端」的全部管线 |
| `aos-ipc` | 协议类型 + 服务端/客户端，无 Smithay / Slint 依赖 |

## 4. 仓库结构

```
compositor/
├── Cargo.toml                    workspace
├── rust-toolchain.toml
├── spec.md  tasks.md
└── crates/
    ├── aos-ipc/                  库：协议 + socket
    ├── aos-shell-kit/            库：Slint ↔ layer-shell 桥 + 主题
    ├── aos-comp/                 进程：合成器
    │   └── src/{main,state,handlers,input,render,workspace,keybindings,ipc_bridge,backend/}
    ├── aos-shell-bar/            进程：顶栏
    ├── aos-launcher/             进程：启动器
    ├── aos-notifyd/              进程：通知
    ├── aos-lock/                 进程：锁屏
    └── aos-agent-panel/          进程：Agent 面板
```

依赖方向：`aos-comp → aos-ipc`；`aos-shell-* / aos-launcher / aos-notifyd / aos-lock / aos-agent-panel → aos-shell-kit → aos-ipc`。
任何 Shell 进程**不得**依赖 Smithay，任何合成器代码**不得**依赖 Slint。

## 5. `aos-shell-kit`：多进程 Shell 的关键

### 5.1 问题

Slint 只有 winit / Qt / linuxkms 后端，不能直接输出到自定义 Wayland surface。
但我们不需要 Slint 的后端——只需要它的**软件渲染器**输出像素，再由本库把像素写进
`wl_shm` buffer 并 attach 到 layer surface。

### 5.2 契约

```rust
pub trait ShellApp {
    type Ui: slint::ComponentHandle;

    fn build_ui() -> Self::Ui;
    fn namespace() -> &'static str;                  // 如 "aos-bar"
    fn layer() -> Layer;                             // Background/Bottom/Top/Overlay
    fn anchor() -> Anchor;
    fn exclusive_zone() -> i32;                      // bar 高度；overlay 用 -1(ignore) 或 0
    fn keyboard_interactivity() -> KeyboardInteractivity;
    fn initial_size(&self) -> (u32, u32);            // overlay 需要显式尺寸
    fn on_event(&mut self, ui: &Self::Ui, event: ShellEvent);
}

pub enum ShellEvent {
    Configure { width: u32, height: u32 },
    Pointer { x: f64, y: f64, kind: PointerKind },
    Key { keysym: u32, state: KeyState },
    Ipc(ipc::Event),
    Hide,
}

pub fn run<T: ShellApp + 'static>(app: T) -> Result<(), ShellError>;
```

`run` 内部完成（全部是真实 Wayland 客户端操作）：

1. 连接 `$WAYLAND_DISPLAY`，取 `wl_compositor` / `wl_shm` / `zwlr_layer_shell_v1` / `wl_seat` / `wl_output`
2. `create_surface` → `get_layer_surface(namespace)`
3. `set_anchor` / `set_size` / `set_exclusive_zone` / `set_keyboard_interactivity`，`commit`
4. 等 `configure` → `ack_configure` → 按宽高创建 shm 双缓冲（`memfd_create` + `mmap`）
5. 建立 Slint `MinimalSoftwareWindow`（`RepaintBufferType::ReusedBuffer`），`set_size`
6. 事件循环：`calloop` + `calloop-wayland-source` 驱动 Wayland 事件，Slint 定时器用
   `slint::platform::update_timers_and_animations()` 在每轮循环调用
7. 需要重绘时：`window.draw_if_needed(|r| r.render(pixels, stride))` → `attach` → `damage_buffer` → `commit`
8. 输入事件转 `slint::platform::WindowEvent` 投递给 UI，同时回调 `on_event`
9. 连接 `aos-ipc`，把事件转成 `ShellEvent::Ipc`

### 5.3 依赖

```toml
slint = { version = "1.18", default-features = false, features = ["std", "renderer-software"] }
wayland-client = "0.31"
wayland-protocols-wlr = { version = "0.3", features = ["client"] }
calloop = "0.14"
calloop-wayland-source = "0.4"
memmap2 = "0.9"
rustix = { version = "1", features = ["fs", "mm"] }
serde_json = "1"
```

版本以与 Smithay 0.7 共存的解析结果为准（wayland-client 0.31 与 wayland-server 0.31 同代）。

## 6. `aos-comp` 合成器

### 6.1 模块划分

| 文件 | 内容 |
|---|---|
| `main.rs` | 初始化、事件循环、后端选择 |
| `state.rs` | `AosState`：Compositor/XdgShell/WlrLayerShell/Shm/Seat/Output/DataDevice/SessionLock 状态 |
| `handlers.rs` | 所有 `*Handler` 实现与 `delegate_*!` |
| `input.rs` | 键盘/指针路由、焦点栈、快捷键前置处理 |
| `render.rs` | 层顺序合成、damage、frame callback |
| `workspace.rs` | 工作区模型（窗口归属、切换） |
| `keybindings.rs` | Super 组合键表 |
| `ipc_bridge.rs` | `aos-ipc` 接入 |
| `backend/winit.rs` / `backend/drm.rs` | 嵌套后端 / 裸机后端 |

### 6.2 层叠顺序（自下而上）

```
1. background 层（壁纸，后续）
2. 当前工作区的 xdg toplevel
3. layer bottom
4. layer top      ← aos-shell-bar
5. layer overlay  ← launcher / notifyd / agent-panel
6. session lock   ← 存在时独占，屏蔽以下所有内容
7. 光标
```

### 6.3 支持的 Wayland 协议

| 协议 | 用途 | 阶段 |
|---|---|---|
| `wl_compositor` / `wl_subcompositor` | 基础 | C0 |
| `wl_shm` | 客户端软件缓冲 | C0 |
| `xdg_shell` | 应用窗口 | C0 |
| `wl_seat` / `wl_output` / `wl_data_device` | 输入、输出、剪贴板 | C0 |
| `zwlr_layer_shell_v1` | Shell 各进程的 surface | C0 |
| `ext_session_lock_v1` | 锁屏 | C3 |
| `xdg_output` / `wp_fractional_scale` | 输出信息、缩放 | C1 |
| `zwlr_screencopy_v1` 或 `ext_image_copy_capture_v1` | 截图 | C3 |
| `xwayland` | 兼容 X11 应用 | P1 |

Smithay 0.7 已内置：`wayland::shell::wlr_layer::{WlrLayerShellHandler, WlrLayerShellState}`、
`wayland::session_lock::{SessionLockHandler, SessionLockManagerState}`，直接 delegate 即可。

### 6.4 输入与焦点

焦点唯一来源是合成器，Shell 进程不自行协商焦点。

规则（优先级从高到低）：

1. 会话锁存在 → 焦点锁定给 lock surface，其余输入丢弃
2. 存在 `keyboard_interactivity = Exclusive` 的 layer surface（launcher、agent 面板）
   → 焦点给该 surface
3. `Layout::focused` 的 xdg toplevel
4. 无焦点

快捷键在焦点路由**之前**处理，由 `keybindings.rs` 拦截，键位与语义对齐 Omarchy：

| 组合 | 动作 |
|---|---|
| Super+Return | 启动终端（`AOS_TERMINAL`，默认 `foot`） |
| Super+Space | IPC 广播 `ToggleLauncher` |
| Super+W | 关闭焦点窗口 |
| Super+T | 切换浮动 / 平铺 |
| Super+F | 切换全屏 |
| Super+1..9、0 | 切工作区 1..10 |
| Super+Shift+1..9、0 | 把焦点窗口移到工作区 |
| Super+Tab / Super+Shift+Tab | 下一个 / 上一个工作区 |
| Alt+Tab / Alt+Shift+Tab | 循环切换窗口 |
| Super+Left / Right | 聚焦左 / 右窗口 |
| Super+Shift+Left / Right | 与左 / 右窗口交换位置 |
| Super+Ctrl+L | 锁屏（C3 接 `aos-lock`） |
| Super+Shift+D | 切换明暗主题 |
| Super+A | 打开 / 关闭 Agent 面板 |
| Ctrl+Alt+Delete | 关闭当前工作区全部窗口 |

### 6.5 布局

10 个工作区。主桌面不做分屏：每个平铺窗口独占整屏，按聚焦顺序叠放（最近聚焦在最上），
窗口之间用 Super+Tab / Alt+Tab 或点击切换；需要并排查看时把窗口设为浮动（Super+T）。
全屏窗口独占可用区域。布局结果（尺寸与 `Activated` / `Fullscreen` 状态）
写入每个 toplevel 的 `xdg_toplevel.configure`；浮动窗口不强制尺寸。
点击窗口即聚焦并抬升到同工作区栈顶。

多输出（C4）：输出按登记顺序从左到右摆放，窗口归属创建时指针所在的输出，
每个输出在自己的可用区域内平铺；layer surface 跟随 `get_layer_surface` 时指定的输出，
未指定则归主输出。工作区索引全局共享，切工作区时所有输出一起切换，
过渡为 220ms ease-out 的横向滑动（旧工作区滑出、新工作区滑入）。

## 7. `aos-ipc` 协议

线路：Unix socket `$XDG_RUNTIME_DIR/aos/ipc.sock`，NDJSON，一行一个对象，字段 `type` 区分。

```rust
#[serde(tag = "type")]
pub enum Event {                                   // 合成器 → 所有 Shell 进程
    WorkspaceChanged { index: usize, count: usize },
    SurfaceFocused { id: u32, title: String, app_id: String },
    SurfaceClosed { id: u32 },
    SurfaceList { items: Vec<SurfaceInfo> },
    OutputResized { width: i32, height: i32, scale: f64 },
    LauncherToggled { visible: bool },
    SessionLocked,
    AgentStatus { state: String, detail: String },
}

#[serde(tag = "type")]
pub enum Request {                                 // Shell 进程 → 合成器
    SwitchWorkspace { index: usize },
    FocusSurface { id: u32 },
    CloseSurface { id: u32 },
    ToggleLauncher,
    Launch { command: Vec<String> },
    Lock,
    AgentPrompt { text: String },
    Subscribe { name: String },
}
```

C0 只实现：`WorkspaceChanged`、`SurfaceFocused`、`OutputResized`、`SwitchWorkspace`、
`CloseSurface`、`Subscribe`。其余类型先定义不实现，避免双向协议返工。

## 8. 各进程功能定义

### 8.1 `aos-shell-bar`（C0）

- layer `top`，anchor 上/左/右，`exclusive_zone = 40`
- 左：`//AOS` 标识 + 工作区 01..10 方框（当前项反色填充）
- 中：焦点窗口标题（`SurfaceFocused` 更新，前缀 `::`）
- 右：`VOL / NET / BAT` 状态占位 + `[ HH:MM ]` 时钟
- 点击工作区方框 → IPC `SwitchWorkspace`
- 视觉参照 eDEX-UI 2.2.2 tron-disrupted：`#0d1015` 底、`#a8ced0` 前景、`#394648` 1px 面板描边、
  Fira Mono 等宽、无发光/无角标。色板与面板组件（`PanelFrame` / `PanelHeader`）
  集中在 `aos-shell-kit/ui/theme.slint`，Rust 侧只用 `aos-shell-kit::theme` 的尺寸与背景色常量

### 8.2 `aos-launcher`（C2）

- layer `overlay`，anchor 全部，`keyboard_interactivity = Exclusive`，显示时全屏半透明遮罩
- 输入框 + 应用列表；数据源：扫描 `.desktop` 文件（`/usr/share/applications`、`~/.local/share/applications`）
- 回车 → IPC `Launch`
- Esc 或失焦 → 隐藏并释放键盘（`set_keyboard_interactivity(None)` + commit）

### 8.3 `aos-notifyd`（C2）

- 独立进程，实现 D-Bus `org.freedesktop.Notifications`（`zbus`）
- 收到通知 → 弹出 layer `overlay` 卡片（右上，栈式排列，超时消失）
- 通知历史存内存 + `$XDG_STATE_HOME/aos/notifications.json`
- `Notify` 返回的 `id` 用于 `CloseNotification`
- 不实现 D-Bus 的 action 图标时降级为纯文本

### 8.4 `aos-lock`（C3）

- 使用 `ext-session-lock-v1`：先 `lock`，拿到 `lock_surface` 后逐输出绘制
- 解锁：通过 `dlopen("libpam.so.0")` 调用 PAM（`login` 服务），构建期不依赖 libpam 头文件
- 锁定时合成器必须停止向锁屏以下内容发送输入与 frame callback

### 8.5 `aos-agent-panel`（C3）

- layer `overlay`，右侧滑出面板，`keyboard_interactivity = Exclusive`
- 与 `aos-agentd`（Agent 核心进程，独立规格）通过 IPC `AgentPrompt` / `AgentStatus` 交互
- 本进程**不**直接调用 LLM，不直接执行工具，只做展示与输入
- 用量区块只读 `<state>/agents/usage.json`（agentd 产出），5 秒轮询，不新增 IPC
- 入口：`Super+A`（合成器 spawn，再次按下关闭）

### 8.6 截图与剪贴板（C3）

- 合成器实现 `zwlr_screencopy_v1` 服务端（版本 1，仅 `wl_shm` 回读）
- 每帧渲染结束后把像素写入客户端 `wl_buffer`，发送 `ready`
- 剪贴板：`SelectionHandler` 捕获 `wl_data_device` 文本选择，保留最近 50 条到
  `$XDG_STATE_HOME/aos/clipboard.json`

### 8.7 多输出、主题与性能（C4）

- **输出布局**：`OutputEntry` 记录虚拟桌面坐标，`add_output`/`remove_output` 后按顺序
  从左到右重排；输出消失时把该输出的窗口与 layer surface 迁回主输出并重新 configure。
  指针相对移动按虚拟桌面总范围约束。
- **主题**：主题包是 `theme.toml`（`name` / `mono` / `font-size` / `padding` / `wallpaper`
  加 `[dark]`、`[light]`、`[terminal]` 三段），系统目录 `/usr/share/aos/themes` 与
  `~/.config/aos/themes` 同名覆盖，内置 6 套（tron / nord / gruvbox / dracula /
  solarized / catppuccin）编译进 `aos-ipc`。合成器启动时读
  `~/.config/aos/theme`（缺失回退 tron），`Request::ApplyTheme { name }` 应用并持久化；
  `Super+Shift+D` 切换明暗，`Super+Shift+T` 拉起 `aos-theme picker` 选择器。
  广播的 `Event::ThemeChanged { theme }` 携带完整的 `ActiveTheme`（当前变体配色、字体、
  壁纸路径），各 Shell 进程用 `aos_shell_kit::apply_theme!` 一次性写入
  `ui.global::<Theme>()`，不在 Rust 侧复制颜色。终端配色由合成器写入
  `~/.config/foot/foot.ini` 的 `[colors-dark]` / `[colors-light]`，输入法候选窗继续由
  `aos-ime theme` 跟随明暗。壁纸支持图片路径，合成器解码为 `MemoryRenderBuffer`
  铺在最底层；未配置时使用当前变体的 `bg` 纯色。
- **任务切换器**：实现 `ext-foreign-toplevel-list-v1`（`wlr-foreign-toplevel-management`
  的标准化继任者），窗口创建/标题变化/关闭时同步 `title` 与 `app_id`。
- **damage**：winit 后端用 `OutputDamageTracker` 只提交变化区域（winit 不暴露缓冲年龄，
  按双缓冲取 age=2）；DRM 后端沿用 `DrmCompositor` 自带的 damage 跟踪与部分提交。
  有截图请求时强制整帧渲染，因为回读依赖 framebuffer 的完整内容。
- **Slint GL 渲染评估**：`aos-shell-kit` 当前用 Slint 软件渲染器把像素写进 `wl_shm`，
  5 个 Shell 进程合计 CPU 开销主要来自整窗重绘（顶栏 40px 高，单帧约 1280×40）。
  切到 Slint GL 需要把 EGLImage/`wl_buffer` 与自有 EGL 上下文打通，收益不足以抵消
  多进程各自持有 GL 上下文的复杂度（内存、驱动兼容性），C4 决定**继续用软件渲染**；
  后续若出现 4K 全屏动画掉帧，再单独评估 `FemtoVG` + `wl_drm` 路径。

### 8.8 `aos-agentd` v0（M7 后端，headless）

- 定位：智能体资讯守护进程，无 UI、不接 IPC；产出 `<state>/agents/<id>/knowledge.jsonl`
  与 `<state>/agents/field.json`，供后续左栏星座 / 知识流读取
- 配置：`$XDG_CONFIG_HOME/aos/agents.json`（回退 `~/.config/aos/agents.json`）优先；
  用户配置不存在时读镜像内置 `/etc/aos/agents.json`；两者都没有才生成示例。
  支持 `--config` / `--state-dir` / `--once`
- 结构：`poll_seconds` + `agents[]`（`id/name/role/personality{interest,trust,rhythm,risk}/topics[]/sources[]`）；
  source 为 `file|http`，各带 0..1 的 `trust`
- 摄入：file 直读；http 调 `curl -fsSL --max-time 20`（不引入 HTTP 依赖）；
  解析顺序 JSON Feed → RSS/Atom → 纯文本；HTML 去标签、压缩空白、摘要截断 280 字
- 人格化：`relevance` 取话题命中率（标题权重 1.0、摘要 0.6）；
  相关性门槛 `0.50 - 0.35*interest - 0.10*risk`；来源信任门槛 `0.25 + 0.45*trust - 0.25*risk`；
  低于门槛进隔离，不计入知识库
- 去重与冲突：链接优先、其次规范化标题；同键同摘要为重复，不同摘要记冲突
- 轮询：单轮间隔 `poll_seconds * (1.6 - rhythm)`，因子限幅 0.5..1.5；`--once` 只跑一轮后退出
- 快照：`field.json` 原子替换（`updated_at` + 每智能体 `state/knowledge/quarantined/conflicts/last_item/last_fetch`）
- 部署：user 单元 `aos-agentd.service`（`PartOf=aos-shell.target`，失败 5s 重启，不依赖合成器）；
  镜像内置 `/etc/aos/agents.json` 与 `/etc/aos/agents/notes.txt` 示例；
  `build/build-shell.sh` 与 `os/Containerfile` 负责打包到 `/usr/libexec/aos` 并软链 `/usr/bin`
- 未做：IPC `AgentStatus` 上报、左栏接入

### 8.9 M7 Agent 用量、懒安装与 Quake 控制台（首批）

- **数据流**：首启向导写 `$XDG_CONFIG_HOME/aos/welcome.json`（`agent` 字段）→ `aos-agentd`
  启动及每 60 秒探测本地 Agent CLI，原子写 `<state>/agents/usage.json` → 面板只读展示。
  不引入新 IPC，文件即快照，面板 5 秒轮询一次。
- **安装探测**：按 PATH 查找 `opencode`；未安装时在 `note` 里给出
  `aos-agentd --install opencode`，面板 USAGE 区块显示 `MISSING`。AOS 只集成 OpenCode
  一个 Agent：开源、可审计，本地保留完整会话用量。
- **用量来源**（只读本机数据，不访问网络）：
  - 首选 SQLite：先执行 `opencode debug paths db` 取数据库路径（失败时在
    `~/.local/share/opencode` 深度 2 内找 `*.db|*.sqlite|*.sqlite3`），用 `sqlite3`
    读 `session_message`（`type='assistant'`，会话键 `session_id`）或旧库 `message`
    （会话键 `sessionID`）的 `data` JSON，累加 `tokens.input/output/reasoning/cache`
    与 `cost`；会话数为 `COUNT(DISTINCT 会话键)`，最近活动取数据库 mtime。
  - 回退旧版 JSON：`~/.local/share/opencode/storage` 下的 `*.json` / `*.jsonl`，
    按 mtime 取最近 600 个文件、单文件上限 32MB，逐条累加同样的 token 与 cost。
  - 账号：存在 `~/.local/share/opencode/auth.json` 时显示 `LOCAL AUTH`。
- **降级原则**：OpenCode 没有统一的额度接口，QUOTA / RESET 统一写 `N/A`，不猜测；
  数据库或日志格式变化只影响用量字段，不影响资讯摄入。镜像需带 `sqlite` 包。
- **懒安装**：`aos-agentd --install opencode`，优先 `npm install -g`，失败回退
  `npm install -g --prefix ~/.local`；缺 npm 但存在 mise 时先 `mise use -g node@lts`；
  两者都没有时提示离线需联网。安装不在开机流程里自动发生。
- **Quake 控制台**：`Super+~` / `Super+Shift+~` 由合成器拦截，spawn
  `AOS_QUAKE_TERMINAL`（默认 `foot --app-id=aos-quake`）并把下一个 toplevel 标记为 quake：
  浮动、置顶、按输出可用区整宽、45% 高度（220..560px 限幅）。再次按键杀死子进程即关闭；
  合成器 `reap_children` 负责回收。
- **风险**：OpenCode 的本地数据库/日志格式属于内部实现，升级可能改变字段；解析器全部按
  「找不到就降级」编写，后续按真实样例补充。

### 8.10 M7 崩溃诊断与 Skills 仓库（第二批）

- **崩溃诊断 `aos-crash`**：
  - `list` 调 `coredumpctl list --no-pager --no-legend`。列顺序是
    `TIME PID UID GID SIG COREFILE EXE [SIZE]`，TIME 含空格、systemd 259 起末尾多一列
    core 大小；解析时先定位 `present/missing/none/journal/external/truncated`，再按偏移取
    pid/uid/gid/sig/exe，尾部多余列忽略。
  - `diagnose [PID|序号] [--ai]` 取最新或指定崩溃，收集 `coredumpctl info`、`rpm -qf`、
    内核版本与最近安装包，生成 `~/.local/state/aos/crash/crash-<时间>-<pid>.md`，并原子写
    `latest.json`（供面板显示 `CRASH` 行）。
  - 信号解释覆盖 SIGSEGV / SIGBUS / SIGABRT / SIGKILL / SIGTERM / SIGILL / SIGFPE，
    每条给出面向用户的下一步。`--ai` 读首启选择的 Agent，仅调用 `opencode run <prompt>`，
    报告作为提示词参数传入；未安装或未选择时只在报告里写提示，不阻塞本地诊断。
- **技能仓库 `aos-skills`**：
  - 技能是带 YAML frontmatter（`name` / `description`）的目录，内容为 `SKILL.md` + `assets/`。
  - 内置仓库 `skills/` 随镜像复制到 `/usr/share/aos/skills`，用户安装目录
    `~/.local/share/aos/skills`；`list` 同名时用户版本优先，避免重复。
  - `install <name> [--opencode]` 复制到用户目录；存在 `~/.config/opencode` 或显式
    `--opencode` 时软链到 `~/.config/opencode/skills/<name>`（OpenCode 全局技能目录）。
  - `new <app|plugin|theme> <name>` 生成 SKILL.md 与 `assets/` 骨架；`doctor` 检查目录，
    包括 OpenCode 技能目录状态。
  - 首批技能：`aos-app`（普通应用与 Slint Shell 组件）、`aos-plugin`（layer surface +
    IPC + systemd 单元）、`aos-theme`（Theme 色板、明暗与持久化）。
- **面板与菜单**：USAGE 区块追加 `CRASH` 行（信号 · 可执行文件名）；`menu.toml` 的 TRIGGER
  组加入 `CRASH REPORT`（`aos-crash diagnose --ai`）与 `SKILLS`（`aos-skills list`）。
- **风险**：coredump 需 systemd-coredump 正常存储，否则 `list` 为空；技能只按 OpenCode
  的全局目录约定安装，其他 Agent 不做适配。

### 8.11 M7 真实对话与用量（第三、四批）

- **对话链路**：面板 `Request::AgentPrompt` → 合成器广播 `Event::AgentPrompt` →
  `aos-agent-chat` 订阅执行 → `Request::AgentReply` → 合成器广播 `Event::AgentReply` →
  面板追加 `::` 消息。状态用 `AgentStatus`（`BUSY` / `READY` / `ERROR`）驱动顶部状态条。
- **对话后端**：`aos-agent-chat` 是独立 user 服务，挂在 `aos-shell.target` 下。
  - Agent 选择：`~/.config/aos/welcome.json` 的 `agent`；只识别 `opencode`，未选择或未安装时
    回退到 PATH 中的 `opencode`。
  - 调用参数：`opencode run <prompt>`；工作目录为 HOME。
  - 单条处理：CLI 在独立线程执行，主循环 150ms 轮询；处理中再来提示词立即回
    `:: 上一条仍在处理`，不排队。非 0 退出、空输出、启动失败都转为可读错误。
  - 限制：当前每次调用都是无上下文的单轮；多轮对话与服务重启恢复留待后续。
- **用量与额度**：
  - 用量由 agentd 从 OpenCode SQLite / 旧版 JSON 汇总（见 8.9），面板 TOKENS 行显示
    `token 数 · 会话数 · $花费`，花费来自会话记录里的 `cost`。
  - 额度：OpenCode 没有统一的额度接口，QUOTA / RESET 恒为 `N/A`；不再维护
    `quota.json`，也不读取任何 OAuth token 或发起额度网络请求。
  - 隐私：对话内容只交给本机 OpenCode CLI，AOS 不落盘对话正文。
- **风险**：OpenCode CLI 参数或输出格式变化会影响对话；解析失败只影响用量展示。

### 8.12 M7 资讯流接入左栏（第五批）

- **快照**：`aos-agentd` 原子写 `<state>/agents/field.json`。每个智能体包含
  `id / name / role / state / knowledge / quarantined / conflicts / last_item /
  last_fetch / interest / trust / rhythm / risk / recent`。`recent` 为最近 5 条
  已接受知识（`title / source / relevance / accepted_at` 等）；重启后 `last_item`
  从知识库最近条目回填，避免界面短暂空白。
- **左栏消费**：`aos-hud --region left` 每 2 秒读一次快照，`updated_at` 变化才重绘。
  - 星座：`state` 映射 active=运行 / idle=等待 / risk=风险 / dormant=休眠；
    星点半径随知识量增大，位置使用设计稿的四个槽位，超出时循环错位。
  - 知识流：右上角显示 `<已接受> IN · <隔离> Q`；底部显示全智能体最新条目的
    标题与 `来源 · 智能体 · 相关性`。
  - 详情浮层：四轴雷达使用真实性格；`CORPUS` 环为知识量 / 40，`RELEV.` 环为
    最近条目相关性；当前任务显示 `last_item`。
- **降级**：快照缺失、为空或 JSON 损坏时保留 UI 内置的演示星座，不影响
  系统监控、网络与时钟；未知字段忽略，旧快照没有性格字段时使用中性值 0.5。
- **风险**：快照格式属于 AOS 内部约定，agentd 与 hud 需同步升级；本设计不新增
  IPC，文件轮询的延迟上限为 2 秒。

## 9. 启动与生命周期

```
greetd → aos-session
           └─ dbus-run-session -- systemctl --user start aos-shell.target
                                   ├─ aos-comp.service   (Type=notify，发 READY=1)
                                   ├─ aos-shell-bar.service   (After=aos-comp)
                                   └─ aos-notifyd.service     (After=aos-comp)
```

- `aos-comp` 创建 Wayland socket 后发 `READY=1`，其余 unit `After=` 它
- `aos-launcher` / `aos-lock` / `aos-agent-panel` 按需由合成器 spawn（`Launch`）
- 合成器退出 → `aos-shell.target` 全部退出，greetd 回到登录界面

C0 阶段不接 systemd，用 `aos-session` 脚本顺序启动并在合成器退出时清理子进程；
C1 完成 systemd user unit 化。`os/` 目录本阶段不改。

## 10. 里程碑

| 阶段 | 内容 | 验收 |
|---|---|---|
| C0 | 合成器 winit 嵌套 + layer-shell + bar + IPC 骨架 | 嵌套窗口里显示 bar，能跑一个 xdg 客户端 |
| C1 | DRM/udev 裸机后端 + systemd user units + 会话切换 | 164 的 VM 上裸机启动，greetd 登录进 AOS |
| C2 | 启动器 + 通知中心 | Super+Space 唤起启动器并启动应用；`notify-send` 能弹窗 |
| C3 | 锁屏 + Agent 面板 + 截图 | Super+L 锁屏，解锁回到原会话 |
| C4 | 工作区动画、多显示器、主题切换、无障碍 | 双屏可用，切换工作区有动画 |

## 11. 验证

编译全部在 164（`<builder-user>@<builder-host>`）：

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
cd ~/aos/compositor
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo build --workspace
```

C0 冒烟：

```bash
WAYLAND_DISPLAY=wayland-5 ./target/debug/aos-comp &
WAYLAND_DISPLAY=wayland-5 ./target/debug/aos-shell-bar &
WAYLAND_DISPLAY=wayland-5 weston-terminal     # 任意 xdg 客户端
```

通过标准：bar 出现在窗口顶部且不遮挡应用；应用窗口居中；键盘可输入；bar 时钟刷新；
关闭应用合成器不崩溃。

## 12. 风险

| 风险 | 处置 |
|---|---|
| `calloop-wayland-source` 与 wayland-client 0.31 版本不匹配 | 先只依赖 `wayland-client` 的手动 `prepare_read/poll`，不引入该 crate |
| Slint 软件渲染在 4K 全屏偏慢 | bar 只占 40px 高，overlay 按需；C4 评估 GL 直连 |
| layer-shell 客户端收不到键盘 | 检查 `keyboard_interactivity` 与 `set_keyboard_interactivity` 后必须 commit |
| 多进程启动顺序竞争 | C0 用脚本 sleep + 重试连接；C1 用 systemd `After` + `READY=1` |
| 164 内存紧张（llama-server 占用） | `cargo build -j 8`，不重启/不停止 llama-server |
| Smithay 0.7 API 与旧文档不符 | 一律以 `/tmp/smithay-ref`（v0.7.0 tag）源码为准 |

## 13. 待批准决策

1. **多进程 + layer-shell** 作为 Shell 模块组织方式（而不是单进程内模块）
2. `aos-shell-kit` 自建 Wayland 客户端桥，Slint 只用软件渲染器
3. 焦点与工作区状态唯一权威在 `aos-comp`，其余进程只读 IPC
4. 锁屏用 `ext-session-lock-v1`，不用 layer-shell 遮挡模拟
5. C0 不接 systemd、不改 `os/`，合成器与 bar 用脚本启动
6. 通知用 `zbus` 直接实现 `org.freedesktop.Notifications`，不依赖 dunst 之类外部守护

## 14. C1 详细设计（已实现）

### 14.1 范围

交付：

- 裸机 DRM 后端（udev + libseat + GBM + EGL），可在真实 TTY 上出图
- 多输出：每个已连接 CRTC 独立渲染同一工作区内容
- `wl_output` / `xdg_output` / `wp_fractional_scale_v1` 全局可用
- systemd user 会话：`aos-shell.target` 拉起 `aos-comp` 与 `aos-shell-bar`
- `aos-session` 从 sway 切换到 AOS 会话，保留 sway 回退

不在范围：跨输出窗口布局、输出热插拔后的工作区迁移（C4）、Xwayland、锁屏。

### 14.2 后端选择

`main.rs` 不再硬编码 winit，改为：

```rust
enum BackendKind { Winit, Drm }

// 优先级：--backend 参数 > 环境
// 默认：WAYLAND_DISPLAY 非空 → Winit，否则 Drm
fn select_backend() -> BackendKind
```

- `backend::winit::run(display, socket, state)`：把现有 C0 主循环整体搬入，逻辑不变，用于嵌套回归
- `backend::drm::run(display, socket, state)`：C1 新增
- socket 名：winit 继续 `wayland-5`；DRM 固定 `wayland-1`（units 里同步写死，避免每次启动名不同）

### 14.3 全局状态改造（`state.rs` / `handlers.rs`）

新增字段：

```rust
pub output_manager_state: OutputManagerState,      // wl_output + xdg_output
pub fractional_scale_state: FractionalScaleManagerState,
pub outputs: Vec<OutputEntry>,                     // 多输出登记
```

```rust
pub struct OutputEntry {
    pub output: Output,
    pub name: String,
    pub scale: f64,        // C1 恒为 1.0
}
```

- `AosState::add_output(&mut self, dh, output, scale)`：`output.create_global::<Self>(dh)`，push，广播 `OutputResized`
- `AosState::remove_output(&mut self, dh, &Output)`：`output.leave` 全部 surface，移出列表
- `output_size` 语义收敛为「主输出逻辑尺寸」：DRM 取第一个成功初始化的输出，winit 取窗口尺寸。渲染、`usable_area`、命中测试继续只读它（跨输出布局 C4）
- `handlers.rs`：`impl OutputHandler for AosState {}` + `delegate_output!`
- `handlers.rs`：`impl FractionalScaleHandler`，`new_fractional_scale` 记入 `configured_scales`；`commit` 中对已登记 surface 调 `FractionalScaleState::set_preferred_scale(1.0)`。C1 不做实际分数缩放渲染

### 14.4 `backend/drm.rs`

结构：

```rust
pub struct DrmBackend {
    session: LibSeatSession,
    gbm: GbmDevice<SessionFd>,
    device: DrmDevice,
    renderer: GlesRenderer,
    outputs: HashMap<crtc::Handle, DrmOutput>,
}

struct DrmOutput {
    output: Output,
    compositor: DrmCompositor<
        GbmAllocator<SessionFd>,
        GbmFramebufferExporter<SessionFd>,
        (),
        SessionFd,
    >,
}
```

初始化顺序（依据 Smithay 0.7.0 源码，路径 `backend/drm`、`backend/udev.rs`、`backend/session/libseat.rs`）：

1. `LibSeatSession::new() -> (session, notifier)`；`notifier` 插入 calloop，处理 `SeatEvent::{Enable,Disable}`
2. `UdevBackend::new(session.seat())`；`UdevEvent::Added/Removed` 插入 calloop
3. 对 `UdevBackend::device_list()` 中每个路径：`session.open(path, OFlags::RDWR|O_NONBLOCK)` → `DrmDeviceFd::new(fd, true)` → `DrmDevice::new(fd, true)`，`DrmDeviceNotifier` 插入 calloop
4. `GbmDevice::new(device.device_fd().clone())`
5. `EGLDisplay::new(gbm.clone())` → `EGLContext::new_with_config(..., Api::GLES2)` → `unsafe { GlesRenderer::new(context) }`
6. 遍历设备 CRTC：跳过已占用，取第一个 `connected` connector，选首选 mode；`device.create_surface(crtc, mode, &[connector])`
7. `Output::new(name, PhysicalProperties { size, subpixel, make, model })`；`set_preferred(mode)`；`change_current_state(Some(mode), None, Some(1.0), None)`；`state.add_output(...)`
8. `DrmCompositor::new(OutputModeSource::Auto(output.clone()), surface, None, GbmAllocator::new(gbm.clone(), RENDERING|SCANOUT), GbmFramebufferExporter::new(gbm.clone(), Some(drm_node)), [Argb8888, Xrgb8888], renderer.dmabuf_formats(), device.cursor_size(), Some(gbm.clone()))`

渲染（每轮循环）：

1. `display.dispatch_clients` / `flush_clients`
2. `render::collect_elements(&state, &mut renderer)` 只收集一次，元素坐标保持逻辑坐标
3. 逐 `DrmOutput`：
   - `compositor.render_frame(&mut renderer, &elements, BACKGROUND, FrameFlags::DEFAULT)`
   - `Ok(_)` → `queue_frame(())` → `commit_frame()`
   - `Err(RenderFrameErrorType::NoDamage)` → 跳过
   - 其他错误 → `warn!` + `reset_buffer_ages()`，下一帧重试
4. `send_frame_callbacks`

输入：`libinput::Libinput::new_with_udev(LibinputSessionInterface::from(session.clone()))` → `LibinputInputBackend` 插入 calloop；事件映射复用 `input.rs`，新增 `input::on_pointer_axis`（`PointerAxisEvent::amount` + `axis`）。

会话暂停/恢复：`Disable` → `device.pause()` + 清空 outputs 的 compositor；`Enable` → `device.activate(true)` + 重建 surface 与 compositor。

热插拔：`UdevEvent::Added` 若是新 `dev_t` 则走初始化；`Removed` 则 `remove_output` 并丢弃设备。无连接输出只 `warn!`，进程保持运行。

### 14.5 依赖调整

`compositor/Cargo.toml`（workspace）：

```toml
smithay = { version = "0.7", default-features = false, features = [
    "backend_winit", "backend_drm", "backend_gbm", "backend_egl",
    "backend_libinput", "backend_udev", "backend_session_libseat",
    "desktop", "renderer_gl", "wayland_frontend",
] }
sd-notify = "0.4"
```

`aos-comp` 依赖 `sd-notify`；DRM 路径在创建完 socket 与首次渲染后调用
`sd_notify::notify(false, &[NotifyState::Ready])`，失败仅 `debug!`（winit 下无 `NOTIFY_SOCKET`）。

164 构建环境（Ubuntu 22.04）需安装：

```
sudo apt install -y libudev-dev libseat-dev libgbm-dev libegl-dev \
  libdrm-dev libinput-dev libxkbcommon-dev pkg-config
```

### 14.6 systemd user units

新增 `os/rootfs/usr/lib/systemd/user/`：

| 文件 | 关键内容 |
|---|---|
| `aos-comp.service` | `Type=notify`、`ExecStart=/usr/libexec/aos/aos-comp --backend drm`、`Restart=on-failure`、`Environment=WAYLAND_DISPLAY=wayland-1` |
| `aos-shell-bar.service` | `After=aos-comp.service`、`Requires=aos-comp.service`、`ExecStart=/usr/libexec/aos/aos-shell-bar`、`Environment=WAYLAND_DISPLAY=wayland-1` |
| `aos-shell.target` | `Wants=aos-comp.service aos-shell-bar.service`、`After=aos-comp.service aos-shell-bar.service` |

`aos-comp` 退出 → target 内其余 unit 随之停止（`PartOf=aos-shell.target`）。

### 14.7 `aos-session`

```bash
if [ -x /usr/libexec/aos/aos-comp ]; then
    exec dbus-run-session -- systemctl --user --wait start aos-shell.target
fi
exec dbus-run-session -- sway --config /etc/sway/config
```

`--wait` 保证合成器退出后 greetd 回到登录界面。保留 sway 分支作为回退。

### 14.8 验证

1. 164：`cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo build --workspace`、`cargo test -p aos-ipc`
2. winit 回归：164 上 Xvfb `:99` + `WAYLAND_DISPLAY=wayland-5` 跑 comp / bar / weston-terminal，标准同 C0
3. units：拷到 164 临时目录后 `systemd-analyze verify --user` 无 error
4. DRM 运行验证：164 无外接显示器且无 logind 图形会话，只验证「启动 → 无连接输出告警 → 不崩溃退出」；真实出图验证留到 qcow2 里程碑
5. 验收：无连接输出时日志出现 `未发现已连接输出`，进程持续运行；winit 路径行为与 C0 一致

### 14.9 风险

| 风险 | 处置 |
|---|---|
| `DrmCompositor` / `RenderFrameResult` API 与文档不符 | 一律以 `/tmp/smithay07`（0.7.0 源码）签名实现，先编译再谈运行 |
| libseat 需要真实 logind 会话，164 无法端到端 | 只做编译与失败路径验证，出图验证进 VM |
| `Type=notify` 在无 `NOTIFY_SOCKET` 时报错 | `sd_notify` 返回值忽略，只 `debug!` |
| 多输出同时渲染导致同一 surface 多次 frame callback | `send_frame_callbacks` 仍每帧一次，按 surface 去重 |
| 主输出尺寸变化影响布局 | 每个输出各自记录虚拟桌面位置与尺寸，窗口按所属输出重新布局 |
| 锁屏客户端崩溃后会话无人接管 | 保持锁定并清掉失效 surface，500ms 后重新拉起 `aos-lock` |

## 15. 主题与交互：eDEX-UI + Omarchy（已落地）

决策：**桌面主题全部按 eDEX-UI 实现，保留自研顶栏；操作语义按 Omarchy。**
不引入 Electron 运行时，不复用 eDEX-UI 源码（GPL-3.0），只复刻视觉语言与键位语义。

- 主题：`aos-shell-kit/ui/theme.slint` 为唯一色板与面板组件来源，复刻 eDEX-UI
  tron-disrupted 2.2.2 的视觉语言：`#0d1015` 底、`#a8ced0` 前景、`#576c6e` 次级、
  `#394648` 1px 面板描边、Fira Mono、无发光与角标；并提供派生的浅色色板
  （`Theme.dark = false`）。顶栏工作区是无缝分段格子，启动器 / 通知 / Agent 面板 / 锁屏统一使用
  面板标题条与细线分隔。
  `aos-shell-bar/ui/bar.slint` 通过相对路径引用，launcher / notifyd / agent-panel 同样引用。
  Rust 侧只保留 `aos-shell-kit::theme` 的尺寸与背景色常量，避免双重定义；
  明暗切换由合成器统一广播，见 §8.7。
- 交互：`keybindings.rs` 定义 Omarchy 键位，`workspace.rs` 提供 10 工作区、
  横向/纵向平铺、浮动、全屏、移窗与交换，`input.rs` 负责焦点、点击抬升、Super+滚轮切工作区。
- 终端命令：`AOS_TERMINAL` 环境变量覆盖，默认 `foot`（与 `os/packages/desktop.list` 一致）。
- 验证：164 Xvfb 上已验证横向/纵向分屏、全屏、工作区切换、移窗、浮动、关闭窗口；
  主题在顶栏、启动器、通知、Agent 面板、锁屏上分别截图核对明暗两套。
  已知问题：全屏 layer overlay 的透明像素会被按不透明处理（通知层会遮住桌面），
  属既有合成器 alpha 混合问题，待后续单独修复。

## 16. eDEX-UI 2.2 复刻：tron-disrupted + Dvorak（已落地）

目标：按 eDEX-UI 2.2 + 实验主题 `tron-disrupted` + 社区 Dvorak 屏幕键盘复刻整屏。

- 布局：左侧 340px 双列（SYSTEM 180 + NETWORK 160）、右侧主终端（foot）、底栏 1280×230
  （FILESYSTEM 43% + 键盘 57%），均为 layer `top` 且设置 `exclusive_zone`；
  合成器按 `layer_insets` 收缩可用区，窗口只在中间平铺。
- 配色：单一前景 `#a8ced0` / 底与面板 `#0d1015` / 描边 `#394648` / 次级 `#576c6e`，
  直接采样自 eDEX-UI 2.2.2 tron-disrupted 截图。
- 数据：`/proc/stat`、`/proc/meminfo`、`/proc/net/dev`、`/proc/net/tcp`、
  `/proc/mounts` + `statvfs`，全部实时读取，无假数据。
- 键盘：Dvorak 五行（`keyboard.rs` 对应 `en-DVORAK.json`），Shift / Caps 状态机；
  点击 → IPC `TypeText` / `PressKey` → 合成器按 US keymap 映射 evdev 码注入焦点窗口。
- 合成器修复：`pointer.motion` 的第二个元组元素是 **surface 原点（全局坐标）**，
  此前误传局部坐标，客户端收到的坐标落在 surface 之外；另外每批指针事件后必须补发
  `pointer.frame()`，否则 sctk（wl_pointer ≥ 5）客户端不会派发任何指针事件。
- 顺序约束：底栏必须先映射，左右栏 configure 高度才包含底栏 insets；
  systemd 单元用 `Before=` / `After=` 保证。
- 嵌套后端（winit）在没有窗口管理器的 X11 环境（Xvfb + VNC）里拿不到输入焦点，
  键盘事件会全部落到根窗口；因此启动时和每次指针按下都直接调 `XSetInputFocus`，
  不能只依赖 winit 的 `focus_window`（它只给 WM 发 `_NET_ACTIVE_WINDOW`）。

## 17. 系统镜像交付链路（已落地）

目标：镜像里真的能进 AOS 桌面，而不是只有一套源码。

- 构建链：`build/build-shell.sh`（release 构建 7 个 Shell 二进制 → `build/shell/`）
  → `build/build-image.sh`（默认先调上一步，`SKIP_SHELL_BUILD=1` 可跳过）
  → `os/Containerfile` 复制到 `/usr/libexec/aos` 并在 `/usr/bin` 建软链。
- 包清单：补 `dbus-daemon`（`dbus-run-session` 由它提供，`dbus-tools` 不含该命令）。
- 会话链：`greetd` → `tuigreet --cmd /usr/libexec/aos/aos-session`（必须绝对路径）
  → `dbus-run-session -- systemctl --user --wait start aos-shell.target`。
- `aos-shell.target` 用 `BindsTo=aos-comp.service` 把合成器作为会话锚点：
  合成器退出后 target 停止，`--wait` 返回，greetd 回到登录界面。
- 首次启动：`aos-firstboot.service`（`ConditionPathExists` 只跑一次）创建演示用户
  `aos/aos` 并加入 wheel；正式发布应改为安装时注入密钥或首次配置向导。
- 构建上下文：`.dockerignore` 排除 `reference/`、`compositor/target/`；
  `sync-to-builder.sh` 也排除 `build/shell/`，避免同步时把产物删掉。
- 已验证：镜像内 7 个二进制可执行、`ldd` 无缺失库、systemd 单元 `verify` 通过、
  `greetd` 配置指向绝对路径、`dbus-run-session` 存在、首次启动单元已 enable。
- 未验证（环境限制）：`make-disk.sh` 需要 rootful podman；164 无 QEMU，
  真实启动出图留到有虚拟化的环境。
- 验证：164 Xvfb 1280×800 截图；点击 A 注入 `a`，BACK / SPACE / ENTER /
  Shift+`;` → `:` 均生效。

## 18. M2 系统控制中心（P0-2，已实施）

### 18.1 范围与决策

交付：顶栏状态区、`aos-control` 控制中心 overlay、系统控制 IPC、五个后端面板
（音频 / 网络 / 蓝牙 / 显示 / 电源）。发布范围只做 Omarchy 日常闭环所需的操作，
不做 PipeWire 图形化路由、防火墙、VPN。

已定决策（不再另起守护进程）：

1. **状态权威仍在 `aos-comp`**。新增 `system` 模块，在合成器内启动一个后台线程执行 CLI
   并维护 `SystemSnapshot`；主循环只做非阻塞收包与广播，绝不因 `nmcli` / `bluetoothctl`
   阻塞渲染。
2. **不新增外部 crate**，只用 `std::process::Command`；所有外部命令带 2s 超时保护
   （`run_timeout`：`try_wait` 轮询，超时 kill）。
3. **后端可缺失**：每个子系统带 `available` 标志。无音频设备 / 无背光 / 无电池 /
   无蓝牙适配器时，UI 显示 `N/A` 而不是报错或假数据。
4. `aos-control` 是**按需 overlay**（由合成器 spawn，Esc 退出），不是常驻进程。
5. 快捷键 `Super+E` 打开 / 关闭控制中心；顶栏状态区点击同样打开。

### 18.2 协议扩展（`aos-ipc/src/proto.rs`）

新增结构：

```rust
pub struct WifiNetwork { pub ssid: String, pub signal: u32, pub secure: bool, pub active: bool }
pub struct BluetoothDevice { pub address: String, pub name: String, pub paired: bool, pub connected: bool }
```

`Event` 新增：

```rust
AudioChanged { available: bool, volume: u32, muted: bool, mic_muted: bool },
NetworkChanged { available: bool, wifi_enabled: bool, ethernet: bool, ssid: String, signal: u32, ip: String },
BluetoothChanged { available: bool, powered: bool, adapter: String },
BatteryChanged { present: bool, percent: u32, charging: bool },
BrightnessChanged { available: bool, percent: u32 },
WifiList { items: Vec<WifiNetwork> },
BluetoothDevices { items: Vec<BluetoothDevice> },
SystemNotice { message: String },
```

`Request` 新增：

```rust
QuerySystem,
ToggleControlCenter,
SetVolume { percent: u32 },
ToggleMute,
ToggleMicMute,
SetBrightness { percent: u32 },
WifiSetEnabled { enabled: bool },
WifiScan,
WifiConnect { ssid: String, password: String },
WifiDisconnect,
BluetoothSetEnabled { enabled: bool },
BluetoothScan,
BluetoothToggleDevice { address: String },
SetPowerProfile { profile: String },
PowerAction { action: String },   // lock / logout / suspend / reboot / poweroff
```

`proto.rs` 增加往返单测（`system_messages_roundtrip`）。

### 18.3 合成器 `system` 模块（新增 `crates/aos-comp/src/system.rs`）

```rust
pub struct SystemSnapshot {
    pub audio_available: bool, pub volume: u32, pub muted: bool, pub mic_muted: bool,
    pub network_available: bool, pub wifi_enabled: bool, pub ethernet: bool,
    pub ssid: String, pub signal: u32, pub ip: String,
    pub bluetooth_available: bool, pub bluetooth_powered: bool, pub bluetooth_adapter: String,
    pub battery_present: bool, pub battery_percent: u32, pub battery_charging: bool,
    pub brightness_available: bool, pub brightness: u32,
    pub power_profile: String,
}
```

线程与集成：

- `SystemBridge { tx: Sender<Command>, rx: Receiver<Update>, snapshot: SystemSnapshot }`
  由 `SystemBridge::start()` 在 `AosState::new` 中创建；线程 `recv_timeout(3s)`，
  超时即刷新，收到命令先执行再刷新。
- `system::poll(state)` 在 `ipc_bridge::poll` 开头调用：非阻塞排空 `rx`，
  快照变化才广播对应事件，列表事件直接广播。
- `system::handle_request(state, request) -> bool` 处理 §18.2 中除
  `ToggleControlCenter` / `QuerySystem` 外的全部请求；`QuerySystem` 补发完整快照。
- `Subscribe` 回复追加 `system::broadcast_all`。
- `AosState` 新字段：`pub system: SystemBridge`、`pub control_center: Option<Child>`。

命令映射（全部在后台线程执行）：

| 能力 | 读取 | 写入 |
|---|---|---|
| 音量 | `wpctl get-volume @DEFAULT_AUDIO_SINK@` / `...SOURCE@` | `wpctl set-volume ... N%`、`wpctl set-mute ... toggle` |
| 网络 | `nmcli -t -f DEVICE,TYPE,STATE,CONNECTION device status`、`nmcli radio wifi`、`hostname -I` | `nmcli radio wifi on/off`、`nmcli device wifi connect <ssid> password <pw>`、`nmcli device disconnect <wifi-dev>` |
| Wi-Fi 列表 | `nmcli -t -f SSID,SIGNAL,SECURITY,ACTIVE device wifi list`（按 `\:` 反转义、去空、按 SSID 去重） | — |
| 蓝牙 | `bluetoothctl show`、`bluetoothctl devices` + `devices Connected` / `devices Paired` | `bluetoothctl power on/off`、`pair` → `connect`、`disconnect` |
| 电量 | `upower -e` 选 battery → `upower -i <path>` 解析 `percentage:` / `state:` | — |
| 亮度 | `brightnessctl -m` 过滤 `class == backlight`（无则 available=false） | `brightnessctl set N%` |
| 电源模式 | `powerprofilesctl get`（无命令则不可用） | `powerprofilesctl set <profile>` |
| 电源动作 | — | `loginctl terminate-user`、`systemctl suspend/reboot/poweroff`；锁屏走 `launch::spawn_lock` |

`run_timeout` 统一 2s；`bluetoothctl --timeout 6 scan on` 例外用 8s。
连接失败等错误写入 `Event::SystemNotice`（中文短句）。

### 18.4 `aos-control` overlay（新增 crate）

文件：`Cargo.toml`、`build.rs`、`src/main.rs`、`ui/control.slint`；依赖与 `aos-clipboard` 相同。
`ShellApp`：`namespace = "aos-control"`、`Layer::Overlay`、全屏 anchor、
`KeyboardInteractivity::Exclusive`、`exclusive_zone = -1`。

UI（1024×768 基准，面板 720×520 居中，eDEX 细线风格，复用 `Theme`）：

- 左侧 130px 页签：音频 / 网络 / 蓝牙 / 显示 / 电源；顶部 `AOS // CONTROL`。
- 音频：大号百分比、`−` / `+` 按钮（5% 步进）、静音与麦克风开关；不可用时整块显示 `N/A`。
- 网络：Wi-Fi 开关、当前连接（SSID / 信号 / IP）、扫描列表（点击连接，弹出密码输入
  `TextInput`）、断开按钮；以太网状态只读展示。
- 蓝牙：电源开关、扫描按钮、设备列表（已配对 / 已连接标记，点击配对或连接）。
- 显示：亮度进度条 + `−` / `+`、25/50/75/100 快捷预设；不可用时 `N/A`。
- 电源：电源模式三选一（可用时）、锁定 / 注销 / 挂起 / 重启 / 关机按钮，
  后者需二次点击确认（同一按钮 3s 内再点才执行）。
- 键盘：`Esc` 退出；`1..5` 切页签；滑动条用 `TouchArea.mouse-x` +
  `pointer-event` 实现拖动，点击轨道直接跳转。
- 所有操作只发 IPC 请求，不直接执行命令；状态只来自事件。

### 18.5 顶栏状态区

`bar.slint` 在时钟左侧新增状态区（点击回调 `open-control`）：

- `VOL 65` / `VOL --`（静音显示 `MUTE`）、`NET eth|wifi|off`、`BT on|off`（不可用隐藏）、
  `BAT 80` + 充电标记（无电池隐藏）、`AGT`（Agent 运行中显示）、`UPD` 占位（M4 后才会有事件）。
- `main.rs`：`on_open_control` → `Request::ToggleControlCenter`；处理
  `AudioChanged` / `NetworkChanged` / `BluetoothChanged` / `BatteryChanged` 更新属性。

### 18.6 快捷键与进程生命周期

- `keybindings.rs`：`Super+E` → `Action::ControlCenter`；`input.rs` →
  `launch::toggle_control_center(state)`。
- `launch.rs`：`AOS_CONTROL` 环境变量覆盖，默认 `aos-control`；与启动器相同的
  “存在即关闭、退出即回收”语义，`reap_children` 回收。
- `build/build-shell.sh`、`os/Containerfile` 的二进制列表加入 `aos-control`。

### 18.7 验证

1. 164 构建机：`cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、
   `cargo test -p aos-ipc`、`cargo build --workspace --release` 全绿。
2. 灰度部署：`aos-comp` / `aos-shell-bar` / `aos-control` 放 VM `/tmp`，
   `aos-comp` drop-in 增加 `AOS_CONTROL=/tmp/aos-control`，重启合成器与全部 Shell 客户端。
3. VNC 验收：
   - `Super+E` 与点击顶栏状态区都能打开控制中心，`1..5` 切页签，`Esc` 退出；
   - 网络页：关闭 / 开启 Wi-Fi 后 `nmcli radio wifi` 同步变化，顶栏 `NET` 跟随；
     以太网连接与 IP 显示正确；
   - 音频 / 显示 / 蓝牙 / 电池：在无对应硬件的 VM 上显示 `N/A` / 隐藏图标，
     不崩溃；后端命令返回后顶栏在 3s 内刷新；
   - 电源页：锁定按钮拉起 `aos-lock`；重启 / 关机只验证二次确认 UI（不实际执行）。
4. 更新 `ROADMAP.md` M2 勾选与验收记录，输出 M2 摘要。

### 18.8 风险

| 风险 | 处置 |
|---|---|
| `nmcli device wifi connect` 阻塞数十秒 | 在系统线程执行，主循环不等待 |
| VM 无音频设备 / 背光 / 电池 / 蓝牙适配器 | 统一 `available=false`，UI 显示 `N/A` 并记录硬件限制 |
| `bluetoothctl` 在服务未启动时挂起 | `run_timeout` 2s 强制 kill，扫描 8s |
| 密码输入抢键盘焦点 | overlay 已 `Exclusive`；密码框 `TextInput` 默认聚焦，Esc 关闭前清空 |
| 顶栏状态频繁重绘 | 仅快照变化时广播，顶栏按字段更新 |

## 19. M4 更新与安全默认值（P0-6 / P0-7，已实施）

### 19.1 范围与决策

交付：`aos-update`（bootc 升级 / 回滚 / 通道 / 固件）、系统更新检查定时器、
顶栏 `UPD` 徽标、`aos-security`（SSH 开关 / 定时免密 sudo / 防火墙状态）、
控制中心 SECURITY 页、镜像安全默认值。

已定决策：

1. **更新检查与桌面解耦**：`aos-update check` 需要 root 且访问镜像仓库，由 systemd
   定时器执行并把结论写到 `/var/lib/aos/update-status.json`；合成器只读缓存，
   用户会话不直接访问 registry，也不需要提权。
2. **不新增 crate 依赖**：两个 CLI 只用 `std::process::Command` 调 `bootc` /
   `fwupdmgr` / `systemctl` / `firewall-cmd`，序列化沿用 workspace 的 serde。
3. **安全默认值在镜像层**：`sshd` 默认不 enable；firewalld 的 public zone 不开放
   任何服务（默认拒绝入站）。SSH 只能由用户显式开启。
4. **SSH 开启即加固**：`aos-security ssh on` 写 `sshd_config.d/90-aos.conf`
   （禁密码、禁 root、仅公钥、`MaxAuthTries 3`、`MaxStartups 3:30:10`、
   `LoginGraceTime 20`），`sshd -t` 通过后才启用服务并放行防火墙。
5. **免密 sudo 有期限**：规则写到 `/etc/sudoers.d/90-aos-timed`（`visudo -cf` 校验），
   元数据写 `/etc/aos/sudo-grant.json`，用 `systemd-run --on-active=<时长>`
   到期执行 `aos-security sudo off`；`permanent` 不建定时器。
6. `aos-security` 需要 root 的子命令自动 `sudo` 重执行；标准输入不是终端时用
   `sudo -n`，桌面会话一键开启失败会立即返回“需要管理员权限”而不是挂起。

### 19.2 协议扩展

`Event` 新增：

```rust
UpdateStatus { available: bool, version: String, channel: String },
SecurityChanged { ssh_enabled: bool, firewall: bool, sudo_active: bool, sudo_until: String },
```

`Request` 新增：

```rust
QuerySecurity,
SetSsh { enabled: bool },
```

`Subscribe` 时 `broadcast_all` 追加更新与安全状态；`QuerySystem` 同样补齐。

### 19.3 `aos-update`

| 子命令 | 行为 |
|---|---|
| `status [--json]` | 合并 `bootc status --json`、通道文件与检查缓存；无需 root |
| `check [--json]` | `bootc upgrade --check`（120s 超时），写缓存（需 root） |
| `upgrade` | `bootc upgrade`，更新缓存并提示重启（需 root） |
| `rollback` | `bootc rollback`（需 root） |
| `channel [stable\|edge]` | 写 `/etc/aos/update-channel`；按当前镜像引用换 tag 后 `bootc switch`（需 root） |
| `firmware status\|update` | `fwupdmgr get-updates` / `fwupdmgr update -y`（update 需 root） |

输出结构 `UpdateStatus { channel, version, available, booted, staged,
staged_version, checked_at, error }`，兼容 bootc status 不同版本的字段布局
（`status.staged` 与 `status.booted.staged` 都会尝试）。

镜像集成：`os/packages/base.list` 增加 `firewalld`、`fwupd`；
`aos-update-check.timer` 开机 5 分钟后首次执行，之后每 24 小时一次。

### 19.4 `aos-security`

| 子命令 | 行为 |
|---|---|
| `status [--json]` | 汇总 SSH / 防火墙 / 免密 sudo；无需 root |
| `ssh on\|off\|status` | 开启（加固配置 + 启动 sshd + 防火墙放行）或关闭（停用 + 收回放行） |
| `sudo 15m\|1h\|1d\|permanent\|off\|status` | 授予 / 撤销定时免密 sudo |
| `firewall status` | 默认区域开放的服务与端口 |

状态结构 `SecurityStatus { ssh_enabled, ssh_config, firewall_available,
firewall_running, firewall_services, firewall_ports, sudo_active, sudo_permanent,
sudo_until, sudo_user }`。

### 19.5 合成器与 UI

- `system.rs` 新增 `UpdateInfo` / `SecuritySnapshot`；后台线程每 600s 执行
  `aos-update status --json`、每 15s 执行 `aos-security status --json`，
  变化时广播；命令缺失时静默保持上一次状态。
- `Request::SetSsh` 在系统线程执行 `aos-security ssh on|off`（20s 超时），
  结果写 `SystemNotice`，随后立即刷新安全状态。
- 顶栏：`update-available` 控制 `UPD` 徽标，文字为 `UPD <version>`。
- 控制中心新增第六页 `SECURITY`：SSH 大号状态 + `ENABLE / DISABLE SSH` 按钮、
  firewalld 运行状态、免密 sudo 到期时间；`1..6` 切页。

### 19.6 镜像默认值

- `os/rootfs/etc/ssh/sshd_config.d/90-aos.conf`：仅公钥 + 限速（sshd 默认不启动）。
- `os/rootfs/etc/firewalld/zones/public.xml`：public zone 不声明任何服务。
- `os/rootfs/etc/aos/update-channel`：默认 `stable`。
- `os/rootfs/usr/lib/systemd/system/aos-update-check.{service,timer}`。
- `os/Containerfile`：启用 `firewalld.service` 与 `aos-update-check.timer`，
  `systemctl disable sshd.service`；软链补 `aos-update` / `aos-security`。

### 19.7 验证

1. 本地：`cargo fmt --all --check`、`cargo test -p aos-update -p aos-security`。
2. 164：workspace `cargo clippy --all-targets -- -D warnings`、`cargo test`、
   `build/build-shell.sh`（14 个二进制）。
3. 单元：`systemd-analyze verify` 两个新单元；`aos-update channel`、`status` 在
   无 bootc 的构建机上退化为“检查错误 / 不可用”，不 panic。
4. VM：`systemctl is-enabled sshd` → disabled；`firewall-cmd --list-all` 无服务；
   `sudo aos-security ssh on` 后 `sshd` active 且防火墙仅放行 ssh；
   `sudo aos-security sudo 15m` 后 `sudo -n true` 成功，到期自动撤销；
   控制中心 SECURITY 页可一键开关；顶栏 `UPD` 由定时器缓存驱动。
5. 真实升级 / 回滚需要可用的 `aos-os:stable|edge` 镜像仓库，留待发布前验证。

### 19.8 风险

| 风险 | 处置 |
|---|---|
| `bootc upgrade --check` 语义随版本变化 | 先按输出文本判断，其次按成功 / 失败降级，并记录 `error` |
| 桌面会话无 NOPASSWD 时一键开启 SSH 失败 | `sudo -n` 立即失败并回传提示；可先 `sudo aos-security sudo 15m` |
| 免密 sudo 定时撤销依赖 systemd | `systemd-run` 失败时明确告警，`sudo off` 可手动撤销 |
| 用户自建 firewalld 规则被镜像覆盖 | 只覆盖 `public` zone 文件；其他 zone 与运行时规则不受影响 |

## 20. M5 命令菜单与默认应用（P0-8，已实施）

### 20.1 范围与决策

交付：`aos-menu` overlay（Install / Setup / Update / Trigger）、命令注册表
`menu.toml`、默认应用与 `xdg-mime` 关联。验收入口 `Super+Space`。

已定决策：

1. **菜单与启动器分工**：`Super+Space` 打开命令菜单，`Super+Shift+Space` 仍直接
   打开应用启动器；菜单内也提供 `LAUNCHER` 条目。Omarchy 的菜单/启动器是两层，
   这里把“日常命令”和“找应用”分开，避免一个面板同时承担两种交互。
2. **配置可热改**：菜单内容全部来自 `menu.toml`，修改后重新打开菜单即生效；
   `AOS_MENU_CONFIG` 可指向用户自己的注册表。
3. **不新增外部依赖**：`toml` crate 不在构建机离线缓存中，注册表只实现需要的
   TOML 子集（`[menu]`、`[[section]]`、`[[section.item]]`、字符串 / 字面量 /
   字符串数组），解析器与默认注册表一起编译进二进制，文件缺失时自动降级。
4. **执行统一走 IPC**：菜单进程不直接启动应用；`command` 条目发 `Request::Launch`，
   语义条目发对应请求（启动器 / 控制中心 / Agent / 主题 / 锁屏 / 最新通知），
   由合成器注入 `WAYLAND_DISPLAY` 并统一记录日志。
5. **默认应用在镜像层**：`/etc/xdg/mimeapps.list` 写系统级关联，用户可在家目录
   覆盖；应用本体由 `os/packages/desktop.list` 安装。首版 `INSTALL` 组是这些
   默认应用的入口；在 bootc 上按需加装软件包涉及镜像层变更，留待 M6/M8。

### 20.2 注册表格式

```toml
[menu]
title = "AOS // COMMAND"
subtitle = "SUPER+SPACE"

[[section]]
id = "install"
label = "INSTALL"
hint = "应用"

[[section.item]]
label = "CHROMIUM"
hint = "网页浏览器"
command = ["chromium-browser"]
```

条目二选一：`command`（字符串数组，交给 `Request::Launch`）或 `ipc`
（`launcher` / `control` / `agent` / `theme` / `lock` / `notification`）。
空分组、无动作条目在解析后丢弃；未知表/键返回带行号的错误并退回内置注册表。

默认内容：

- INSTALL：Chromium、Nautilus、LibreOffice、mpv、磁盘工具、启动器
- SETUP：控制中心、SSH 状态、临时免密 sudo、终端、编辑器、默认应用查看、主题
- UPDATE：检查、升级、回滚、stable/edge 通道、固件
- TRIGGER：截图菜单、全屏截图、剪贴板、Agent 面板、最新通知、锁屏

### 20.3 `aos-menu` overlay

文件：`Cargo.toml`、`build.rs`、`src/main.rs`、`src/registry.rs`、`ui/menu.slint`。
`ShellApp`：`namespace = "aos-menu"`、`Layer::Overlay`、全屏 anchor、
`KeyboardInteractivity::Exclusive`、`exclusive_zone = -1`。

UI：全屏半透明遮罩，居中 760×470 面板（eDEX 细线风格，复用 `Theme`）：

- 顶部标题、副标题与更新徽标（订阅 `UpdateStatus`，显示 `UPDATE <version>` /
  `UP TO DATE`）。
- 左侧 160px 四个分组，显示分组名与一句说明；当前分组高亮。
- 右侧命令行：名称、说明、`RUN` / `IPC` 标记；选中行左侧青色竖条。
- 键盘：`1..4` 切组、`↑↓` 选择、`Enter` 执行、`Esc` 退出；鼠标可点分组/命令行，
  点遮罩关闭。
- 执行成功后进程退出，由合成器回收；失败时在底部状态行提示。

### 20.4 合成器接线

- `keybindings.rs`：`Super+Space` → `Action::Menu`；`Super+Shift+Space` →
  `Action::ToggleLauncher`。
- `launch.rs`：`AOS_MENU` 覆盖可执行文件；`toggle_menu` 与 `toggle_control_center`
  相同的“存在即关闭、退出即回收”语义，`reap_children` 回收。
- `state.rs`：新增 `menu: Option<Child>`。

### 20.5 默认应用

`os/packages/desktop.list` 新增：`chromium`、`nautilus`、`libreoffice-writer`、
`libreoffice-calc`、`libreoffice-impress`、`mpv`、`imv`、`gnome-disk-utility`、
`xdg-utils`。

`os/rootfs/etc/xdg/mimeapps.list`：

| 类型 | 默认应用 |
|---|---|
| http / https / text/html / pdf | `chromium-browser.desktop` |
| inode/directory | `org.gnome.Nautilus.desktop` |
| image/* | `imv.desktop` |
| audio/* / video/* | `mpv.desktop` |
| ODF / MS Office | `libreoffice-writer|calc|impress.desktop` |

Obsidian 不在 Fedora 仓库内，首版不预装，留待 Flatpak / 官方包补充。
终端默认 `foot`，编辑器默认 `vim`，在菜单 SETUP 组提供入口。

### 20.6 验证

1. 本地：`cargo fmt --all --check`；`rustc --test` 运行注册表解析器（纯 std）。
2. 164：`cargo clippy -p aos-menu -p aos-comp --all-targets -- -D warnings`、
   `cargo test -p aos-menu -p aos-comp`、`build/build-shell.sh`。
3. 灰度 VM：`Super+Space` 打开菜单，`1..4` 切组，执行截图/控制中心/启动器；
   `Esc` 与遮罩点击关闭；`Super+Shift+Space` 仍打开启动器。
4. 镜像：`verify-image.sh` 确认 `aos-menu` 依赖齐全、`/etc/aos/menu.toml` 与
   `/etc/xdg/mimeapps.list` 存在；`xdg-mime query default` 返回预期应用。

### 20.7 风险

| 风险 | 处置 |
|---|---|
| 用户手改 `menu.toml` 语法错误 | 解析失败退回内置注册表并打印行号 |
| 菜单命令依赖发行版桌面文件名 | `mimeapps.list` 与包清单同源维护，镜像校验检查存在性 |
| 大体积应用（Chromium / LibreOffice）拉长镜像构建 | 只装首版默认应用，其余由菜单后续接入按需安装 |
| `sudo` 命令在无终端时挂起 | 更新/安全类命令统一放进 `foot`，由终端提供 tty 与密码提示 |

## 21. M6 安装器与首个发行版（P0-1，已实施）

### 21.1 范围与决策

交付：可安装 ISO、无人值守安装配置、首启向导（主题 / Agent）、发布脚本与校验和。
验收目标：U 盘 / ISO 启动 → 加密安装 → 重启进入 AOS 桌面。

已定决策：

1. **复用 Anaconda，不自研安装器**。bootc-image-builder 的 `anaconda-iso` / `iso`
   在当前版本都是无人值守安装介质，AOS 通过 kickstart 注入语言、键盘、时区、用户、
   磁盘与 LUKS 参数；安装器本身不做交互式页面。
2. **无人值守为主路径**。默认 `anaconda-iso` 安装到首个磁盘；`ISO_TYPE=iso` 保留
   传统 ISO 类型。首版不提供语言/磁盘交互向导，也不支持双系统并存（写入
   `clearpart --all`），这两项留待后续版本。
3. **LUKS 走安装器**。`LUKS=<口令>` 展开为 `autopart --encrypted --passphrase=...`；
   AOS 不在镜像内自建加密逻辑。
4. **首启向导与安装器解耦**。安装器只负责账号与磁盘；首次登录后由
   `aos-welcome` 选择主题与默认 Agent，配置写入用户家目录，主题系统（M3）
   与 Agent 安装（M7）后续读取。
5. **镜像内不再盲目创建演示用户**。`aos-firstboot` 只有在系统没有任何
   uid ≥ 1000 的用户时才创建 `aos/aos`，ISO 安装的系统直接跳过。

### 21.2 ISO 构建链路

```
build/build-image.sh            构建 bootc 镜像（PULL=0 支持离线复用基础镜像）
        │  推送 127.0.0.1:5000
        ▼
build/build-iso.sh              rootful podman + bootc-image-builder
        │  --type anaconda-iso（默认）/ iso
        ▼
build/output/iso/*.iso          无人值守 Anaconda 安装介质
```

- `build-iso.sh` 与 `make-disk.sh` 相同：要求 root、挂载
  `/var/lib/containers/storage` 与输出目录、UDS 被禁用时 `--security-opt
  type:unconfined_t`。
- 默认 `--type anaconda-iso`（安装到首个磁盘，无人值守）；`ISO_TYPE=iso`
  切换传统 ISO 类型。
- 自定义安装把渲染后的 TOML 挂到 `/config.toml` 并传 `--config /config.toml`。
- 构建机离线时 `PULL=0 ./build/build-image.sh` 跳过基础镜像拉取；ISO 默认
  `PULL=1`，避免 rootful 存储里的旧标签。
- 镜像 `os-release` 的 `VERSION_ID` 必须跟随基础 Fedora 版本（当前 44），
  否则 bootc-image-builder 无法匹配 osbuild 的发行版定义；AOS 自身版本放在
  `AOS_VERSION` 与 `PRETTY_NAME`。

### 21.3 安装向导能力

| 能力 | 实现方式 |
|---|---|
| 语言 | `LANG_CODE`（默认 `en_US.UTF-8`） |
| 键盘 | `KEYBOARD`（默认 `us`） |
| 时区 | `TIMEZONE`（默认 `Asia/Shanghai`，`--utc`） |
| 用户 | `USER` / `PASSWORD`（加入 `wheel`） |
| 磁盘 | `clearpart --all` + `autopart --type=lvm` |
| LUKS | `LUKS=<口令>` → `autopart --encrypted` |
| 双系统 | 首版不支持（无人值守必然清盘） |

`kickstart` 使用 `text --non-interactive`；文本模式安装会把默认 target 设为
`multi-user`，因此模板末尾用 `%post` 执行 `systemctl set-default graphical.target`，
保证重启后直接进入 greetd 与 AOS 桌面。

参数化安装示例：

```bash
sudo AUTOMATED=1 USER=amy PASSWORD='secret' LUKS='disk-pass' \
     IMAGE=127.0.0.1:5000/aos/os:0.1 ./build/build-iso.sh
```

### 21.4 首启向导 `aos-welcome`

- 新增 crate `aos-welcome`：`ShellApp`，`Layer::Overlay`、全屏 anchor、
  `KeyboardInteractivity::Exclusive`、`exclusive_zone = -1`。
- UI：640×380 面板，两行选择器：
  - THEME：`AOS DEFAULT` / `DARK` / `LIGHT`
  - AGENT：`OPENCODE`（AOS 只集成 OpenCode）
  - `↑↓` 切换行、`←→` 切换值、`Enter` 完成；`Esc` 不允许跳过，底部提示。
- 完成后写 `~/.config/aos/`：`welcome.json`、`theme`、`agent`、`welcome.done`。
- 启动方式：`aos-welcome.service`（user unit）加入 `aos-shell.target` 的
  `Wants`，`ConditionPathExists=!%h/.config/aos/welcome.done`，只在未完成时拉起。
- 不依赖 IPC：向导本身不改系统状态，只落用户配置。

### 21.5 发布产物

`build/release.sh`：

1. `build-image.sh` 构建并推送 `REGISTRY/REPO:TAG`；
2. `sudo build-iso.sh` 产出安装 ISO；
3. `WITH_QCOW2=1` 时额外产出 qcow2；
4. 归还产物所有权，生成 `SHA256SUMS` 与 `RELEASE.txt`（版本、tag、镜像、时间）。

### 21.6 验证

1. 164：`cargo fmt --all --check`、workspace clippy `-D warnings`、`cargo test
   --workspace` 通过；`build-shell.sh` 产出 19 个二进制。
2. 镜像：`verify-image.sh` 确认 `aos-welcome` 依赖齐全、
   `aos-welcome.service` 存在。
3. 灰度 VM：手动拉起 `aos-welcome`，面板完整且 AGENT 只有 `OPENCODE`；`↓ Enter` 后
   `welcome.json` 为 `theme=aos`、`agent=opencode`，进程退出、桌面恢复。
4. ISO：`anaconda-iso` 验证「ISO 启动 → 自动部署 → 重启 → greetd →
   `aos/aos` 登录 → AOS 桌面 → 首启向导」；加密安装验证「LUKS 解锁 →
   直接进入 greetd → 桌面」；`%post` 修复版复验通过。发布产物为
   `build/output/release/iso/aos-0.1-install.iso` 与 `SHA256SUMS`。
5. 已知范围裁剪：当前 bootc-image-builder 的 `anaconda-iso` / `iso` 都是
   无人值守介质，首版不提供交互式安装向导与双系统并存。

### 21.7 风险

| 风险 | 处置 |
|---|---|
| 无人值守 kickstart 与 bootc 安装器组合限制 | 保留 RHEL 文档验证过的最小命令集，并在 VM 实测 |
| 双系统手动分区误删数据 | 首版不支持双系统，ISO 强制 `clearpart --all` |
| 文本安装把默认 target 设为 multi-user | kickstart `%post` 恢复 `graphical.target` |
| Anaconda 安装后无演示用户 | `aos-firstboot` 检测 uid ≥ 1000 后跳过创建 |
| ISO 体积与构建时间 | 只产首版必需镜像，qcow2 作为可选产物 |
| 主题 / Agent 选择尚无消费方 | 先落标准化配置文件，M3 / M7 读取，不改向导契约 |

## 22. M8 开发环境（P1-2，已实施）

### 22.1 包与镜像

- `os/packages/dev.list` 进入镜像：Neovim、LazyVim 基础依赖（git / ripgrep / fd /
  tree-sitter-cli / gcc / make / unzip / lazygit）、系统级运行时（nodejs22、python3、
  go、rust、cargo、java-latest-openjdk-headless）、工具（gh、uv、podman-compose）。
- mise 未进入 Fedora 仓库，构建时从官方 CDN 取固定版本
  `v2026.11.9/mise-v2026.11.9-linux-x64.tar.xz` 到 `/usr/local/bin/mise`。GitHub
  release 资产较慢且会因校验超时失败，因此不用安装脚本。

### 22.2 默认编辑器

- `/usr/share/aos/nvim` 是一份 LazyVim starter：`init.lua` 只负责 leader、选项与
  `config.lazy`；`lazy.nvim` 首次缺失时从 GitHub 克隆，随后按 `lazyvim.plugins`
  与 `lua/plugins` 安装插件。
- AOS 覆盖项：相对行号、8 行滚动边距、持久 undo、`unnamedplus` 剪贴板（wl-clipboard）、
  tokyonight night；`checker` 关闭，离线不反复提示更新。
- `aos-dev-setup.service` 在会话启动时检查 `%h/.config/nvim/init.lua`，缺失才执行
  `aos-dev init`，因此不会覆盖用户配置。
- 首次启动需要网络安装插件；插件锁定文件由用户首次同步后生成，镜像不携带。

### 22.3 `aos-dev`

`/usr/libexec/aos/aos-dev` 是开发环境的统一入口：

| 命令 | 行为 |
|---|---|
| `status` | 列出 nvim / git / rg / fd / lazygit / gh / uv / mise / node / python / go / rust / java / podman / compose 版本与配置状态 |
| `stacks` | 语言栈菜单：node@lts / python@3.12 / go@latest / rust@stable / java@21 |
| `install <stack\|all>` | `mise use -g <spec>`，装到用户目录 |
| `init` | 复制 `/usr/share/aos/nvim` 到 `~/.config/nvim`（已有 init.lua 则跳过） |
| `containers` | podman / compose 状态与别名说明 |
| `db [up\|down\|status]` | 本地 PostgreSQL 17（podman 卷 `aos-dev-db`，端口 5432） |

- 语言运行时不在镜像里做多版本，避免修改只读 `/usr`；系统包只作为兜底。
- `/etc/profile.d/aos-dev.sh`：没有真实 docker 时把 `docker` 映射到 `podman`，
  `docker-compose` 映射到 `podman-compose`；交互式 shell 执行 `mise activate bash`。
- `menu.toml` 新增 DEV 组（NVIM / LANG STACKS / DEV STATUS / CONTAINERS / DEV DB），
  `EDITOR` 从 vim 改为 nvim。

### 22.4 验证

1. 164：`cargo test -p aos-menu` 通过（5 组菜单），fmt / clippy / workspace test 全绿。
2. 开发镜像（Fedora bootc 44 + 全部包清单）：
   - `aos-dev status` 能列出版本：NVIM 0.12.6、GIT 2.56.1、RG 15.2.0、FD 10.4.2、
     LAZYGIT 0.66.3、GH 2.97.0、UV 0.13.7、MISE 2026.11.9、NODE 22.23.1、NPM 10.9.8、
     PYTHON 3.14.10、GO 1.26.10、RUST/CARGO 1.99.1、JAVA 25.0.5、PODMAN 5.8.9
   - `aos-dev init` 在空 HOME 写入四份 LazyVim 配置文件；已有配置时跳过
   - 从零跑通：Node `node index.js`、Cargo `cargo new/build`、Go `go build`、
     Python `print`、Java 25 `javac/java`
   - `bash -lc 'type docker'` 显示函数映射到 `podman`，`docker-compose` 映射到
     `podman-compose`
   - 验证日志：`build/output/m8-dev-check.log`
3. 完整镜像 `localhost/aos-os-dev:m8` 构建成功，`verify-image.sh` 通过：19 个二进制依赖
   齐全，`nvim / mise / node / npm / python3 / go / rustc / cargo / javac / java /
   podman / podman-compose` 均存在，`aos-dev init/status` 在镜像内可执行，
   `aos-dev-setup.service` 已安装。日志 `build/output/m8-image-verify.log`。
4. 未覆盖：LazyVim 插件首次同步需要 GitHub。构建机带宽下单个插件（snacks.nvim）
   克隆超过 2 分钟，已中止；本次只验证 lazy.nvim 引导逻辑与全部 Lua 配置语法，
   插件实际安装留待网络可用时复验。`aos-dev db` 需要拉取 PostgreSQL 镜像，未验证。

### 22.5 风险

| 风险 | 处置 |
|---|---|
| LazyVim 首次启动需要 GitHub | 明确提示需要网络；插件目录在用户 HOME，后续可离线 |
| 没有 lazy-lock.json | 镜像不锁插件版本；用户首次 `:Lazy sync` 后自行锁定 |
| mise CDN 版本固定 | 升级需改 `MISE_VERSION` 构建参数并复验 |
| `aos-dev db` 首次拉取 PostgreSQL 镜像 | 失败时保留错误输出，不自动重试 |
| bootc 下不能 `dnf install` | 语言栈统一走 mise，用户层安装 |

---

## 23. M9 本地化与输入法（P1-3）

### 23.1 目标

1. Wayland 原生应用（foot、GTK4、Qt6）能通过 fcitx5 输入中文，候选窗位置跟随光标、配色跟随 AOS 明暗主题。
2. Slint Shell 界面支持 zh/en 切换，运行中切换无需重启进程；语言选择持久化。
3. `Super+I` 作为唯一的语言/输入法切换入口：翻转 `zh ⇄ en`，同时激活/停用 fcitx5 中文输入。
4. 重启（整机或重新登录）后语言、输入法配置与主题保持一致。

不在本里程碑内：系统级 `LANG`/`localectl` 切换、fcitx5 之外的输入法、第三方应用自带的 IME 实现。

### 23.2 合成器文本输入协议（核心）

现状：`aos-comp` 没有任何 `zwp_text_input_v3` / `zwp_input_method_v2` 实现，fcitx5 在 foot 等原生 Wayland 客户端里无法上屏。本里程碑补齐 Smithay 0.7 提供的两套协议。

| 文件 | 改动 |
|---|---|
| `crates/aos-comp/src/state.rs` | 新增 `input_method_state: InputMethodManagerState`、`text_input_state: TextInputManagerState`、`virtual_keyboard_state: VirtualKeyboardManagerState`、`ime_popup: Option<PopupSurface>`、`locale: Locale`；`AosState::new` 中用 `InputMethodManagerState::new::<Self, _>(dh, \|_\| true)`、`TextInputManagerState::new::<Self>(dh)` 与 `VirtualKeyboardManagerState::new::<Self, _>(dh, \|_\| true)` 创建全局。fcitx5 通过 `zwp_virtual_keyboard_v1` 把未处理按键（Enter、修饰键组合等）回注给焦点客户端，缺少该协议会导致回车与快捷键被吞 |
| `crates/aos-comp/src/handlers.rs` | 实现 `InputMethodHandler`：`new_popup` 记入 `ime_popup`；`dismiss_popup` 按 `PopupSurface` 相等清空；`popup_repositioned` 留空（位置每帧重读）；`parent_geometry` 返回 `crate::input::surface_rect(self, parent)`。新增 `delegate_input_method_manager!(AosState)`、`delegate_text_input_manager!(AosState)`、`delegate_virtual_keyboard_manager!(AosState)` |
| `crates/aos-comp/src/input.rs` | `focus_surface` 内同步文本焦点：`seat.text_input().leave()` → `set_focus(surface)` → 有焦点时 `enter()`（需要 `TextInputSeat`）。新增 `pub fn surface_rect(&AosState, &WlSurface) -> Option<Rectangle<i32, Logical>>`：窗口查 `workspace.arrange`，layer 用 `layer_origin + layer_configure_size`，锁屏用输出矩形。新增 `ime_at`：候选窗存在且存活时，用 `parent.location.loc + popup.location()` 计算原点，尺寸取 `with_renderer_surface_state(...).surface_size()`，命中则把指针事件先给候选窗（支持点选候选词） |
| `crates/aos-comp/src/render.rs` | `collect_elements` 在 layer surface 之后、`reverse()` 之前收集候选窗 surface 树，原点为 `parent.location.loc + popup.location()` 减去 viewport，因此候选窗位于所有 layer 之上；`send_frame_callbacks` 同步给候选窗发 frame callback。dim 遮罩保持最上层 |
| `crates/aos-comp/src/keybindings.rs` | `Action` 新增 `ToggleInput`；非 Shift 分支增加 `0x69`（i）→ `ToggleInput`；文件头注释补充 `Super+I`；新增测试 `super_i_toggles_input` |
| `crates/aos-comp/src/locale.rs`（新） | `Locale { Zh, En }`；`config_path()` = `$XDG_CONFIG_HOME/aos/locale`，回退 `~/.config/aos/locale`；`load()` 缺省 `Zh`；`save()`；`toggle(state)` 翻转并广播 `LocaleChanged`，再按目标语言调用 `fcitx5-remote -o`（中文，激活）或 `-c`（英文，停用），命令不存在时只记日志；`sync_theme()` 调用 `aos-ime theme` 让候选窗跟随主题 |
| `crates/aos-comp/src/main.rs` | 注册 `mod locale;` |

`ipc_bridge.rs`：

- 新增 `broadcast_locale(state)`，发送 `Event::LocaleChanged { lang }`。
- `Request::Subscribe` 的补发列表加入 `broadcast_locale`。
- `toggle_theme` 在广播主题后调用 `locale::sync_theme()`。

`aos-ipc/src/proto.rs`：`Event::LocaleChanged { lang: String }`（`"zh"`/`"en"`），并加序列化往返测试。

### 23.3 fcitx5 与候选窗主题

| 文件 | 改动 |
|---|---|
| `os/packages/input.list`（新） | `fcitx5`、`fcitx5-chinese-addons`（含拼音）、`fcitx5-gtk`、`fcitx5-qt`、`fcitx5-configtool`。不装 `fcitx5-autostart`，由自研用户单元启动 |
| `os/rootfs/etc/environment.d/aos-ime.conf`（新） | `QT_IM_MODULE=fcitx`、`XMODIFIERS=@im=fcitx`、`INPUT_METHOD=fcitx`。**不设 `GTK_IM_MODULE`**：GTK4 走 Wayland 原生 `text-input-v3`，设置反而触发 fcitx5 告警 |
| `os/rootfs/usr/lib/systemd/user/aos-ime.service`（新） | `After=aos-comp.service`、`PartOf=aos-shell.target`、`Environment=WAYLAND_DISPLAY=wayland-1`、`ExecStartPre=/usr/libexec/aos/aos-ime init`、`ExecStart=/usr/bin/fcitx5`（前台）、`Restart=always`、`RestartSec=1`（明暗切换时需要重启前端重读主题） |
| `os/rootfs/usr/lib/systemd/user/aos-shell.target` | `Wants` / `After` 加入 `aos-ime.service`，排在 `aos-comp.service` 之后 |
| `os/rootfs/usr/libexec/aos/aos-ime`（新） | `status` / `init` / `theme` / `toggle`：`init` 在 `~/.config/fcitx5/{profile,conf/classicui.conf}` 缺失时从 `/usr/share/aos/fcitx5` 复制，并预生成 `aos-dark` / `aos-light` 两套主题；`theme` 读取 `$XDG_STATE_HOME/aos/theme`（缺省 dark），把 `classicui.conf` 的 `Theme=` 指向对应主题，并在明暗真正变化时结束 fcitx5 由 systemd 拉起（classicui 只在启动时解析主题）；`toggle` 翻转 `~/.config/aos/locale`；`status` 打印语言、fcitx5 进程与 `fcitx5-remote` 状态 |
| `os/rootfs/usr/share/aos/fcitx5/profile`（新） | 默认组 `Default`、布局 `us`、首选输入法 `pinyin` |
| `os/rootfs/usr/share/aos/fcitx5/conf/classicui.conf`（新） | `Theme=aos`、`Vertical Candidate List=False`、Noto Sans CJK 字体（用户态配置在 `init` 时复制，`theme` 只改 `Theme=`） |
| `os/rootfs/usr/share/fcitx5/themes/aos/theme.conf`（新） | classicui 兜底主题（深色）；用户态主题由 `aos-ime init` 生成到 `~/.local/share/fcitx5/themes/aos-{dark,light}/`，颜色用 6 位 `#RRGGBB` |
| `os/packages/desktop.list` | 增加 `gnome-text-editor`：GTK4 文本编辑器，作为中文输入验收客户端，同时补足默认文本编辑能力；`os/rootfs/etc/aos/menu.toml` 的 INSTALL 组加入 `TEXT EDITOR` 条目 |
| `os/Containerfile` | chmod 列表加入 `aos-ime`；`/usr/bin` 软链列表加入 `aos-ime`（Shell 二进制仍是 19 个） |

候选窗配色来源与 AOS 主题同源：主题状态文件 `~/.local/state/aos/theme`，由合成器写入；`Super+Shift+D` 切换主题后合成器调用 `aos-ime theme` 切换 `Theme=` 并重启 fcitx5 前端。实测 classicui 只在进程启动时解析主题文件，`fcitx5-remote -r` 不会重载配色，因此用 `Restart=always` + 结束进程完成热切换；颜色必须是 6 位 `#RRGGBB`，8 位写法会被当作异常值导致主题不生效。

**IPC 请求丢失修复（M9 验收阻塞项）**

菜单与启动器发送 IPC 请求后立即退出。合成器同一帧内先分发 Wayland 断连，`handlers` 触发的 `broadcast` 对已关闭的连接写 `EPIPE`，旧实现随即移除该客户端，socket 缓冲里尚未读取的请求被一起丢弃——表现为“菜单/启动器有反馈但应用不启动、主题不切换”。`IpcServer::broadcast` 写失败时改为保留连接，由本帧的 `poll` 读完缓冲并解析请求，再按 EOF 移除；新增回归测试 `request_survives_client_exit_before_poll`。

### 23.4 Slint i18n 与 `Super+I`

**共享设施**

- `crates/aos-shell-kit/src/i18n.rs`（新）：`Lang { Zh, En }`、`current()`（读与合成器相同的 locale 文件，缺省 `Zh`）、`set()`、`pick(zh, en)`、`is_en()`；导出到 `lib.rs`。
- `crates/aos-shell-kit/ui/theme.slint` 新增 `export global Tr`：`in-out property <bool> en: false;` 与逐条双语属性。16 个 UI 全部在既有 `import { Theme } ...` 中追加 `Tr`，并在文件顶部 `export { Theme, Tr }`。
- 每个 Shell 进程在 `Tick`（约 500ms）里比较 `i18n::current()` 与自己缓存的 `Lang`，变化时 `ui.global::<Tr>().set_en(...)`；菜单同时把 `dirty` 置真以重建带语言提示的行。这样 `Super+I` 后已打开的界面立即刷新，无需重启。

**覆盖范围（全量：16 个 Slint 界面）**

| UI | 翻译内容 |
|---|---|
| `aos-shell-bar` | `PANEL`、`SYSTEM`、`NETWORK`、`TERMINAL`、`MAIN`、`DND`、`MUTE`、`VOL`、`BT`/`BT OFF`、`BAT`、`AGT`、`UPD` 等状态词；工作区数字与时钟格式不变 |
| `aos-hud` | `INTERFACES`、`TRAFFIC`、`RX`/`TX`、`GEOIP OFFLINE / TRACE N/A`、`CURRENT TASK`、`PERSONALITY`、`INTEREST`、`RHYTHM`、`RISK`、`TRUST`、`PERMISSIONS`、`FS`/`NET`/`EXEC`、`CLICK OUTSIDE TO CLOSE`、`AOS // AGENT FIELD`、`CLICK A STAR TO INSPECT`、`KNOWLEDGE FLOW`、`MEDIA FILE`、`OPEN IN PLAYER`、`NO PLAYER FOUND` |
| `aos-welcome` | 标题、引导文案、两行选择器标签与值、操作提示、完成按钮 |
| `aos-menu` | 分组/条目 `hint`；`menu.toml` 增加 `hint_en`（`Section` / `Item` 新字段 + 解析 + 测试）；标题、副标题、徽标、状态与错误提示 |
| `aos-launcher` | `LAUNCHER`、`SYS_MENU`、`[N ENTRIES]`、`[FILTER]`、`NO MATCH`、底部操作提示 |
| `aos-control` | `AOS CONTROL`、`VOLUME`、`AVAILABLE NETWORKS`、网络空态/连接中、`BRIGHTNESS`、`BATTERY`、`SESSION`、危险操作确认、SSH/防火墙/免密 sudo 说明 |
| `aos-agent-panel` | `AGENT`、`USAGE`、`no conversation`、连接/等待状态、底部操作提示 |
| `aos-lock` | `AOS :: SECURE SESSION`、`TRON // LOCK`、`AOS LOCKED`、解锁提示、`[ENTER] UNLOCK [BACKSPACE] DELETE` |
| `aos-capture` | `CAPTURE`、`SCREEN`、四个截图选项与提示 |
| `aos-clipboard` | `CLIPBOARD`、`HISTORY`、空态与操作提示 |
| `aos-notifyd` | `[NOTIFY]` 兜底、计数与操作提示 |

- 产品名、应用名（`CHROMIUM`、`NAUTILUS`、`MPV`、`NVIM`、`LazyVim`、`Node / Python / Go / Rust / Java`）以及命令示例不翻译。
- Slint 中的插值文案（`VOL n`、`N ENTRIES`、`HISTORY n`、`Connect to X` 等）拆成 `Tr` 的前缀/后缀属性，与运行时数值拼接。
- 字体沿用 `Theme.mono` / `Theme.ui` 的字体栈；CJK 由 `google-noto-sans-cjk-fonts` 兜底。

**`Super+I` 行为**

1. 合成器 `Action::ToggleInput` → `locale::toggle`。
2. 写 `~/.config/aos/locale`，广播 `LocaleChanged`，调用 `fcitx5-remote -o|-c`。
3. Shell 进程在 Tick 中感知并切换文案；`aos-ime status`、重启后读取同一文件。

### 23.5 验证

1. **164**：`cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`。新增测试：`keybindings::super_i_toggles_input`、`locale` 读写/翻转（临时 `HOME`）、`i18n` 语言选择、`menu` 解析 `hint_en`、`LocaleChanged` 往返。
2. **镜像**：`PULL=0 SKIP_SHELL_BUILD=1 IMAGE=localhost/aos-os-dev TAG=m9 ./build/build-image.sh`；`./build/verify-image.sh localhost/aos-os-dev:m9` 扩展检查：
   - 19 个 Shell 二进制不变；
   - `fcitx5` / `fcitx5-remote` / `fcitx5-configtool` 存在；
   - `/etc/environment.d/aos-ime.conf`、`aos-ime.service`、fcitx5 默认 profile、AOS 主题文件存在；
   - 空 `HOME` 下 `aos-ime init` 生成 `profile`、`classicui.conf`、`themes/aos-dark` 与 `themes/aos-light` 以及 `locale`，`aos-ime status` 可执行；
   - `/etc/environment.d/aos-ime.conf` 不含 `GTK_IM_MODULE`、含 `XMODIFIERS=@im=fcitx`；
   - 日志 `build/output/m9-image-verify.log`。
3. **灰度 VM**（与 M6/M8 相同的 qcow2 启动流程）：
   - `systemctl --user status aos-ime` 为 active；
   - `gnome-text-editor` 中键入拼音（如 `nihao`）出现候选窗，选择后中文上屏，截图 `build/output/m9-ime-editor.png`、`m9-candidate.png`；
   - foot 中重复一次中文输入（验证终端路径），截图 `m9-ime-foot.png`；
   - 候选窗深色配色与 AOS 一致（背景 `#0d1015`、高亮 `#4fd6ff`）；`Super+Shift+D` 后候选窗变为浅色，截图 `m9-candidate.png`、`m9-candidate-dark.png`；
   - `Super+I` 后全部界面（顶栏、HUD、菜单、启动器、控制中心、锁屏）文案切换，`~/.config/aos/locale` 内容变化，截图 `m9-locale-en.png`、`m9-locale-zh.png`；
   - 重启 VM 后 `aos-ime` 自动启动，语言、主题与输入法状态保持，截图 `m9-reboot.png`、`m9-reboot-ime.png`。
   - `gnome-text-editor` 与 foot 都失败时 M9 不标记完成，记录阻塞证据。

### 23.6 风险

| 风险 | 处置 |
|---|---|
| foot 版本不支持 text-input-v3 | 验收以 `gnome-text-editor`（GTK4）为主，foot 作为终端路径补充验证 |
| fcitx5 classicui 主题键名随版本变化 | 以镜像内 fcitx5 实际加载日志为准，必要时 `aos-ime theme` 输出最小可用色值 |
| `fcitx5-remote` 在无 Wayland 前端时不可用 | 只记日志不阻塞；Super+I 仍完成语言持久化 |
| bootc `/usr` 只读 | 输入法与默认配置全部放 `/usr`，用户态文件写入 `$HOME`；不动态安装包 |
| IME 候选窗抢焦点/遮挡 | 候选窗只在 `ime_popup` 存活且有 parent 时渲染；键盘 grab 由 fcitx5 通过 `zwp_input_method_keyboard_grab_v2` 自行管理 |

---

## 24. M10 网络 / 远程 / 分享（P1-4）

### 24.1 目标

1. 控制中心网络页补齐日常排障与分享能力：DNS、网关、频段、门户状态、测速、Wi-Fi 二维码。
2. 局域网分享：`aos-share` 管理 LocalSend 端口（TCP/UDP 53317），一条命令开关。
3. Tailscale：`aos-tailscale` 封装官方 CLI，控制中心新增 TAILSCALE 页与顶栏状态格，支持连接/断开、出口节点、Taildrop 接收。
4. 远程桌面：wayvnc 只监听 `127.0.0.1:5900`，用户经 SSH 隧道连接；合成器补 `zwlr_virtual_pointer_manager_v1` 以支持远程指针。
5. 验收：局域网传文件、远程控制、门户登录三项实测通过。

不在本里程碑：自建 VPN / 公网直连、RDP 服务端、网盘式文件同步、Tailscale Serve/Funnel。

### 24.2 网络详情与二维码

`SystemSnapshot` 增加四个只读字段，全部来自 `nmcli`，每 3 秒随快照刷新：

| 字段 | 来源 | 说明 |
|---|---|---|
| `dns` | `nmcli -t -f IP4.DNS device show <dev>` | 多个 DNS 用 `,` 连接；无则空 |
| `gateway` | `nmcli -t -f IP4.GATEWAY device show <dev>` | 空表示无默认网关 |
| `band` | `nmcli -t -f IN-USE,FREQ,CHAN device wifi list` | 活动行，格式 `5 GHz · ch 44`，无 Wi-Fi 时为空 |
| `portal` | `nmcli networking connectivity` | `portal` 为真；`limited` 也提示 |

IPC 增量（不改动既有 `NetworkChanged`，避免顶栏/控制中心同时大改）：

| 类型 | 名称 | 字段 |
|---|---|---|
| Event | `NetworkDetail` | `dns` / `gateway` / `band` / `portal` |
| Event | `SpeedResult` | `down_kbps` / `latency_ms` |
| Event | `WifiQr` | `text` / `path` |
| Request | `SpeedTest` | 无 |
| Request | `WifiShare` | 无 |
| Request | `OpenPortal` | 无 |

- 测速：后台线程执行 `curl -o /dev/null -w "%{speed_download} %{time_starttransfer}" --max-time 20 <url>`，
  默认 `AOS_SPEEDTEST_URL=https://speed.cloudflare.com/__down?bytes=2000000`（2 MB，
  兼顾慢速链路），换算成 kbps 与首字节延迟；失败回 `SystemNotice`，不自动重试。
- 二维码：`nmcli -s -g 802-11-wireless-security.psk connection show <活动连接>` 取口令，
  按 WIFI 二维码规范转义 `\ ; , : "`；开放网络用 `T:nopass`。
  没有活动 Wi-Fi 时回退到最近使用的已保存 Wi-Fi（`connection show` 的 `TIMESTAMP`），
  便于从以太网把家里网络分享给他人。
  `qrencode -o <path> -t png -s 6 -m 2` 生成到 `$XDG_RUNTIME_DIR/aos/wifi-qr.png`，
  事件同时携带原始字符串便于文本复制。
- UI（`aos-control` 网络页）：SSID 行下新增 `DNS / GW / BAND / PORTAL` 摘要行与
  `SPEED / SHARE QR / LOGIN` 三个按钮；二维码用 `image` 解码 PNG 后 `Image::from_rgba8`
  交给 Slint，不启用渲染器图像加载特性。

### 24.3 局域网分享

`os/rootfs/usr/libexec/aos/aos-share`（新）：

| 命令 | 行为 |
|---|---|
| `status` | 打印防火墙状态、53317 端口是否放行、LocalSend 是否安装 |
| `on` / `off` | `firewall-cmd --permanent --add-port=53317/{tcp,udp}` + `--reload`，并同步 runtime |
| `localsend` | 已装则启动；未装且存在 flathub 远端时 `flatpak install -y flathub org.localsend.localsend_app`，否则打印安装提示 |

- Fedora 仓库没有 LocalSend 包，首版只保证端口放行与 Flatpak 安装引导（`flatpak` 随镜像安装）。
- 需要 root：菜单与脚本统一用 `foot -e sudo aos-share on`，与 `aos-security` 的交互方式一致。
- `status` 非 root 时不能调用 `firewall-cmd --query-port`（polkit 拒绝会误报 `closed`）：
  有免密 sudo 时用 `sudo -n firewall-cmd` 查运行时，否则读 world-readable 的
  `/etc/firewalld/zones/<zone>.xml` 永久配置并标注 `(permanent)`。
- `menu.toml` 新增 SHARE 组（LOCALSEND / SHARE ON / SHARE OFF / SHARE STATUS）。

### 24.4 Tailscale

`os/rootfs/usr/libexec/aos/aos-tailscale`（新）封装系统包 `tailscale`（Fedora 44 提供 1.102.5）：

| 命令 | 行为 |
|---|---|
| `status --json` | 归一化输出 `installed/running/logged_in/ip/hostname/peers/exit_node` |
| `up [--exit-node X]` / `down` | `systemctl enable --now tailscaled`（sudo），再 `tailscale up/down` |
| `exit-node` | 列出可用出口节点；`exit-node <name>` / `exit-node off` |
| `taildrop` | `tailscale file get ~/Downloads/taildrop` |

- 合成器 `system` 线程每 15 秒读取 `aos-tailscale status --json`，变化时广播
  `Event::TailscaleChanged { installed, running, logged_in, ip, hostname, peers, exit_node }`。
- 控制中心新增第 6 页 `TAILSCALE`：状态、Tailnet IP、节点数、出口节点、
  `CONNECT / DISCONNECT / EXIT NODE / RECEIVE` 按钮；未登录时按钮打开认证 URL（Chromium）。
- 顶栏状态区新增 `TS`（only running），不可用时隐藏。
- 打包：`os/packages/net.list` 含 `tailscale`，`tailscaled` 随镜像启用但不自动 `up`；
  镜像校验检查二进制与单元存在。

### 24.5 远程桌面

- 合成器 `state.rs` 注册 `zwlr_virtual_pointer_manager_v1` 全局，`handlers.rs` 实现
  `VirtualPointerHandler`：`new_pointer` 记录设备，`motion` / `motion_absolute` /
  `button` / `axis` / `frame` 转到 `input::on_pointer_*`；指针坐标为输出逻辑坐标。
- 打包 `wayvnc` 0.9.1；0.9 的地址与端口是位置参数（`-a/-p` 在 0.9 已改作他用）。
- `os/rootfs/usr/libexec/aos/aos-remote`（新）：`start` 用
  `systemd-run --user --unit=aos-remote --collect --setenv=WAYLAND_DISPLAY=wayland-1 \
  wayvnc 127.0.0.1 5900` 启动；`stop` / `status`（端口与隧道提示）。
- 连接方式：`aos-security ssh on` 后 `ssh -L 5900:127.0.0.1:5900 <user>@<host>`，
  VNC 客户端连 `localhost:5900`；不开放 5900 到局域网。
- 菜单 TRIGGER 组新增 `REMOTE DESKTOP`（`foot -e aos-remote start`）。

### 24.6 验证

1. **164**：`cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、
   `cargo test --workspace`；新增 `nmcli` 解析、WIFI 二维码转义、`virtual pointer` 键位映射测试。
2. **镜像**：`net.list` 安装 `qrencode` / `tailscale` / `wayvnc`，`verify-image.sh` 检查三件套与
   `aos-share` / `aos-tailscale` / `aos-remote` 可执行。
3. **灰度 VM**：
   - 控制中心网络页显示 DNS/网关/频段/门户，`SPEED` 返回数值，`SHARE QR` 弹出可扫二维码；
   - `aos-share on/off` 后 `firewall-cmd --list-ports` 出现/移除 `53317/tcp 53317/udp`；
   - `aos-tailscale status` 在未登录状态下输出 `installed=true running=true logged_in=false`，
     面板显示 `LOGIN` 提示；
   - `aos-remote start` 后 `ss -ltnp` 显示 `127.0.0.1:5900`，`vncdo` 连接可截图并点击终端。
   - 证据图存 `build/output/m10-*.png`。

### 24.7 风险

| 风险 | 处置 |
|---|---|
| VM 无无线网卡 | 网络详情降级为空串，二维码按钮提示“当前没有 Wi-Fi 连接”，不阻塞其余验收 |
| `nmcli -s` 读取口令可能被 polkit 拒绝 | 失败时生成 `WIFI:T:nopass` 或提示手动输入，UI 不崩溃 |
| 测速依赖外网 | 地址可用 `AOS_SPEEDTEST_URL` 覆盖；超时 20 秒后明确提示失败 |
| Tailscale 需要登录与 sudo | 面板区分 installed/running/logged_in 三态，认证 URL 交给 Chromium |
| wayvnc 依赖虚拟指针协议 | 合成器先补 `zwlr_virtual_pointer_manager_v1`，缺失时仅能看不能操作，验收不通过 |
| wayvnc 只绑 127.0.0.1 | 灰度 VM 用 QEMU `hostfwd` 验证时临时监听 0.0.0.0；产品默认不这样做 |
| VNC 暴露风险 | wayvnc 固定绑定 127.0.0.1，只经 SSH 隧道访问；文档不提供直连方式 |

---

## 25. M11 P1 收尾（Web Apps / PWA 先行）

### 25.1 目标与范围

M11 第一批的目标是让「网页应用当桌面应用用」：不引入 Electron 运行时，复用镜像内已有的
Chromium，用 `--app=<url>` 打开无地址栏窗口，并生成 `.desktop` 让启动器/菜单可检索。
第二批再做世界时钟/天气/日历面板与通知、剪贴板收尾。

不做：真实 PWA 安装（`display: standalone` + service worker 缓存到本地）、Chrome Web Store 管理、
多账号隔离配置。

### 25.2 `aos-webapp`

`os/rootfs/usr/libexec/aos/aos-webapp`（新，bash）：

| 命令 | 行为 |
|---|---|
| `list` | 列出已安装网页应用（`X-AOS-Webapp=true` 的桌面文件） |
| `add <url\|preset> [名称]` | 生成/覆盖 `.desktop`，名称缺省取预置名或域名 |
| `remove <slug\|名称>` | 删除对应 `.desktop` |
| `open <slug\|名称>` | 用 Chromium `--app` 直接打开（不依赖启动器刷新） |
| `presets` | 打印内置预置（slug / 名称 / URL） |

- 输出目录：`${XDG_DATA_HOME:-~/.local/share}/applications`，文件名 `aos-webapp-<slug>.desktop`。
- slug 由名称或域名归一化：小写字母数字，其它字符折叠成 `-`，去首尾 `-`。
- `Exec=chromium-browser --app=<url> --class=aos-webapp-<slug>`；URL 中的 `%` 写成 `%%`，
  避免被当成字段码。Chromium 在 Wayland 下用 `--class` 决定 `app_id`，合成器按它识别窗口。
- 图标复用 `chromium-browser` 主题图标；不联网抓 favicon（离线可用）。
- 共享默认 Chromium 配置，M365 各应用之间单点登录一次即可（不做每应用 profile）。

### 25.3 内置预置

`m365`（office.com 入口）、`word` / `excel` / `powerpoint` / `onedrive`
（`https://www.office.com/launch/<app>`）、`outlook`、`teams`，以及常用 SaaS：
`notion` / `figma` / `slack` / `discord` / `gmail` / `gcal` / `gdrive` / `github` /
`chatgpt` / `claude` / `youtube` / `spotify`。

预置只是 URL 与显示名的表，新增应用不需要改代码；`add <任意 URL>` 覆盖长尾需求。

### 25.4 菜单与镜像

- `menu.toml` INSTALL 组新增 `WEB APPS`（`foot aos-webapp list`）与 `M365`（`foot aos-webapp add m365`）。
- 启动器补翻页：原本只渲染前 8 条（`MAX_VISIBLE`）且第 9 条起无法选中；现改为
  「绝对选中 + 滑动窗口」，`total` 显示过滤后的真实条数。网页应用会持续增加条目，必须先把这里修好。
- `Containerfile`：`aos-webapp` 加入 `/usr/bin` 软链循环与 `chmod 0755` 列表。
- `verify-image.sh`：检查 `aos-webapp` 可执行，并用临时 `HOME` 跑 `add`/`list`/`remove` 往返。

### 25.5 验证

1. 镜像内以临时 HOME 执行 `aos-webapp add word`，断言桌面文件包含 `--app=https://www.office.com/launch/word`
   且 `list` 能看到，`remove word` 后消失。
2. 灰度 VM：`aos-webapp add m365` 后启动器中出现 `Microsoft 365`，打开后是无地址栏窗口。
3. 断网时 `add` 仍成功（只写文件），只有打开时才会失败——脚本不依赖网络。

### 25.6 风险

| 风险 | 处置 |
|---|---|
| Chromium `--app` 与默认 profile 抢窗口 | 单实例会聚焦已开窗口；需要并行时用 `open` 前手动加不同 `--user-data-dir`，首版不做 |
| 站点要求安装 PWA 才解锁功能 | 首版只做“无地址栏网页”；后续可加 `--enable-features=...` 与 manifest 探测 |
| 桌面文件名冲突 | 统一 `aos-webapp-` 前缀 + `X-AOS-Webapp=true` 标记，`remove` 只删自己的文件 |
| URL 含 `%` 被当字段码 | 写入 `Exec` 时转义为 `%%`，并由启动器解析测试覆盖 |

---

## 26. M11 第二批：速览面板（世界时钟 / 天气 / 日历）

### 26.1 目标与范围

新增独立 overlay 进程 `aos-glance`，一屏展示三件与「现在」有关的信息：

- 世界时钟：7 个城市的时间、UTC 偏移、相对本地的日期差；
- 天气：当前温度 / 体感 / 湿度 / 风速 + 未来 3 天预报；
- 日历：6×7 月视图，今天高亮，可翻月、回到今天。

入口为 `Super+G`、命令菜单 SETUP 组 `GLANCE`。`Esc` 或点击遮罩关闭。
不做：天气雷达图、逐小时曲线、日程 / 事件同步、多城市搜索、地理位置自动定位。

选择独立 overlay 而不是扩 HUD：HUD 是常驻 layer surface（左侧 232px、底栏 120px），
塞入大块日历会挤压主区域；overlay 可复用 `aos-control` 的「全屏遮罩 + 居中面板 + 独占键盘」模式。

### 26.2 新 crate `aos-glance`

`compositor/crates/aos-glance/`：

| 文件 | 职责 |
|---|---|
| `Cargo.toml` | 依赖 slint / aos-shell-kit / aos-ipc / smithay-client-toolkit / chrono / serde_json / tracing / anyhow / libc |
| `build.rs` | `slint_build::compile("ui/glance.slint")` |
| `src/main.rs` | `ShellApp` 实现、IPC 订阅、Tick 调度、键盘 / 指针动作 |
| `src/world.rs` | 城市表与时区换算 |
| `src/calendar.rs` | 月视图网格生成、翻月、月份 / 星期文案 |
| `src/weather.rs` | `curl` 拉取 Open-Meteo、JSON 解析、WMO 天气码映射 |
| `ui/glance.slint` | 三列面板；`ClockRow` / `DayRow` / `CalCell` / `CalWeek` 模型 |

`ShellApp`：namespace `aos-glance`、`Layer::Overlay`、四边锚定、`exclusive_zone = -1`、
`size = (0, 0)`、`KeyboardInteractivity::Exclusive`。面板 980×560，居中，1px 描边，
样式沿用 `Theme` 与 `CornerBrackets`。

### 26.3 世界时钟

城市表（中文名 / 英文名 / IANA 时区 / 无 tzdata 时的固定偏移）：

| 城市 | 时区 | 回退偏移 |
|---|---|---|
| 上海 / SHANGHAI | `Asia/Shanghai` | +8 |
| 东京 / TOKYO | `Asia/Tokyo` | +9 |
| 新加坡 / SINGAPORE | `Asia/Singapore` | +8 |
| 柏林 / BERLIN | `Europe/Berlin` | +1 |
| 伦敦 / LONDON | `Europe/London` | 0 |
| 纽约 / NEW YORK | `America/New_York` | -5 |
| 洛杉矶 / LOS ANGELES | `America/Los_Angeles` | -8 |

- 换算：`/usr/share/zoneinfo/Asia/Shanghai` 存在时，临时设置进程 `TZ` 并调用
  `libc::tzset` + `localtime_r`，读取后立即还原原 `TZ`；整个过程由 `Mutex` 串行化，
  只在 UI 线程调用。这样夏令时正确，且不引入 `chrono-tz` 依赖（离线环境无法新增 crate）。
- tzdata 缺失时退回固定偏移（`chrono::Utc + FixedOffset`），界面不报错。
- UTC 偏移取自 `tm.tm_gmtoff`（含夏令时），显示 `UTC+8` / `UTC+5:30`。
- 日期差用 `NaiveDate` 比较本地日期：0 显示 `今天` / `TODAY`，其余显示 `+1` / `-1`。

### 26.4 天气

- 数据源：Open-Meteo（无需 API Key），默认
  `https://api.open-meteo.com/v1/forecast?latitude=31.23&longitude=121.47&current=temperature_2m,relative_humidity_2m,apparent_temperature,weather_code,wind_speed_10m&daily=temperature_2m_max,temperature_2m_min,weather_code&timezone=auto&forecast_days=4`。
- 覆盖项：`AOS_WEATHER_URL`（整条 URL）、`AOS_WEATHER_PLACE`（面板显示的地名，默认 `SHANGHAI`）。
- 拉取：`curl -fsS --max-time 6 <url>`，在后台线程执行并通过 `mpsc` 回传，不阻塞 500ms Tick；
  首次 Tick 立即拉取，之后每 10 分钟一次，正在拉取时不重复发起。
- 解析：`serde_json::Value` 容错读取；湿度 / 风速取整，温度四舍五入。
- 降级：命令不存在、超时、非 2xx、JSON 损坏都只把错误短句写入面板（`N/A · <原因>`），
  时钟与日历照常工作。
- 天气码映射为 ASCII 短标签（避免等宽字体缺字形）：`SUN` / `PTLY` / `CLOUD` / `FOG` /
  `RAIN` / `SNOW` / `STORM`，各配中英文案。
- 预报展示 4 天（含今天），每行：星期、`MM-DD`、标签、温度区间。

### 26.5 日历

- 网格固定 6 行 × 7 列，周一为每周首日；前后补足上 / 下月的日期，用低对比度显示。
- 今天：日期数字底 `Theme.accent`、文字 `Theme.inverse`；周末日期用 `accent-dim`。
- 翻月：`←` / `→`（以及 `[` / `]`）或面板 `<` / `>` 按钮；`t` 或 `TODAY` 按钮回到当月。
- 文案本地化：`2026 年 11 月` / `NOVEMBER 2026`；星期 `一…日` / `MO…SU`。
- 语言热切换：每个事件入口比对 `~/.config/aos/locale`，变化时重算月份与星期文案。

### 26.6 接线

- `aos-comp/src/keybindings.rs`：新增 `Action::Glance`，`Super+G`（`0x67`）触发；更新模块注释。
- `aos-comp/src/state.rs`：新增 `pub glance: Option<Child>`，初始化 `None`，`reap_children` 回收。
- `aos-comp/src/launch.rs`：`glance_binary()`（`AOS_GLANCE` 可覆盖）与 `toggle_glance()`，
  语义同控制中心（运行中再按一次则关闭）。
- `aos-comp/src/input.rs`：`Action::Glance => launch::toggle_glance(state)`。
- `aos-ipc/src/proto.rs`：新增 `Request::ToggleGlance` 与 roundtrip 测试。
- `aos-comp/src/ipc_bridge.rs`：处理 `ToggleGlance`。
- `aos-menu/src/main.rs`：`ipc = "glance"` 映射为 `Request::ToggleGlance`。
- `os/rootfs/etc/aos/menu.toml`：SETUP 组新增 `GLANCE`（世界时钟 / 天气 / 日历）。
- `os/Containerfile`：`/usr/bin` 软链列表加入 `aos-glance`。
- `build/verify-image.sh`：依赖检查加入 `aos-glance`。

### 26.7 验证

1. 164：`cargo fmt --all`、`cargo clippy --offline --workspace --all-targets -- -D warnings`、
   `cargo test --offline --workspace` 全绿；`world` / `calendar` / `weather` 的纯函数有单测。
2. `./build/build-shell.sh` 后重建 `localhost/aos-os-dev:m11`，`verify-image.sh` 通过且列出 `aos-glance`。
3. 灰度 VM 热部署：`Super+G` 打开三列面板；时钟与本机时间一致、纽约 / 洛杉矶日期为前一天；
   日历今天高亮，`←` / `→` 翻月、`t` 回今天；`Esc` 关闭。
4. 天气：联网时显示温度与 4 天预报；把 `AOS_WEATHER_URL` 指向
   `http://127.0.0.1:9/none` 重启后显示 `N/A`，时钟 / 日历不受影响。
5. 截图存 `build/output/m11-vm-glance.png`、`m11-vm-glance-offline.png`。

### 26.8 风险

| 风险 | 处置 |
|---|---|
| 临时改写进程 `TZ` 影响其他线程 | 互斥锁串行化，`localtime_r` 后立刻还原并 `tzset`；仅在 UI 线程调用 |
| 镜像缺 tzdata 导致城市时间错误 | 启动时探测 `/usr/share/zoneinfo`，缺失退固定偏移（夏令时可能偏差 1 小时） |
| 无外网 / 防火墙拦截天气请求 | 6 秒超时 + 面板 N/A，不重试风暴；`AOS_WEATHER_URL` 可指向内网代理 |
| `curl` 不在镜像内 | 依赖检查加入 `curl`（基础镜像已装）；失败仅影响天气块 |
| 等宽字体缺天气符号 | 使用 ASCII 短标签，不依赖 Unicode 天气符号 |

---

## 27. M11 第三批：通知与剪贴板体验收尾

### 27.1 目标与范围

不新增进程、不改协议结构，只补齐两个常驻 UI 的日常操作缺口：

- 通知：鼠标悬停时暂停自动消失；点击正文也触发默认动作；`Super+Shift+N` 切换勿扰。
- 剪贴板：主题实时跟随；点击条目直接粘贴；空历史 / 无匹配时有明确提示。

不做：通知中心历史回看窗口、通知分组设置、图片剪贴板、剪贴板置顶。

### 27.2 通知

`aos-notifyd`：

- `Card` 增加 `callback hover(bool)`，在卡片底层放一个整卡 `TouchArea`（位于动作按钮之下，
  不抢按钮点击），`changed has-hover` 向上报。
- Rust 侧 `UiAction::Hover { id, entered }`：进入时把 `deadline` 取出、剩余时长存入
  `paused: Option<Duration>` 并把 `deadline` 置空（`expire()` 自然跳过）；离开时恢复
  `now + remaining`。通知被替换 / 折叠时若处于暂停状态，不重新武装 `deadline`。
- 正文 `Text` 增加与标题一致的点击区域：存在 `default-key` 时触发默认动作。
- `Super+Shift+N` → `Action::ToggleDnd` → `ipc_bridge::toggle_dnd`，与顶栏 `DND` 同一条链路；
  状态持久化与 `Event::DndChanged` 广播不变。

### 27.3 剪贴板

`aos-clipboard`：

- `Event::ThemeChanged` 携带完整调色板，各进程用 `aos_shell_kit::apply_theme!` 一次写入
  `ui.global::<Theme>()`。
- 每行加 `TouchArea`，点击即把该条（按原始索引）发 `Request::ClipboardPaste` 并退出；
  键盘 `↑↓ / Enter` 行为不变。
- 空态：`items` 为空显示“剪贴板历史为空，复制文本后再来”；过滤无结果显示“没有匹配项”；
  两种文案随 `Tr.en` 切换。

### 27.4 验证

1. 164：fmt / clippy `-D warnings` / `cargo test --offline --workspace`；`keybindings` 新增
   `super_shift_n_toggles_dnd`。
2. `build-shell.sh` → 重建 `localhost/aos-os-dev:m11` → `verify-image.sh` 通过。
3. 灰度 VM：`notify-send -t 3000` 后鼠标悬停超过 3 秒卡片不消失，移开后数秒消失；
   点击带默认动作的通知正文触发 `ActionInvoked`；`Super+Shift+N` 后顶栏 `DND` 高亮、
   新通知只进历史。
4. 灰度 VM：`Super+V` 面板中点击某行直接粘贴；清空 `clipboard.json` 后显示空态文案；
   输入无匹配关键字显示“没有匹配项”；`Super+Shift+D` 后面板即时换色。
5. 截图存 `build/output/m11-vm-notify-hover.png`、`m11-vm-clipboard.png`。

### 27.5 风险

| 风险 | 处置 |
|---|---|
| 整卡 TouchArea 抢走动作按钮点击 | TouchArea 放在卡片最底层，动作按钮在其上层；按钮点击先命中 |
| 悬停暂停与折叠 / 替换同时发生 | 暂停状态用 `paused` 单独记录，更新卡片时不覆盖已置空的 `deadline` |
| 点击行时列表已刷新导致索引错位 | 行携带 `ClipboardItem` 的原始索引，Rust 端按 `items` 直接校验越界 |

---

## 28. M12 副驾：双模式与接管协议（最小切片）

### 28.1 目标与范围

把 Agent 从「一个需要专门打开的面板」变成常驻副驾，先落四个可验收的最小能力：

- 顶栏副驾状态点：空闲 / 观察 / 执行 / 待授权 / 暂停 / 你接管；
- 侧坞非模态：打开不抢焦点、点击才可输入、Esc 或 `Super+A` 收起；
- 任务卡：显示当前任务，提供「暂停 / 我来 / 交还」三个动作；
- 全屏自动勿扰，以及「观察」开关（授权后才把焦点窗口上下文带给 Agent）。

不做：多任务队列、审批弹窗、跨工作区任务迁移、观察内容回放、语音对话。

### 28.2 协议（`aos-ipc`）

事件：

| 事件 | 字段 | 语义 |
|---|---|---|
| `CopilotState` | `mode` / `task` / `detail` | 副驾状态。`mode` ∈ `idle` / `observe` / `busy` / `waiting` / `paused` / `manual` / `error` |
| `CopilotSettings` | `observe` / `permissions` / `budget` | 副驾设置的权威值（见 §31） |
| `AgentControl` | `action` | 任务卡动作：`pause` / `takeover` / `handback` |

请求：

- `CopilotState`：Agent 核心上报状态，由合成器缓存并广播；
- `CopilotSettings { observe, permissions, budget }`：面板保存设置，合成器缓存并广播 `CopilotSettings`；
- `AgentControl { action }`：面板任务卡动作，合成器广播 `AgentControl`。

合成器在 `Subscribe` 时补发缓存中的 `CopilotState` 与 `CopilotSettings`，新面板无需等下一次状态变化。

### 28.3 非模态侧坞

`aos-agent-panel` 从独占键盘的一次性面板改为常驻侧坞：

- `KeyboardInteractivity::OnDemand`：打开时不抢焦点，点击侧坞才获得键盘；
- 合成器在指针按下命中 layer surface 时，若其交互模式为 `OnDemand`，只把键盘焦点交给它，
  不广播「焦点窗口已清空」，顶栏标题保持不变；
- 失焦不再自动退出；`Esc` 或 `Super+A` 收起，`Super+A` 再次打开；
- 侧坞仍是右侧 420px overlay，锚定上下、`exclusive_zone = -1`，盖在窗口之上但不改变布局。

### 28.4 任务卡与接管

任务卡常驻侧坞，显示 `mode` 与当前任务摘要（提示词前 60 字）：

- **暂停**：结束当前 Agent CLI 调用（按 pid `kill`），状态转 `paused`，对话记录保留；
- **我来**：结束当前调用并转 `manual`，表示用户接管，Agent 不再自动继续；
- **交还**：从 `paused` / `manual` 回到 `idle`（观察开启时为 `observe`）。

Agent 核心（`aos-agent-chat`）是状态唯一来源：每次启动、收到提示词、回复返回、动作执行后
都上报 `Request::CopilotState`；同时保留原有 `AgentStatus` 以兼容旧订阅者。

### 28.5 观察开关

- 默认关闭；面板「观察」行点击切换，写入 `copilot.json` 并发 `CopilotSettings`。
- 关闭时 Agent 只能看到用户输入的提示词。
- 开启后，`aos-agent-chat` 记住最近一次 `SurfaceFocused` 的窗口标题与 `app_id`，
  在调用 CLI 前把 `[AOS 上下文] 应用：… 窗口：…` 前置到提示词；没有焦点窗口时不添加。
- 观察状态随 `CopilotState` 一起可见，顶栏显示 `观察`。

### 28.6 全屏自动勿扰

- 合成器区分「用户勿扰」与「全屏自动勿扰」：当前工作区存在全屏窗口时，生效值强制为开。
- `Event::DndChanged` 广播生效值，`aos-notifyd` 与顶栏沿用现有链路，无需新增协议。
- 用户手动开关仍写入持久化状态；退出全屏后自动恢复用户的原始选择。
- `ipc_bridge::poll` 每个周期比较生效值，变化才广播，避免每帧推送。

### 28.7 验证

1. 164：fmt / clippy `-D warnings` / `cargo test --offline --workspace` 全绿；新增协议往返与
   上下文前缀单测。
2. `build-shell.sh` → 重建 `localhost/aos-os-dev:m12` → `verify-image.sh` 通过。
3. 灰度 VM：`Super+A` 打开侧坞不改变当前窗口焦点；点击输入行后可打字；点击终端后侧坞仍在；
   `Esc` 收起。顶栏状态点随 `BUSY` / `READY` / `paused` / `manual` 变化。
4. 灰度 VM：提交一条耗时提示词，任务卡出现摘要；点「暂停」后 CLI 进程结束、状态 `paused`；
   点「交还」回到 `idle`；点「我来」显示 `你接管`。
5. 灰度 VM：开启观察后提交提示词，Agent 日志中出现焦点窗口上下文；关闭后不出现。
6. 灰度 VM：全屏窗口内 `notify-send` 不弹卡片、顶栏 `DND` 高亮；退出全屏后恢复原勿扰状态。
7. 截图存 `build/output/m12-vm-copilot.png`、`m12-vm-task.png`、`m12-vm-fullscreen-dnd.png`。

### 28.8 风险

| 风险 | 处置 |
|---|---|
| OnDemand 侧坞拿走键盘后用户忘记 | 点击任意窗口即恢复焦点；`Esc` 收起；顶栏状态点常驻可见 |
| 暂停时 CLI 已退出 | pid 为 0 或 `kill` 失败只记日志，状态仍转 `paused`，不阻塞界面 |
| 观察泄露隐私 | 默认关闭，必须显式点击；只发送标题与 `app_id`，不发送窗口内容 |
| 全屏自动勿扰覆盖用户手动设置 | 只改生效值，不改持久化；退出全屏立即按用户值重新广播 |

### 28.9 验收结果（2026-11-18）

- 镜像 `localhost/aos-os-dev:m12`（`5ac7bcc269b`）`verify-image.sh` 退出 0，日志
  `build/output/m12-image-verify.log`；四个相关二进制均含 `Copilot` 符号。
- 非模态侧坞：打开后终端仍接收输入；点击侧坞后输入进入提示词行；点击窗口后侧坞保留。
- 任务卡：长任务显示摘要，暂停后进程组无残留（`pgrep -af opencode` / `pgrep -a sleep` 为空），
  交还回到 `observe`，接管显示 `manual`。
- 观察：开启时替身 CLI 收到 `[AOS 上下文] 窗口：foot / bash`，关闭时只发送原始提示词。
- 全屏：`notify-send` 不弹卡片且顶栏「勿扰」高亮；退出全屏后通知恢复、勿扰复位。
- 证据：`build/output/m12-vm-*.png`，明细见 `tasks.md` T50。

## 29. M4 XWayland（P0-9，已实施）

### 29.1 方案

采用 Smithay 内置 `xwayland` feature，不引入外部 `xwayland-satellite`：

- `XWayland::spawn` 拉起 Xwayland，`XWaylandEvent::Ready` 后
  `X11Wm::start_wm` 接管 X11 窗口；
- 事件源插到后端 `idle_loop`（DRM 与 winit 各自每帧排空），
  避免 X11 事件与 Wayland 事件循环互相阻塞；
- 就绪后把 `DISPLAY=:N` 写入 `launch::X11_DISPLAY`，菜单/快捷键拉起的
  应用自动带上该环境变量。

### 29.2 无 dmabuf 环境的包装脚本

Xwayland 默认走 GBM/glamor，在只有 `wl_shm` 的会话里会报
`GBM Wayland interfaces not available` 后退出。镜像提供
`/usr/local/bin/Xwayland`：

```sh
exec /usr/bin/Xwayland -shm -glamor off "$@"
```

`PATH` 中 `~/bin`（灰度热部署）与 `/usr/local/bin` 都排在 `/usr/bin` 前，
因此合成器通过 `PATH` 拉起的一定是包装脚本。

### 29.3 窗口、焦点与渲染

- `workspace::WindowSurface` 区分 `Wayland(ToplevelSurface)` 与
  `X11(X11Surface)`，`Window` 同时保存关联的 `wl_surface`，渲染、
  帧回调、标题与 `app_id` 都按变体取值。
- `map_window_request` 先 `set_mapped(true)` 再等待关联：Xwayland 只有在
  WM 接受 map 后才会提交 `wl_surface`，先等关联会死锁。
  未关联窗口放入 `x11_pending_windows`，`surface_associated` 或每帧
  `poll` 重试时登记进工作区。
- override-redirect 窗口单独放入 `x11_override_windows`，在普通窗口之上渲染。
- `SeatHandler::KeyboardFocus` 改为 `FocusTarget` 枚举
  （`Wayland` / `X11`），分别实现 `KeyboardTarget`、`WaylandFocus`、
  `IsAlive`，指针与键盘焦点可落在 X11 窗口上。

### 29.4 剪贴板

- Wayland → X11：`XwmHandler::send_selection` 调
  `request_data_device_client_selection`，把 Wayland 选区写进 X11 客户端 fd。
- X11 → Wayland：`new_selection` 用 `xwm.send_selection` 拉取数据，
  后台线程带 1.5s 超时读取，成功后 `set_data_device_selection` 广播给 Wayland。
- 只处理 `SelectionTarget::Clipboard`，文本 MIME 依次尝试
  `UTF8_STRING` / `text/plain;charset=utf-8` / `text/plain`。

### 29.5 验证

1. 164：`cargo build --release -p aos-comp` 通过；`aos-comp` clippy 无新增告警。
2. 灰度 VM：`Xwayland 就绪 display=0`，`pgrep -a Xwayland` 为
   `/usr/bin/Xwayland -shm -glamor off :0 ...`。
3. `DISPLAY=:0 mpv --idle --force-window=yes --gpu-context=x11`：窗口出现并按
   工作区平铺；点击窗口后按 `q` 正常退出（键盘焦点生效）。
   截图 `build/output/m4-x11-mpv.png`、`m4-x11-quit.png`。
4. 剪贴板：RC1 干净安装中双向复验通过——X11 `xclip` 设值出现在剪贴板历史，
   剪贴板面板回填的值可被 `xclip -selection clipboard -o` 读出。

### 29.6 风险

| 风险 | 处置 |
|---|---|
| 关联时序死锁 | map 请求先接受映射，再等 `wl_surface` 关联；关联/重试两路兜底 |
| 无 dmabuf 时 Xwayland 退出 | 包装脚本强制 `-shm -glamor off`；镜像内置并纳入 `verify-image.sh` |
| 旧版 Xwayland 不支持 xwayland-shell | 镜像使用 24.1；后续若降级需补 `WL_SURFACE_ID` 回退 |
| 剪贴板大文件阻塞事件循环 | 读取线程 1.5s 超时、64KB 上限 |

## 30. M13 OpenCode 深度融合（Engine Bridge）

### 30.1 决策

- **不是「装个 CLI 然后 `opencode run`」**。OpenCode 以长驻引擎接入：会话、实时步骤、
  授权请求、排队、token/花费与中断全部来自引擎事件流，面板上的任务卡/授权卡/排队卡
  不再有演示数据。
- **源码与契约的边界**：上游是 TypeScript/Bun 工程，构建链重且当前网络取不到源码。
  AOS 不把上游工程复制进仓库，而是把「该版本运行时」与「该运行时导出的 OpenAPI 契约」
  作为可审计的 vendor 资产：`os/vendor/opencode.lock`（版本 + sha256）与
  `os/vendor/opencode/openapi.json`。所有协议相关代码集中在
  `crates/aos-agent-chat/src/engine.rs`，升级只替换锁文件，不改 IPC 与 UI。
- **零凭据可启动**：OpenCode 自带免费 provider。模型解析顺序为
  `~/.config/aos/agent.json` → 引擎 `GET /config` 的 `model` →
  内置回退 `opencode/deepseek-v4.1-flash-free`。离线或鉴权失败只让本轮对话报错，
  引擎与面板保持运行。
- **安全**：引擎只监听 `127.0.0.1:4096`，不对外；本轮不启用服务器密码（单用户本机）。
- **输出与执行过程分开**：副驾卡片只保留任务、授权、排队与输入；完整回复进入独立
  `aos-agent-console` 工作台的「输出」页，工具调用/步骤进入「执行过程」页，随时可查看。
- **模型连接独立设页**：provider / baseURL / model / API Key 从桥接代码里提炼为
  工作台的「模型连接」页。保存写入 AOS 自有 `opencode-engine.json`，密钥交给引擎
  `PUT /auth/{providerID}`（落到 OpenCode 的 0600 `auth.json`），AOS 配置不存明文 Key。

### 30.2 运行时与服务

| 文件 | 变更 |
|---|---|
| `os/vendor/opencode.lock`（新） | `VERSION=1.19.6`、`SHA256=378f7ba827c63e61390e35b9b26336c56b202bfe71a531cd10b488da771321ff` |
| `os/vendor/opencode/openapi.json`（新） | 1.19.6 二进制 `/doc` 导出的契约，随仓库审计 |
| `build/fetch-opencode.sh`（新） | 读锁文件，从 npm registry 下载 `opencode-linux-x64`，校验 sha256，解出 `build/opencode/opencode`；`SKIP_OPENCODE_FETCH=1` 复用缓存 |
| `build/build-image.sh` | 构建前调用 `fetch-opencode.sh`（与 `build-shell.sh` 同级） |
| `os/Containerfile` | `COPY build/opencode/ /usr/libexec/aos/vendor/opencode/`，`chmod 0755`，软链 `/usr/bin/opencode` |
| `os/rootfs/usr/libexec/aos/aos-opencode`（新） | 设 `OPENCODE_CONFIG=$HOME/.config/aos/opencode-engine.json`（缺失则从 `/etc/aos/opencode-engine.json` 复制），执行 `vendor/opencode/opencode serve --hostname 127.0.0.1 --port 4096`，`OPENCODE_DISABLE_AUTOUPDATE=1` |
| `os/rootfs/etc/aos/opencode-engine.json`（新） | 默认 `{"model":"opencode/deepseek-v4.1-flash-free"}`；与用户原有 `~/.config/opencode` 合并生效 |
| `crates/aos-agent-console`（新） | 工作台进程：输出 / 执行过程 / 模型连接，按需由合成器拉起 |
| `build/build-shell.sh` · `os/Containerfile` | 二进制列表与 `/usr/bin` 软链增加 `aos-agent-console` |
| `os/rootfs/usr/lib/systemd/user/aos-opencode.service`（新） | `PartOf=aos-shell.target`，`Restart=on-failure`，`WantedBy=aos-shell.target` |
| `aos-agent-chat.service` | `After=aos-opencode.service`，`Wants=aos-opencode.service` |
| `aos-shell.target` | `Wants/After` 增加 `aos-opencode.service` |

服务启动顺序：`aos-comp` → `aos-opencode` → `aos-agent-chat`。桥接进程健康检查失败时
每 2 秒重试，不因引擎晚起退出。

### 30.3 IPC 扩展（只加字段，不改旧语义）

`crates/aos-ipc/src/proto.rs`：

```rust
// 共享结构
pub struct AgentTraceItem {
    pub id: String,
    pub kind: String,    // step | tool | permission
    pub title: String,
    pub detail: String,
    pub state: String,   // running | done | error | pending
    pub ms: u64,
    pub tokens: u64,
    pub cost: f64,
}

// Event
AgentStep { index: u32, total: u32, done: u32, title: String, state: String },
AgentPermission { id: String, title: String, detail: String }, // id 为空 = 收起授权卡
AgentUsage { input: u64, output: u64, cost: f64, sessions: u32 },
AgentQueue { task: String },                                  // 空 = 收起排队卡
AgentDelta { id: String, text: String },                       // 流式增量，按 part id 归并
AgentTrace { items: Vec<AgentTraceItem> },                     // 执行过程完整快照（上限 200）
AgentModel {
    provider: String,
    model: String,
    base_url: String,  // 已保存的 baseURL，供工作台回填（旧版为空）
    state: String,   // ready | missing | error | saving
    detail: String,
},

// Request
AgentPermissionReply { id: String, response: String },         // once | always | reject
ToggleAgentConsole,
AgentModelQuery,
AgentModelTest {
    provider: String,
    model: String,
    base_url: String,
    api_key: String,
    preset: String,  // opencode-free | openai-compatible | anthropic | custom
},
AgentModelSave {
    provider: String,
    model: String,
    base_url: String,
    api_key: String,
    preset: String,
},
```

`state` ∈ `pending/running/done/error`。`aos-comp` 的 `ipc_bridge` 缓存
`agent_step/agent_permission/agent_usage/agent_queue/agent_trace/agent_model`，在
`Request::Subscribe` 时补发，保证面板与工作台晚启动也能恢复。两个新 `Request`
需要 roundtrip 单测。

### 30.4 桥接进程（重写 `crates/aos-agent-chat`）

拆分三个文件：

- `main.rs`：IPC 主循环（150ms）、SSE 事件接收、动作分发、状态与队列。
- `engine.rs`：HTTP/SSE 客户端。引入 `ureq = { version = "2", default-features = false }`
  （只走本机明文 HTTP，不引入 TLS/async）。函数：
  - `health() -> bool`：`GET /global/health`，2s 超时。
  - `ensure_session() -> Result<String>`：首次 `POST /session`，之后复用；
    启动时 `GET /session?limit=100` 统计会话数。
  - `prompt(session, model, text)`：`POST /session/{id}/prompt_async`
    body `{"model":{...},"parts":[{"type":"text","text":...}]}`；模型为空时省略 `model`。
  - `abort(session)`：`POST /session/{id}/abort`。
  - `reply_permission(id, response)`：`POST /permission/{id}/reply` body `{"reply":...}`。
  - `subscribe()`：独立线程读 `GET /event`，逐行解析 `data: {json}`，经
    `mpsc::Sender<Value>` 交给主循环；断线 1s 后重连。
  - `resolve_model()`：`~/.config/aos/opencode-engine.json` 的 `model`（`provider/model`）
    → `GET /config` 的 `model` → 内置回退 `opencode/deepseek-v4.1-flash-free`。
  - `auth_set(provider, key)`：`PUT /auth/{providerID}` body `{"type":"api","key":...}`。
  - `config_providers()`：`GET /config/providers`，用于设置页「测试连接」与模型校验。
- `settings.rs`：模型连接的唯一读写入口。
  - `load() -> ModelSettings`：读 `~/.config/aos/opencode-engine.json`，解析
    `model` 与 `provider.<id>`；密钥不回显，只返回 `has_key`。
  - `save(&ModelSettings) -> Result<()>`：按 preset 生成/合并 provider 块，原子写
    0600 文件；空 api_key 时保留旧密钥。
  - `apply(&ModelSettings) -> Result<()>`：先 `auth_set`，再 `systemctl --user restart
    aos-opencode`，轮询 `/global/health` 最多 10s，最后 `GET /config` 校验模型生效。
  - `test(&ModelSettings) -> Result<String>`：只做健康检查 + `config_providers` 校验，
    不发送模型请求，不产生费用。
  - preset 规则：`opencode-free` 只写 `model`；`openai-compatible` 写
    provider `aos`（`npm: "@ai-sdk/openai-compatible"` + `baseURL` + 单模型）；
    `anthropic` 只写内置 provider/model；`custom` 原样使用用户填写的 provider id。
- `bridge.rs`：纯函数 `apply(event: &Value, state: &mut BridgeState) -> Vec<Request>`，
  便于单测。除对话/任务状态外，同时维护 `Vec<AgentTraceItem>`：tool part 按 part id
  更新、step-start/finish 追加、permission 追加，变更后广播 `AgentTrace` 快照。
  事件映射：

| 引擎事件 | AOS 输出 |
|---|---|
| `session.updated` | `AgentUsage`（`info.tokens/session.cost`，会话数） |
| `session.status` busy/retry/idle | `AgentStatus` + `CopilotState`；retry 时 detail 带重试信息 |
| `session.idle` | `READY`，清空步骤/队列，发送已排队提示词 |
| `message.part.updated` type=`step-start` | `AgentStep{state:"running",title:"推理"}` |
| `message.part.updated` type=`step-finish` | 累计 token/cost，发 `AgentUsage` |
| `message.part.updated` type=`tool` | `AgentStep{title:工具名, state: pending/running/done/error}`，detail 取命令/路径 |
| `message.part.delta` field=`text` | `AgentDelta{partID, delta}` |
| `message.part.updated` type=`text` 且 `time.end` 存在 | 该 part 只发一次 `AgentReply{text}` |
| `todo.updated` | 当前 in_progress（无则首个 pending）→ `AgentStep`；`done` 为 completed 数 |
| `permission.asked` | `AgentPermission{id, title=permission, detail=patterns/metadata}` |
| `permission.replied` | `AgentPermission{id:"",...}` 收起 |
| `session.error` | `AgentStatus ERROR` + `AgentReply` 可读错误（鉴权/网络/模型） |

去重规则：记录 `assistant_message_ids` 与 `finalized_parts`；用户消息的 text part 忽略；
已发最终文本的 part 之后的 delta 丢弃。

控制与队列：
- `pause` → `abort`，`CopilotState paused`；`takeover` → `abort` + `manual`；
  `handback` → 允许下一条提示词。
- 处理中收到新提示词：进入 8 槽 FIFO 队列，广播 `AgentQueue{task}`（多于 1 条时卡片为 `N 条排队 · 首条`，
  队满回 `AgentReply` 提示）；`session.idle` 后逐条下发并更新卡片，空队列下发空串收起。
- 会话 id 持久化到 `$XDG_STATE_HOME/aos/agent-session`；桥重启且引擎仍持有该会话时自动恢复，
  并向面板发 `:: 已恢复上次会话`。
- `AgentPermissionReply` → `reply_permission`，成功后等引擎 `permission.replied` 收起。

### 30.5 工作台 `aos-agent-console`（输出 / 执行过程 / 模型连接）

新增 crate `aos-agent-console`，`Layer::Overlay`，约 1000×680 居中，按需拉起：

- 入口：副驾卡片「查看日志」发 `Request::ToggleAgentConsole`；合成器 `launch.rs`
  新增 `toggle_agent_console`（`AOS_AGENT_CONSOLE` 可覆盖路径），再次触发即关闭。
  快捷键 `Super+Shift+A` 同步注册。
- 顶部：OPENCODE 标识、引擎状态、当前模型 chip、三个页签「输出 / 执行过程 / 模型连接」。
- **输出页**：只放对话正文。用户 `>`、助手 `::`，流式追加并自动滚到底部；
  底部复用输入行（`AgentPrompt`）。副驾卡片的输入仍然可用，两处共享同一会话。
- **执行过程页**：`AgentTrace` 快照渲染时间线。每条显示序号、kind 图标、标题、
  状态色、耗时、token/花费；点击展开 `detail`（工具命令、路径、拒绝原因）。
  运行中条目脉冲，错误条目红色；空态提示「尚无执行记录」。
- **模型连接页**（设置从桥接逻辑提炼到这里）：
  - preset 选择：`OPENCODE FREE` / `OPENAI 兼容` / `ANTHROPIC` / `自定义`。
  - 字段：provider、baseURL、model、API Key（掩码显示，空=保留旧值）。
  - 按钮：「测试连接」→ `AgentModelTest`；「保存并重启引擎」→ `AgentModelSave`，
    提示「会重启引擎并结束当前任务」。
  - 状态行由 `AgentModel` 驱动：ready=当前 provider/model，missing=未配置，
    error=详细原因（鉴权失败/模型不存在/引擎不可达）。
  - UI 不落盘、不日志化 Key；保存后由 `settings.rs` 交给引擎 `PUT /auth`。
- 语言/主题：沿用 `aos-shell-kit` 的 `Tr` / `Theme`，明暗热切换。

`aos-agent-panel` 保留为紧凑卡片，只做总览与控制：

- 任务卡：`task_progress = done/total`（total=0 时 0），`task_step` 格式化
  `步骤 index/total · title`；不再显示演示的 `3/5 · 汇总待办`。
- 授权卡：新增 `perm-id/perm-title`，`visible: perm-id != ""`；标题用引擎权限名，
  正文用 `patterns/metadata`；`allow-once` / `deny-once` 发 `AgentPermissionReply`
  （`once` / `reject`）。
- 排队卡：`visible: queue-task != ""`，正文 `当前任务结束后自动发送`。
- 对话：只保留最近几条摘要（`AgentDelta` 流式 + `AgentReply` 替换），完整历史在
  工作台「输出」页。`AgentStep`/`AgentTrace` 变化时任务卡实时刷新。
- 顶栏 `working 00:42` 改为真实计时：面板在 `copilot-mode` 首次变 busy 时记时，
  每秒刷新 `MM:SS`。
- `AgentUsage` 覆盖 USAGE 区块的 `TOKENS` 行（`输入+输出 · N SESS · $cost`），
  仍与本机 `usage.json` 兼容；引擎没上报时保持原值。
- 顶栏窗口标题为空时的静态 `opencode · 会话 3` 改为
  `opencode · 空闲/执行中/待授权`，复用已有 `copilot-mode`。

### 30.6 验证

1. 单测：`cargo test -p aos-ipc -p aos-agent-chat -p aos-agent-panel
   -p aos-agent-console -p aos-comp`；`cargo clippy --workspace --all-targets --
   -D warnings`。
2. 构建机：`build/fetch-opencode.sh` 校验 sha256；解出的二进制
   `opencode --version` 为 `1.19.6`；`cargo build --release -p aos-agent-chat -p
   aos-agent-console`。
3. 引擎协议：用 `HOME=<临时目录>` 起 `opencode serve --port 4097`，依次验证
   `POST /session` → `prompt_async`（免费模型）→ `/event` 出现
   `message.part.delta`、`message.part.updated(time.end)`、`session.idle`。
4. 虚拟机：
   - `systemctl --user status aos-opencode/aos-agent-chat` 均 active；
     `curl 127.0.0.1:4096/global/health` 返回 `healthy:true`。
   - 面板输入「列出当前目录并说明磁盘占用」：副驾卡步骤/百分比变化；
     点「查看日志」打开工作台，输出页逐字出现完整回复，执行过程页出现对应工具条目。
   - 工作台「模型连接」：切到 OPENAI 兼容，填本地 `baseURL` 与 model，
     测试 → 保存 → 引擎重启后提示 ready；再发一条消息确认使用新模型。
     密钥不出现在 `~/.config/aos/opencode-engine.json`。
   - 输入「在 ~/AOS 下新建 perm-test.txt」：授权卡出现，点「允许本次」后文件生成；
     再触发一次点「拒绝」，工具被拒且对话继续。
   - 长任务中点「暂停」：`session/{id}/abort` 生效，面板 PAUSED，
     `pgrep -af opencode` 无残留任务进程；「我来」切 MANUAL，「交还」恢复。
   - 处理中再发一条：排队卡出现；当前任务结束后自动下发。
   - 重启 `aos-agent-chat`：面板重新订阅后任务卡/授权卡/执行过程由 comp 缓存补发。

### 30.7 范围外与风险

- 范围外：`question.asked` 问答卡、`always` 授权、会话侧栏/多会话切换、
  服务器密码认证。上述接口已在契约里预留，后续单独加。
- 风险：上游事件字段属于内部实现，升级可能改名；`bridge.rs` 全部按「字段缺失就跳过」
  编写，未知事件只记 debug 日志，不影响对话主链路。
- 风险：免费模型依赖 opencode.ai 网络；离线时首轮报「provider 不可达」，
  可在工作台「模型连接」改成本地 OpenAI-compatible 服务。
- 风险：保存模型会重启引擎，正在执行的任务被中断；UI 在保存前明确提示。




---

## 31. M14 副驾设置项（模型入口 / 权限策略 / 观察 / 预算）

### 31.1 目标

把原来只能改配置文件的四个副驾行为收进侧坞，做到「点击即生效、重启仍保留」：

1. **模型入口**：显示当前 `provider/model`，点击打开工作台的「模型连接」页；
2. **权限策略**：`ask`（每次询问，现状）/ `read-only`（只读工具自动允许）/ `deny`（全部拒绝）；
3. **观察开关**：持久化，不再因重启回到关闭；
4. **每日预算**：默认 2 元，到额后拒绝新任务并在副驾卡提示。

### 31.2 配置与协议

- 面板是设置的所有者，唯一落盘路径 `~/.config/aos/copilot.json`（0600，原子写入）：

```json
{ "observe": false, "permissions": "ask", "budget": 2.0 }
```

- 缺文件 / 字段非法时回落默认值：`observe=false`、`permissions=ask`、`budget=2.0`；
  `budget=0` 表示不限。
- 面板每次点击先改内存值 → 写文件 → `Request::CopilotSettings { observe, permissions, budget }`；
  合成器缓存后广播 `Event::CopilotSettings`，`aos-agent-chat` 按策略执行。
- 面板启动连上合成器后主动推送一次本地设置（`settings_published`），并忽略推送前的回环值，
  避免把合成器缓存里的旧默认值写回文件。
- 模型入口发 `Request::ShowAgentModel`：合成器拉起 `aos-agent-console` 并带
  `AOS_CONSOLE_TAB=2`，工作台直接停在模型连接页（已打开时重启一次）。

### 31.3 权限策略执行

`aos-agent-chat` 在把桥接请求转发给面板之前拦截 `AgentPermission`：

| 策略 | 行为 |
|---|---|
| `ask` | 原样下发授权卡，等用户点「允许本次 / 拒绝」 |
| `read-only` | 工具名命中只读白名单（`read/list/glob/grep/webfetch/websearch/todoread`）时自动 `once`，其余仍弹卡 |
| `deny` | 全部自动 `reject` |

自动回复后引擎会回 `permission.replied`，执行过程时间线照常记录（`reject` 记为 error），
面板不再出现授权卡。

### 31.4 每日预算

- 引擎按美元上报累计花费；`aos-agent-chat` 只累加增量，按近似汇率 `USD_CNY = 7.2`
  折成人民币记入当天账本 `<state>/aos/copilot-spend.json`（`{ "day": "YYYY-MM-DD", "yuan": 0.0 }`）。
- 跨天（`date +%F` 变化）自动清零。
- 受理新提示词前检查：`budget > 0 && 已花费 >= budget` 时不再派发，回一条
  「今日预算已用完（¥x / 上限 ¥y）」并置副驾 `error`；已在执行的任务不受影响。
- 预算只在面板调高后恢复，不在工作台另开入口。

### 31.5 验证

1. `cargo fmt` / `clippy -D warnings` / `cargo test`（新增 `aos-ipc` 往返、面板设置读写、
   只读白名单与预算判断单测）全绿。
2. 真机：点「只读自动」后触发读文件工具不再弹卡；切「全部拒绝」后工具被拒且对话继续；
   切回「每次询问」恢复弹卡。
3. 真机：把预算调到最低档并累计花费到额，新任务被拒、副驾卡显示预算提示；调高预算后恢复。
4. 真机：点模型行打开工作台并停在「模型连接」页；观察开关重启面板后保持上次选择
   （`~/.config/aos/copilot.json` 的 `observe` 一致）。

---

## 32. M15 HiDPI 整屏比例与截图回读（2560×1600 / scale 2）

### 32.1 目标

2560×1600 面板在 `scale = 2` 下，整屏（顶栏、三栏舞台、底栏、壁纸、光标）铺满
0..2559 × 0..1599，三栏按 29.4 / 41.2 / 29.4 切分；`grim` 截图与真实上屏内容一致。

### 32.2 已核实的根因

真机 `grim` 截图为 2560×1600，但只有 0..1279 × 0..799 有内容，主题底色 `#0b0e14`
恰好填满这块矩形，其余像素为纯黑（从未被写过）。三个事实把问题钉在截图回读链上：

1. 1280×800 = 输出**逻辑**尺寸（2560/2 × 1600/2），不是物理尺寸；
2. 截图中顶栏高 88px = `bar` 逻辑高 44 × 2，说明元素确实是按输出 scale 2 绘制的；
3. 纯黑区没有任何清除色，说明离屏渲染目标本身只有 1280×800。

调用链：`AosState::output_rect()`（`OutputEntry::size()` 已除以缩放，返回 `Logical`）
→ `backend/drm.rs::render` 把它塞进 `Size<Physical>` → `render::render_offscreen`
按该尺寸建离屏纹理并渲染 → `screencopy::service` 再按 `state.output_size`
（物理 2560×1600）从 1280×800 的 framebuffer 回读，越界部分即黑。

DRM 主渲染路径不受影响：Smithay `DrmCompositor` 用 `OutputModeSource::Auto(output)`
取物理 mode 与输出 scale=2，元素几何 = `view.dst`（缓冲 ÷ buffer_scale）× 2，理论正确。

### 32.3 改动

- `backend/drm.rs`：截图分支按输出 scale 换算物理尺寸后再调 `render_offscreen`
  （`state.output_rect()` 给 `Logical`、`output_scale()` 给倍数，二者相乘）。
- `render.rs`：`render_offscreen` 形参语义明确为 `Size<Physical>`，补文档；
  `collect_elements` 的 `viewport` 保持逻辑坐标，不重复换算。
- `screencopy.rs`：`service` 在 `framebuffer.size()` 小于请求 region 时直接 `failed()`，
  避免越界回读静默产出黑图（回归防线）。

### 32.4 验证

1. `cargo test -p aos-comp`（新增 `logical → physical` 换算纯函数单测）、`clippy -D warnings`。
2. 真机部署后 `grim /tmp/after.png`：非黑包围盒应为 0..2559 × 0..1599，且
   `#0b0e14` 底色铺满全屏；顶栏 ~86px、底栏自 y≈1524 起、右侧副驾面板
   x≈1760..2528（30vw，与 `theme::copilot_width()` 一致）。
3. 若修复截图后真实桌面仍只占局部，则退回合成器侧排查：核对 `DrmCompositor`
   `render_frame` 的 `output_scale` 与 `collect_elements` 传入的 scale 是否重复相乘，
   以及客户端实际 attach 的缓冲尺寸与 `wl_surface.set_buffer_scale` 是否自洽。
4. `docs/known-issues.md` 第 1 条按结论更新；`ROADMAP.md` 记当日第二条变更。

## 33. M16 DECK-01 主桌面视觉落地（真机）

### 33.1 目标

把 `docs/design/aos-deck.html`（v2 定稿，2560×1600 / 逻辑 1280×800）的主桌面
视觉落到真机：顶栏、舞台标签行、左窄轨、副驾坞、底栏、舞台文件架。
启动器 / 通知中心 / 控制中心三份设计稿本轮不动。

### 33.2 设计令牌（逻辑 px = 设计稿物理 px ÷ 2）

| 项 | 值 | 落点 |
| --- | --- | --- |
| 底色 / 面板 | `#05080b` / `#0a1015` | `themes/deep-field.toml` `[dark]` |
| 前景 / 静音 / 极弱 | `#d7e3e9` / `#6b808d` / `#3d4f5a` | `Theme.fg` / `muted` / `ghost` |
| 发丝线 / 淡线 | `#202e36` / `#182229` | `Theme.border` / `faint` |
| 信号琥珀 / 数据青 / 告警 | `#ffa028` / `#3fd2c7` / `#ff4d3d` | `accent` / `success` / `danger` |
| 圆角 | 0（切角风格，Slint 无 clip-path） | `Theme.radius` / `radius-sm` |
| 顶栏 / 底栏 / 左窄轨 | 44 / 38 / 33 | `BAR_HEIGHT` / `HUD_STATUS_HEIGHT` / `OBSERVER_STRIP_WIDTH` |
| 副驾坞 | 384 宽，顶 60 / 底 54，右 16 | `copilot_width()` / `copilot_height()` / margins |
| 标签行 / 文件架 | 28 / 28 | `STAGE_TABS_HEIGHT` / `shelf_height()` |

字体：显示层 `Noto Sans CJK SC`（DIN/Avenir 在镜像中不存在），数据层 `IBM Plex Mono`。

### 33.3 改动

- `themes/deep-field.toml`：深色变体换成 DECK 色板（琥珀主信号、青为数据色），
  终端 ANSI 同步；浅色变体只改强调色与语义色。
- `aos-shell-kit/ui/theme.slint`：默认配色对齐 DECK，补 `ghost` / `line-hot` /
  `data-cyan` / `hull`，圆角归零，字号阶梯收敛到 7–16。
- `aos-shell-kit/src/theme.rs`：`OBSERVER_STRIP_WIDTH` 22→33、`STAGE_TABS_HEIGHT`
  38→28、`shelf_height()` 改为 28、`copilot_height()` 改为铺满顶底栏之间。
- `aos-shell-bar/ui/bar.slint`：三区（品牌六边形 Path + DECK//01 + NIGHT WATCH；
  焦点 + 状态 chip；VOL/网络/BT/电量/LINK/时钟遥测簇）。
- `aos-hud/ui/status.slint`：三段底栏（版本/构建/日期 · 智能体场/终端/副驾 · 时间/信号格/链路）。
- `aos-hud/ui/tabs.slint`：编号式标签 + `STAGE / TTY-01`，右端留白给副驾坞。
- `aos-hud/ui/shelf.slint`：方形 `＋`、计数与拖放提示；surface 右侧让出副驾坞。
- `aos-hud/ui/left.slint`：常态 33px 窄轨（竖排 SENSORS、三个工具键、工作区 pips），
  悬停展开原观测卡片；新增 `pick-files` / `pick-agent` / `pick-control` /
  `switch-workspace` 四个回调，由 `LeftApp` 转成 IPC 请求。
- `aos-agent-panel/ui/panel.slint`：副驾坞改版（头 + 引擎四页签 + 任务流 + 三键 +
  授权卡 + 链路 + 2×2 遥测 + 设置 + 引擎输出 + 输入行 + 页脚）。
- `aos-agent-panel/src/main.rs`：坞改为 `TOP|RIGHT|BOTTOM` 锚定，上下留出呼吸间距。

### 33.4 约束与取舍

1. Slint 软件渲染无 `clip-path`：切角用 `Path`（品牌六边形）与直角描边近似，
   不做斜切边框。
2. 设计稿的「工作区小地图」与窗口内读数条属于舞台/应用自身内容，本轮不绘制，
   避免盖住真实窗口；小地图能力后续以独立 surface 实现。
3. 副驾坞的链路节点由 `task-progress` 推导（未开始 → 解析 done → 规划 live →
   执行 live → 回传 done），遥测 2×2 取 `usage.json` 真实行，不造假数据。
4. 设计稿里的 5% 缩放、面包屑路径等纯装饰文案不落真机，保留真实数值。

### 33.5 验证

1. `cargo test -p aos-comp -p aos-shell-kit`：34 + 2 通过。
2. 构建链：rsync → 164 `./build/build-shell.sh` → `bin-new` → 真机安装
   `aos-shell-bar` / `aos-hud` / `aos-agent-panel` → 重启 shell 服务与 `aos-comp`。
3. 真机 `grim` 复核：顶栏三区对齐、左窄轨 33px、标签行 28px、副驾坞
   x≈880..1264 逻辑（物理 1760..2528）、底栏自 y≈762 逻辑起、文件架止于坞左侧。

## 34. M17 外接屏镜像（默认拓扑）

### 34.1 目标与范围

外接屏先做「直接镜像」：已连接的第二块屏整屏显示主屏画面，等比缩放、居中、
含光标 / 弹层 / 工作区动画。扩展模式（每屏独立窗口）本轮不实现，只在配置里
保留入口，切换 UI 后续再做。

现状缺口：`relayout_outputs` 把输出左右排开，`collect_elements` 对第二屏只镜像
星图与顶栏 / 侧轨 / 底栏（`render::mirrored_layer`），窗口不会出现在第二屏，
输入与布局按「扩展」假设。

### 34.2 方案

- **布局**：镜像模式下所有输出虚拟原点重合在 (0,0)。`output_at` 命中第一个
  （主输出），新窗口归属、点击聚焦、绝对设备坐标校准全部自然落在主屏坐标系。
- **渲染**：先把主屏整帧渲染进一张离屏 `GlesTexture`（物理尺寸 = 主屏模式尺寸），
  第二屏只画这一个纹理元素：`scale = min(sec_w/pri_w, sec_h/pri_h)`，居中，
  余下用主题底色填充。相比逐元素换算位置与缩放，弹层、动画、IME 候选窗、
  光标都自动一致。纹理按主屏物理尺寸缓存，尺寸变化时重建。
- **输入**：坐标重合，无需额外映射；`layer_at` 的镜像命中分支只在扩展模式生效。
- **锁屏**：不改现有行为——锁定时每块屏各自渲染自己的锁屏 surface，不走镜像。
- **配置**：`~/.config/aos/display.conf` / `/etc/aos/display.conf` 新增
  `mode = mirror | extend`，默认 `mirror`；`scale` 键保持不变。本轮不提供运行时
  切换入口（不做假接口），改配置后重启合成器生效。

### 34.3 改动清单

1. `crates/aos-comp/src/scale.rs`
   - 新增 `DisplayMode { Mirror, Extend }`（`Default` = Mirror）。
   - 新增 `load_mode()`：复用现有用户 / 系统配置候选路径，读 `mode` 键；
     文件缺失、键缺失或非法值一律回退 Mirror。
   - 新增 `parse_mode()` 纯函数；路径解析抽成 `config_paths()` 供 `from_config` 复用。
2. `crates/aos-comp/src/state.rs`
   - `AosState` 新增 `display_mode: DisplayMode` 与
     `mirror_texture: Option<(GlesTexture, Size<i32, Physical>)>`。
   - `AosState::new` 用 `crate::scale::load_mode()` 初始化。
   - `relayout_outputs`：Mirror 时所有 `position = (0,0)`；Extend 保持
     `stack_positions` 左右排布。
   - `remove_output`：剩余输出不足 2 个时清空镜像纹理，释放显存。
3. `crates/aos-comp/src/render.rs`
   - `OutputRenderElement` 增加 `Texture(TextureRenderElement<GlesTexture>)` 变体。
   - 新增 `update_mirror_texture(state, renderer)`：仅在 Mirror、未锁定、
     `outputs.len() >= 2` 时，按主屏模式物理尺寸建 / 复用纹理，用
     `Transform::Normal` 渲染一帧主屏内容（含光标与调暗遮罩）。
   - `collect_elements` 顶部：Mirror + 非主输出 + 未锁定时直接返回单个镜像纹理元素；
     新增 `mirror_element`，用 `fit_to` 计算居中位置与目标尺寸。
   - 新增 `fit_to(src, dst) -> (Size<Physical>, Point<Physical>)` 纯函数：
     等比缩放、居中、最小 1px。
4. `crates/aos-comp/src/backend/drm.rs`
   - 每帧在截图离屏之后、输出循环之前调用 `render::update_mirror_texture`。
   - `winit` 后端只有单输出，不调用。
5. 单测：`fit_to` 常见比例（放大 / 缩小 / 宽高比不同）与退化尺寸；
   `parse_mode` 缺失 / 合法 / 非法。

### 34.4 约束与取舍

1. 每帧多一次主屏尺寸离屏渲染，仅在两块及以上输出且镜像模式时发生；
   纹理常驻显存，主屏分辨率变化时重建。
2. 第二屏缩放通常不是整数倍，画面有插值柔化，换取不变形与完整画面。
3. 绝对坐标设备（触摸 / VNC 平板）按虚拟桌面并集校准；若第二屏逻辑尺寸大于主屏，
   外接屏边缘的绝对坐标会落到主屏矩形之外。触摸屏支持已从本版本剔除，本轮不处理。
4. 镜像纹理朝向依赖 GL 惯例，若真机出现上下颠倒，改为 `Transform::Flipped180`
   渲染离屏帧（与截图路径 `render_offscreen` 一致）；此点单测覆盖不到，需真机确认。
5. 扩展模式完整实现（窗口跨屏、拖动迁移、按屏工作区）不在本轮；配置里保留
   `mode = extend`，行为沿用当前代码。

### 34.5 验证

1. `cargo test -p aos-comp`（新增 `fit_to` / `parse_mode` 用例）与
   `cargo clippy -p aos-comp -- -D warnings` 通过。
2. 164 构建机 `./build/build-shell.sh` 全量构建通过，产物含新 `aos-comp`。
3. 单输出嵌套回归（Xvfb 2560×1600 + `AOS_SCALE=2` + `--backend winit`）：
   截图与改动前一致，镜像分支不触发（`outputs.len() == 1`）。
4. 双输出画面：QEMU 只有单扫描输出、真机 <device-host> 当前离线，本轮无法真机
   验证；以「代码路径 + 单测 + 单输出回归」交付，并在 `tasks.md` 留真机复核项。
5. 真机恢复后补：插拔外接屏一次 → 第二屏出现完整主屏画面、等比居中不变形、
   光标与顶栏位置一致；拔掉后主屏不受影响；`mode = extend` 回到改动前行为。
6. 虚拟化预检（2026-11-29）：`virtio-gpu-pci,max_outputs=2` 的 guest 能看到
   `card0-Virtual-1/2` 两个 connector，但 QEMU 6.2 的 VNC / GTK 前端只挂第一头，
   第二头始终 `disconnected`、无 EDID 与模式，虚拟机上无法点亮第二屏截图。
7. 镜像纹理朝向已用离屏 EGL 两段渲染验证：`Transform::Normal` 渲主屏纹理 +
   `Flipped180` 输出该纹理，回读标记仍在左上角，确认第二屏不会上下颠倒。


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
| Super+J | 切换分屏方向（横向 / 纵向） |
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

10 个工作区。平铺窗口按当前方向等分（Super+J 切换横向 `Split::Row` / 纵向 `Split::Column`），
浮动窗口居中叠放，全屏窗口独占可用区域。布局结果（尺寸与 `Activated` / `Fullscreen` 状态）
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
- **主题**：`Event::ThemeChanged { dark }` / `Request::ToggleTheme` 走 IPC，
  `Super+Shift+D` 或 IPC 请求触发；合成器把选择持久化到 `$XDG_STATE_HOME/aos/theme`，
  新订阅的 Shell 进程会立即收到当前值。`theme.slint` 的色板由 `dark` 派生，
  各进程只调用 `ui.global::<Theme>().set_dark(...)`，不在 Rust 侧复制颜色。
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


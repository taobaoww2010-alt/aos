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
| HUD | `aos-hud` | layer `top`（左右栏 + 底栏） | eDEX-UI 复刻：SYSTEM / NETWORK / FILESYSTEM + Dvorak 屏幕键盘 | C4 |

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
- 视觉参照 eDEX-UI tron 主题：`#05080d` 底、`#aacfd1` 淡青前景、`#7fe3f0` 青色强调、
  Fira Mono 等宽、1px 细线、四角 L 形角标与网格底纹。色板与装饰组件
  （`CornerBrackets` / `GridBackdrop` / `Scanlines`）集中在 `aos-shell-kit/ui/theme.slint`，
  Rust 侧只用 `aos-shell-kit::theme` 的尺寸与背景色常量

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

- 主题：`aos-shell-kit/ui/theme.slint` 为唯一色板与装饰组件来源，复刻 eDEX-UI tron
  的视觉语言：`#05080d` 底、`#aacfd1` 前景、`#7fe3f0` 青色强调、Fira Mono、
  双层 1px 描边、四角 L 形角标（`CornerBrackets`）、40px 网格（`GridBackdrop`）
  与 CRT 扫描线（`Scanlines`）；并提供派生的浅色色板（`Theme.dark = false`）。
  顶栏工作区是无缝分段格子，启动器 / 通知 / Agent 面板 / 锁屏统一使用
  分段标题、方括号标签、极淡行分隔线与角落角标。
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

- 布局：左栏 300×530（SYSTEM）、右栏 300×530（NETWORK）、底栏 1280×230
  （FILESYSTEM 43% + 键盘 57%），均为 layer `top` 且设置 `exclusive_zone`；
  合成器按 `layer_insets` 收缩可用区，窗口只在中间平铺。
- 配色：单一淡青 `#aacfd1` / 底 `#05080d` / 面板 `#070b10`，取自 tron-disrupted 的
  `colors.rgb` 与 `terminal.foreground/background`。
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

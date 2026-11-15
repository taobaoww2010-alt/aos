# AOS 交互层 Shell 模块架构

版本：0.2
状态：待批准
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

快捷键在焦点路由**之前**处理，由 `keybindings.rs` 拦截：

| 组合 | 动作 |
|---|---|
| Super+Space | IPC 广播 `ToggleLauncher` |
| Super+1..9 | 切工作区 |
| Super+Q | 关闭焦点窗口 |
| Super+L | 启动 `aos-lock` |
| Super+Tab | 焦點栈切换 |

### 6.5 布局

C0 单窗口居中；C1 起支持：平铺（横向等分）、浮动、全屏、最大化。
布局结果以 `Rectangle` 写入每个 toplevel 的 `xdg_toplevel.configure`。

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
- 左：AOS 标识 + 工作区圆点（1..9，高亮当前）
- 中：焦点窗口标题（`SurfaceFocused` 更新）
- 右：时钟（本地时间，每分钟）、音量/网络/电池占位
- 点击工作区圆点 → IPC `SwitchWorkspace`
- 主题常量集中在 `aos-shell-kit::theme`（颜色、圆角、字号、间距）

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
- 解锁：PAM（`pam-client`）或先做密码哈希校验，C3 决定
- 锁定时合成器必须停止向锁屏以下内容发送输入与 frame callback

### 8.5 `aos-agent-panel`（C3）

- layer `overlay`，右侧滑出面板，`keyboard_interactivity = Exclusive`
- 与 `aos-agentd`（Agent 核心进程，独立规格）通过 IPC `AgentPrompt` / `AgentStatus` 交互
- 本进程**不**直接调用 LLM，不直接执行工具，只做展示与输入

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

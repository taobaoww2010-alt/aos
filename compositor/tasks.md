# AOS 交互层实现任务

对应规格：`compositor/spec.md` v0.2
编译环境：164（`<builder-user>@<builder-host>`）

---

## C0：合成器 + 顶栏 + IPC 骨架

### T1 workspace 与工具链

- [x] `compositor/Cargo.toml`：workspace，resolver = "2"，成员 ipc / shell-kit / comp / shell-bar / launcher / notifyd / lock / agent-panel
- [x] `compositor/rust-toolchain.toml`：stable + rustfmt + clippy
- [x] 8 个 crate 的 `Cargo.toml` 与最小入口（库给 `lib.rs`，进程给 `main.rs`）
- [x] `[workspace.dependencies]` 统一版本
- [x] 164 安装 rustup（`--profile minimal`）

验收：`cargo metadata --no-deps` 列出 8 个包。

### T2 `aos-ipc`

- [x] `Event` / `Request` 枚举，`#[serde(tag = "type")]`
- [x] `IpcServer::bind`：创建 `$XDG_RUNTIME_DIR/aos/`，旧 socket 先 unlink
- [x] `poll(&mut self) -> Vec<Request>`：非阻塞 accept、逐行解析、错误只记日志
- [x] `broadcast(&Event)`：写失败即摘除连接
- [x] `IpcClient::connect` + `subscribe(name)`（供 Shell 进程用）
- [x] 单元测试：序列化往返、bind→connect→Request 回读

验收：`cargo test -p aos-ipc`。

### T3 `aos-comp` 协议状态

- [x] `state.rs`：`ClientState`、`AosState::new(&dh)` 初始化
      Compositor / XdgShell / WlrLayerShell / Shm / Seat / Output / DataDevice / SessionLock
- [x] `handlers.rs`：实现并 delegate `CompositorHandler`、`XdgShellHandler`、
      `WlrLayerShellHandler`、`ShmHandler`、`SeatHandler`、`DataDeviceHandler`、
      `SelectionHandler`、`ClientDndGrabHandler`、`ServerDndGrabHandler`、`BufferHandler`
- [x] `commit` 调 `on_commit_buffer_handler`
- [x] `new_toplevel`：Activated + send_configure + 写入 workspace
- [x] `new_layer_surface`：按 layer 记录，bar 用 `Layer::Top`
- [x] SessionLock 只接状态与 delegate，逻辑留 C3

验收：`cargo build -p aos-comp`，无 `unimplemented!()`。

### T4 `aos-comp` 渲染与 winit 后端

- [x] `render.rs`：按规格 §6.2 顺序合成 layer + toplevel，光标最后
- [x] `backend/winit.rs`：`winit::init::<GlesRenderer>()`，窗口尺寸同步
- [x] 每帧对每个 toplevel 调 `send_frames_surface_tree`
- [x] `dispatch_clients` / `flush_clients` 在 `backend.submit` 之前
- [x] `main.rs` 按规格事件循环顺序组装

验收：嵌套窗口打开，背景色正确，无 panic。

### T5 `aos-comp` 输入 / 工作区 / 快捷键

- [x] `input.rs`：焦点栈，按规格 §6.4 优先级解析焦点
- [x] 指针命中测试：layer overlay > layer top > toplevel
- [x] `workspace.rs`：9 个工作区，窗口归属，切换
- [x] `keybindings.rs`：Super+Space / 1..9 / Q / L / Tab
- [x] 焦点变化广播 `SurfaceFocused`，工作区变化广播 `WorkspaceChanged`

验收：键盘能输入到终端窗口；Super+1..9 切换后窗口显示/隐藏正确。

### T6 `aos-shell-kit`

- [x] `platform.rs`：`MinimalSoftwareWindow` + `Platform` 实现（`duration_since_start`、`create_window_adapter`）
- [x] `surface.rs`：连接 Wayland、创建 layer surface、configure/ack
- [x] `shm.rs`：`memfd_create` + mmap 双缓冲，`wl_shm` pool 管理
- [x] `paint.rs`：`draw_if_needed` → 写 shm → attach/damage/commit
- [x] `event.rs`：`ShellEvent` 定义与分发；Wayland 指针/键盘 → Slint `WindowEvent`
- [x] `theme.rs`：颜色、圆角、字号、间距常量
- [x] `run<T: ShellApp>()` 组装 calloop 主循环

验收：一个最小程序能显示纯色 layer surface 并在 bar 位置出现。

### T7 `aos-shell-bar`

- [x] `ui/bar.slint`：左标识/工作区点、中标题、右时钟
- [x] `build.rs` 编译 slint
- [x] 订阅 IPC：`WorkspaceChanged`、`SurfaceFocused`
- [x] 点击工作区点发 `SwitchWorkspace`
- [x] 时钟每分钟刷新（Slint Timer）

验收：bar 出现在顶部 40px，时钟正确，工作区点高亮跟随切换。

### T8 IPC 联通

- [x] `aos-comp/src/ipc_bridge.rs`：启动 `IpcServer`，主循环 `poll()`
- [x] 处理 `SwitchWorkspace` / `CloseSurface` / `Subscribe`
- [x] 退出时清理 socket 文件

验收：bar 点击能切工作区；`echo '{"type":"SwitchWorkspace","index":2}' | nc -U $XDG_RUNTIME_DIR/aos/ipc.sock` 生效。

### T9 静态检查

- [x] `cargo fmt --all`
- [x] `cargo clippy --workspace --all-targets -- -D warnings` 清零

### T10 C0 冒烟

- [x] 164 上依次启动 comp / bar / weston-terminal
- [x] 检查规格 §11 的五条标准
- [x] 记录 bar 截图

### T11 归档

- [x] 单次 commit，不改 `os/`，`VERSION` 不变

---

## C1：裸机后端与会话化

- [x] `backend/drm.rs`：udev + libseat + GBM + EGL，多输出
- [x] `wl_output` / `xdg_output` / 分数缩放
- [x] systemd user units：`aos-comp`（Type=notify）、`aos-shell-bar`、`aos-shell.target`
- [x] `aos-session` 从 sway 切到 systemd target（保留 sway 回退）
- [x] 解决 qcow2 生成阻塞（164 上开 Fedora 44 KVM 跑 bootc-image-builder）

## C2：启动器与通知

- [x] `aos-launcher`：`.desktop` 扫描、搜索、键盘导航、Esc 释放键盘
- [x] `aos-notifyd`：`zbus` 实现 `org.freedesktop.Notifications`、弹窗栈、历史、`CloseNotification`
- [x] 通知卡片样式进 `aos-shell-kit::theme`

## C3：锁屏、Agent 面板、截图

- [x] `aos-lock`：`ext-session-lock-v1` 客户端、PAM 解锁
- [x] 合成器侧锁定时屏蔽输入与 frame callback
- [x] `aos-agent-panel`：IPC `AgentPrompt` / `AgentStatus`，右侧面板
- [x] 截图：`zwlr_screencopy_v1` 或 `ext_image_copy_capture_v1`
- [x] 剪贴板历史（`wl_data_device` + 持久化）

## C4：打磨

- [x] 工作区切换动画
- [x] 多显示器与输出热插拔
- [x] 主题切换（明/暗）
- [x] 无障碍（`wlr_foreign_toplevel` 供任务切换器）
- [x] 性能：damage 局部上传、Slint GL 渲染评估

---

## 执行顺序（C0）

T1 → T2 → T3 → T4 → T5 → T6 → T7 → T8 → T9 → T10 → T11

T6 是风险最高的一环，建议 T4 完成后先用 30 行最小样例验证
「Slint 软件渲染 → shm → layer surface」通路，再展开 T6 完整实现。

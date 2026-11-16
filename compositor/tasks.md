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

### T19 主题与交互对齐（eDEX-UI + Omarchy）

- [x] `aos-shell-kit/ui/theme.slint`：eDEX-UI tron 色板、Fira Mono、尺寸常量
- [x] `aos-shell-bar/ui/bar.slint`：`//AOS` 标识、01..10 方框工作区、`::` 标题、`[ HH:MM ]`
- [x] `aos-shell-kit::theme` 背景色改为 `#05080d`
- [x] `workspace.rs`：10 工作区、横向/纵向平铺、浮动、全屏、移窗、交换、点击抬升
- [x] `keybindings.rs`：Omarchy 键位（Return/Space/W/T/F/J/数字方向/Tab/Alt+Tab/Ctrl+Alt+Del）
- [x] `input.rs`：焦点路由、configure 尺寸下发、Super+滚轮切工作区、`AOS_TERMINAL`
- [x] 164 Xvfb 验证：双窗口分屏、全屏、工作区切换、移窗、浮动、关闭

验收：顶栏呈现 eDEX-UI 风格；Omarchy 键位可用。

---

## C1：裸机后端与会话化

详细设计见 `spec.md` §14。当前 C0 之外均未实现，以下按顺序执行。

### T12 构建环境与依赖

- [x] 164 安装 `libudev-dev libseat-dev libgbm-dev libegl-dev libdrm-dev libinput-dev libxkbcommon-dev`（libseat 还要求 `libsystemd-dev`）
- [x] `compositor/Cargo.toml` 打开 smithay 的 `backend_drm/backend_gbm/backend_egl/backend_libinput/backend_udev/backend_session_libseat`
- [x] `aos-comp` 增加 `sd-notify`

验收：`cargo build -p aos-comp` 通过。

### T13 输出协议与状态改造

- [x] `state.rs` 增加 `output_manager_state`、`fractional_scale_state`、`outputs: Vec<OutputEntry>`
- [x] `add_output` / `remove_output` / 主输出尺寸更新，广播 `OutputResized`
- [x] `handlers.rs` 实现 `OutputHandler` + `delegate_output!`
- [x] `handlers.rs` 实现 `FractionalScaleHandler`，`set_preferred_scale(1.0)`

验收：winit 路径下 `wayland-info` 能看到 `wl_output` / `zxdg_output_manager_v1`。

### T14 `backend/drm.rs`

- [x] `LibSeatSession::new` + `LibSeatSessionNotifier` 入 calloop
- [x] `UdevBackend` 设备发现与 `Added/Removed` 热插拔
- [x] `DrmDevice` + `GbmDevice` + EGL/Gles 初始化
- [x] 每个 CRTC 建 `Output` + `DrmCompositor`，登记到 `AosState`
- [x] 渲染循环：collect 一次 → 逐输出 `render_frame` / `queue_frame` / `commit_frame`
- [x] 会话 Disable/Enable 暂停与恢复
- [x] 无连接输出时告警但不退出

验收：`cargo build` 通过；164 上运行出现「未发现已连接输出」且不崩溃。

### T15 裸机输入

- [x] `libinput` + `LibinputSessionInterface` 接入 calloop
- [x] 键盘 / 指针移动 / 按键映射到现有 `input.rs`
- [x] 新增 `input::on_pointer_axis`

验收：winit 路径回归不受影响；DRM 路径编译通过。

### T16 主程序后端选择

- [x] `main.rs` 支持 `--backend winit|drm`，默认按 `WAYLAND_DISPLAY` 判断
- [x] 现有 winit 主循环整体移入 `backend::winit::run`
- [x] DRM 路径 socket 名固定 `wayland-1`，就绪后 `sd_notify(READY=1)`

验收：winit 冒烟与 C0 一致；`--backend drm` 可启动到告警。

### T17 systemd user 会话

- [x] `os/rootfs/usr/lib/systemd/user/aos-comp.service`（Type=notify）
- [x] `os/rootfs/usr/lib/systemd/user/aos-shell-bar.service`（After/Requires aos-comp）
- [x] `os/rootfs/usr/lib/systemd/user/aos-shell.target`
- [x] `aos-session` 改为 `systemctl --user --wait start aos-shell.target`，保留 sway 回退

验收：`systemd-analyze verify --user` 无 error。

### T18 C1 验证与归档

- [x] 164 上 fmt / clippy / build / test 全绿
- [x] winit 冒烟回归
- [x] 记录 DRM 失败路径日志
- [x] 单次 commit

## C2：启动器与通知

- [x] `aos-launcher`：`.desktop` 扫描、搜索、键盘导航、Esc 释放键盘
- [x] `aos-notifyd`：`zbus` 实现 `org.freedesktop.Notifications`、弹窗栈、历史、`CloseNotification`
- [x] 通知卡片样式进 `aos-shell-kit::theme`
- [x] 单次 commit

## C3：锁屏、Agent 面板、截图

- [x] `aos-lock`：`ext-session-lock-v1` 客户端、PAM 解锁
- [x] 合成器侧锁定时屏蔽输入与 frame callback
- [x] `aos-agent-panel`：IPC `AgentPrompt` / `AgentStatus`，右侧面板
- [x] 截图：`zwlr_screencopy_v1` 或 `ext_image_copy_capture_v1`
- [x] 剪贴板历史（`wl_data_device` + 持久化）

## C4：打磨

- [x] 工作区切换动画（220ms ease-out 横向滑动，旧工作区同步收 frame callback）
- [x] 多显示器与输出热插拔（输出从左到右排布，窗口/layer 归属输出，移除时迁回主输出）
- [x] 主题切换（明/暗：`Super+Shift+D`、IPC `ToggleTheme`、`Event::ThemeChanged`、状态持久化）
- [x] 无障碍（`ext-foreign-toplevel-list-v1` 供任务切换器）
- [x] 性能：damage 局部上传（winit 用 `OutputDamageTracker`，DRM 用 `DrmCompositor`）、
      Slint GL 渲染评估（结论：继续软件渲染，见 spec §8.7）

## C4：eDEX-UI 2.2 复刻（tron-disrupted + Dvorak）

- [x] `aos-hud` crate：左栏 SYSTEM、右栏 NETWORK、底栏 FILESYSTEM + 屏幕键盘
- [x] 合成器 layer 独占区（`exclusive_zone` → insets → 自定义 layer 尺寸/原点）
- [x] Dvorak 键位 + Shift / Caps 状态机，点击经 IPC 注入焦点窗口
- [x] 合成器指针修复：`pointer.motion` 传 surface 原点、每批事件补发 `pointer.frame()`
- [x] 嵌套后端在无 WM 的 X11（Xvfb）下主动 `XSetInputFocus`，物理键盘可用
- [x] systemd 单元 `aos-hud-bottom|left|right.service`（底栏先起）
- [x] 164 Xvfb 验证：点击 A / BACK / SPACE / ENTER / Shift+`;` 均正确注入

## C5：系统镜像交付（已落地）

- [x] `build/build-shell.sh`：release 构建 7 个 Shell 二进制到 `build/shell/`
- [x] `build/build-image.sh` 默认先构建 Shell；`.dockerignore` / 同步脚本排除大目录与产物
- [x] `os/Containerfile`：安装二进制、建 `/usr/bin` 软链、enable `aos-firstboot`
- [x] greetd 会话入口改绝对路径；`aos-session` 用 `/usr/bin/dbus-run-session`
- [x] `aos-shell.target` 加 `BindsTo=aos-comp.service`，合成器退出即回登录界面
- [x] `aos-firstboot` 首次启动创建演示用户 `aos/aos`
- [x] 包清单补 `dbus-daemon`（提供 `dbus-run-session`）
- [x] 镜像验证：二进制/动态库/单元语法/greetd 配置/首次启动单元

---

## 执行顺序（C0）

T1 → T2 → T3 → T4 → T5 → T6 → T7 → T8 → T9 → T10 → T11

T6 是风险最高的一环，建议 T4 完成后先用 30 行最小样例验证
「Slint 软件渲染 → shm → layer surface」通路，再展开 T6 完整实现。

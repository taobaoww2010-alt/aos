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
- [x] `aos-shell-kit::theme` 背景色改为 `#0d1015`（tron-disrupted 采样色板）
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

## M2：系统控制中心（P0-2，详细设计见 `spec.md` §18）

### T20 aos-ipc 系统控制协议

- [x] `WifiNetwork` / `BluetoothDevice` 结构
- [x] `Event`：AudioChanged / NetworkChanged / BluetoothChanged / BatteryChanged /
      BrightnessChanged / WifiList / BluetoothDevices / SystemNotice
- [x] `Request`：QuerySystem / ToggleControlCenter / SetVolume / ToggleMute / ToggleMicMute /
      SetBrightness / WifiSetEnabled / WifiScan / WifiConnect / WifiDisconnect /
      BluetoothSetEnabled / BluetoothScan / BluetoothToggleDevice / SetPowerProfile / PowerAction
- [x] `proto.rs` 往返单测

验收：`cargo test -p aos-ipc` 通过（13 项）。

### T21 aos-comp 系统后端线程

- [x] `system.rs`：`SystemSnapshot`、`SystemBridge::start()`、后台线程 `recv_timeout(3s)`
- [x] `run_timeout` 2s 超时保护
- [x] 读取：wpctl / nmcli / bluetoothctl / upower / brightnessctl / powerprofilesctl
- [x] 写入：音量、静音、麦克风、亮度、Wi-Fi 开关/连接/断开、蓝牙开关/配对/连接、
      电源模式、电源动作
- [x] `state.rs` 增加 `system`、`control_center` 字段
- [x] `ipc_bridge::poll` 接入 `system::poll` 与新请求；`Subscribe` 补发快照

验收：`cargo build -p aos-comp`，无新增外部依赖。

### T22 aos-control overlay

- [x] 新 crate `aos-control`（Cargo.toml / build.rs / main.rs / ui/control.slint）
- [x] 五页签：音频 / 网络 / 蓝牙 / 显示 / 电源
- [x] 音量/亮度分段条（20 格 × 5%，点击跳转）、按钮步进
- [x] Wi-Fi 列表、密码输入、连接/断开
- [x] 蓝牙设备列表与配对/连接
- [x] 电源动作二次确认
- [x] `N/A` 降级、Esc 退出、`1..5` 切换

验收：1024×768 下布局完整，操作只发 IPC。

### T23 顶栏状态区

- [x] `bar.slint`：VOL / NET / BT / BAT / AGT / UPD 状态区
- [x] `main.rs`：`open-control` 回调与四类状态事件
- [x] 不可用子系统隐藏图标

验收：状态随事件更新，点击打开控制中心。

### T24 快捷键与打包

- [x] `Super+E` → `Action::ControlCenter`
- [x] `launch.rs`：`AOS_CONTROL`、toggle / reap
- [x] `build-shell.sh`、`os/Containerfile` 加入 `aos-control`

验收：release 产物包含 `aos-control`。

### T25 M2 验收

- [x] 164：fmt / clippy / test / release build
- [x] 灰度部署到 164 VM（`/tmp` + drop-in）
- [x] VNC：打开/切页/关闭、Wi-Fi 开关、以太网信息、N/A 降级
- [x] 更新 `ROADMAP.md` 并输出 M2 摘要

验收记录（2026-11-16，164 VM）：
- `Super+E` 与顶栏 `ETH` 状态格均可打开；`1..5` 切页；`esc` 退出；点遮罩关闭
- 网络页：`nmcli radio wifi` 在 on/off 间同步切换，状态提示「WI-FI 已关闭/已开启」；
  以太网 `ETH`、IP `10.0.2.15` 正确
- 音频 / 亮度 / 蓝牙 / 电池：VM 无对应硬件，显示 `N/A` 且顶栏隐藏图标，无崩溃
- 电源页：REBOOT 首次点击仅提示「再次点击确认」，未执行

### T26 底栏文件浏览器（M3 第一批 UI）

- [x] 新增 `files.rs`：目录读取（目录优先、隐藏 dotfile、`..` 上级）、文本 96KB/60 行预览、PNG/JPEG 缩放预览、媒体扩展识别
- [x] `bottom.slint`：移除 Dvorak 屏幕键盘，左侧改为目录列表（路径、页码、翻页），右侧改为 PREVIEW
- [x] `BottomApp`：点击目录进入、点击文件选中预览、翻页、空目录/二进制/解码失败提示
- [x] 音视频：面板内不播放，显示类型/大小/播放器并提供「OPEN IN PLAYER」，经 `Request::Launch` 启动 mpv / gst-play / gst-launch
- [x] 164 VM 验收：目录导航、翻页（16 项 → 1/2 页）、文本预览、PNG 预览、MP3 占位与播放器检测

验收记录（2026-11-16，164 VM，1024×768）：

- `/var/home/aos` → `demo` 进入正常，`..` 返回上级正常
- `readme.txt` 显示 4 行文本，底部 `TEXT 72B`
- `sample.png` 等比缩放显示，底部 `IMAGE 1024 x 768 64K`
- `song.mp3` 显示 `MEDIA FILE` 与 `OPEN IN PLAYER`，底部 `AUDIO 64K gst-launch-1.0`
- 16 项目录分 2 页，`^`/`v` 按钮按页首/页尾禁用

### T27 左栏代理星座 + 知识流原型（M3 UI）

- [x] `left.slint` 重写：去掉 SYSTEM / NETWORK 列表，改为 L0 光晕 / L1 图表 / L2 点击浮层三层信息密度
- [x] 星座：4 个静态星点（运行 / 等待 / 风险 / 休眠），呼吸光晕、上下文外环、协作点线；点击星点展开详情
- [x] 知识流：W / D / S 三个源 → 生长球，粒子沿点线流动，红色表示可疑来源；球体呼吸 + 冲突红环
- [x] L2 浮层：任务文本、TASK / TOKENS 刻度环、四轴性格雷达、FS / NET / EXEC 权限徽标；点空白或 X 收起
- [x] 底部两个合成仪表弧（CPU+MEM / DISK+NET），只有刻度与指针，无数字、无列表
- [x] Rust：`sysinfo` 精简为 CPU / 内存 / 磁盘比例与主机信息，`network` 精简为收发速率；`LeftApp` 每秒刷新
- [x] 164 VM 验收：星座可见并有呼吸、点击 ATLAS 展开、点空白收起、知识流粒子、仪表指针在弧内

验收记录（2026-11-16，164 VM，1024×768）：

- 左栏 340×498：标题 / 主机 / 时钟正常，4 个星点状态色与标签清晰
- 点击 ATLAS（85,130）展开浮层：ORCHESTRATOR、RUNNING · 72% CTX、TASK 64%、TOKENS 41%、雷达与权限徽标完整
- 点击浮层外（300,500）收起，回到星座视图
- 知识流三条点线汇聚到球体，粒子连续流动；底部 CORE / I/O 指针分别落在 0.3 与 0.5 附近

### T28 智能体资讯守护进程 v0（M7 后端）

- [x] 新增 crate `aos-agentd`（headless，无 UI、不接 IPC）
- [x] `config.rs`：`agents.json`（`poll_seconds` + 人格四轴 / 话题 / 资讯源），文件缺失时生成示例
- [x] `feed.rs`：JSON Feed → RSS/Atom → 纯文本三级解析，处理 CDATA / 常见实体 / HTML 清洗，摘要截断 280 字
- [x] `score.rs`：兴趣决定相关门槛、信任决定来源门槛、风险放宽两者；输出「接受 / 隔离」
- [x] `store.rs`：链接或规范化标题去重，同键不同摘要判冲突；FNV-1a 生成条目 id；`knowledge.jsonl` 追加
- [x] `main.rs`：`--config` / `--state-dir` / `--once`；按 `rhythm` 缩放轮询间隔；原子写 `field.json`
- [x] 单元测试 21 项（解析 / 评分 / 去重冲突 / 快照 / 端到端）
- [x] 164 构建机：fmt / workspace clippy / test / 单轮端到端

验收记录（2026-11-17，164 构建机）：

- 示例两智能体：`atlas` 收到 3 条 → 接受 1、重复 1、隔离 1；`scout` 来源 trust 0.2 → 2 条全部隔离
- `knowledge.jsonl` 仅含接受条目；`field.json` 显示 `state=active/idle`、`knowledge=1/0`、`quarantined=1/2`
- 未做：IPC / 左栏接入 / systemd 单元 / 镜像打包（后续）

### T29 aos-agentd 部署与打包（M7）

- [x] `os/rootfs/usr/lib/systemd/user/aos-agentd.service`：user 服务，`PartOf=aos-shell.target`，失败 5s 重启
- [x] `aos-shell.target` 的 `Wants` / `After` 加入 `aos-agentd.service`
- [x] 配置优先级：`~/.config/aos/agents.json` → `/etc/aos/agents.json` → 生成示例
- [x] 镜像内置 `/etc/aos/agents.json` 与 `/etc/aos/agents/notes.txt`（atlas / scout / maker 三智能体示例）
- [x] `build/build-shell.sh` 与 `os/Containerfile` 加入 `aos-agentd`
- [x] 164 构建机：fmt / clippy / test / release + `systemd-analyze verify`

验收记录（2026-11-17，164 构建机）：

- `systemd-analyze verify --user` 语法通过（构建机没有 `/usr/libexec/aos`，真实单元仅报可执行文件缺失；替换 `ExecStart=/bin/true` 后 exit 0）
- `build/build-shell.sh` 输出 12 个二进制，含 `aos-agentd`
- 镜像示例配置单轮：atlas 3 条（含 LWN 线上源 1 条）、scout 1 条、maker 3 条；`field.json` 三者均 `state=active`
- 仍无 UI / IPC：左栏接入留待后续

### T32 M7 Agent 用量、懒安装与 Quake 控制台

- [x] `aos-agentd/src/usage.rs`：探测 `opencode` 是否在 PATH（AOS 只集成 OpenCode）
- [x] 会话用量：优先 `opencode debug paths db` 定位 SQLite，读 `session_message`（新）或 `message`（旧）里的 tokens / cost；失败回退 `~/.local/share/opencode/storage` 的 JSON 存储
- [x] 账号：`~/.local/share/opencode/auth.json` 存在时显示 `LOCAL AUTH`；OpenCode 无统一额度，QUOTA/RESET 写 `N/A`
- [x] 首启选择：读 `$XDG_CONFIG_HOME/aos/welcome.json`（回退 `~/.config/aos/welcome.json`），写入 `usage.json.selected`
- [x] 原子写 `<state>/agents/usage.json`；agentd 启动即刷新，之后每 60 秒刷新
- [x] 懒安装：`aos-agentd --install opencode`，优先 npm 全局，失败回退 `~/.local`，缺 npm 时用 mise 装 Node LTS，离线提示联网
- [x] `aos-agent-panel`：新增 USAGE 区块，5 秒读 `usage.json`，显示 AGENT / ACCOUNT / TOKENS / QUOTA / RESET / LAST，TOKENS 行追加本地花费，缺失时显示安装命令
- [x] 合成器：`Super+~` / `Super+Shift+~` 触发 Quake，窗口标记为浮动置顶、整宽 45% 高度
- [x] `AOS_QUAKE_TERMINAL` 覆盖下拉终端命令，默认 `foot --app-id=aos-quake`；再次按键杀死进程关闭
- [x] 单元测试：token/cost 解析、旧版 JSON 扫描、welcome 选择、面板聚焦逻辑

验收记录（2026-11-17，164 构建机 + 灰度 VM）：

- 构建机：fmt / clippy（`-D warnings`）/ workspace test 通过（agentd 全部通过）；`build-shell.sh` 19 个二进制
- VM `/tmp` 热部署 `aos-comp`、`aos-agent-panel`、`aos-agentd`，comp drop-in 注入 `AOS_AGENT_PANEL` 与 `AOS_QUAKE_TERMINAL`
- 面板截图 `build/output/m7-opencode-panel.png`：`OPENCODE · READY`、`TOKENS 205 · 3 SESS · $0.01`、`QUOTA/RESET N/A`、`LAST 2026-11-17 06:33`
- 替身 `opencode` + `sqlite3` 验证 SQLite 路径：`usage.json.selected=opencode`、`sessions=3`、`tokens=205`、`cost_usd=0.0142`
- Quake：`Super+~` 拉起 foot，日志 `Quake 控制台窗口 id=3`；输入 `echo quake-ok` 正常；再次按键日志 `关闭 Quake 控制台`
- 未做：资讯流接入左栏

### T33 M7 崩溃诊断与 Skills 仓库

- [x] 新增 crate `aos-crash`：`list [--json]` / `diagnose [PID|序号] [--ai]` / `latest [--json]`
- [x] `coredumpctl list` 解析兼容 systemd 259 的末尾 core 大小列；信号按名称或数字解释
- [x] 报告写入 `<state>/crash/crash-<时间>-<pid>.md`，原子更新 `latest.json`
- [x] 报告内容：信号解释、`coredumpctl info`、`rpm -qf`、内核版本、最近更新、排查建议
- [x] `--ai`：读取 `welcome.json` 选择的 Agent，仅支持 `opencode run`，报告作为提示词参数传入
- [x] Agent 面板新增 `CRASH` 行（信号 + 可执行文件名），USAGE 区块高度 196px
- [x] 新增 crate `aos-skills`：`list` / `install <name> [--opencode]` / `new <app|plugin|theme> <name>` / `path` / `doctor`
- [x] 内置技能仓库 `skills/`：`aos-app`（Slint 应用与普通应用）、`aos-plugin`（Shell 插件）、`aos-theme`（Theme 色板与明暗）
- [x] 安装目标 `~/.local/share/aos/skills/<name>`；存在 `~/.config/opencode` 或显式 `--opencode` 时链接到 `~/.config/opencode/skills`
- [x] 打包：`build-shell.sh` 加入两个二进制；`os/Containerfile` 软链并复制 `skills/` 到 `/usr/share/aos/skills`；`menu.toml` 增加 `CRASH REPORT` / `SKILLS`
- [x] 单元测试：coredumpctl 行解析（含 SIZE 列）、信号分类、选择逻辑、frontmatter、目录扫描、复制、模板

验收记录（2026-11-17，164 + 灰度 VM）：

- 164：fmt / clippy（`-D warnings`）/ workspace test 全绿（aos-crash 5 项、aos-skills 4 项）；`build-shell.sh` 18 个二进制
- VM 触发 `kill -SEGV`：`aos-crash list` 显示 `299147 SEGV present /usr/bin/bash`；`diagnose` 产出报告与 `latest.json`；`--ai` 在未选 Agent 时输出跳过提示
- 面板截图 `build/output/m7-crash-panel2.png`：`CRASH  SIGSEGV · bash` 完整显示
- [x] `aos-skills list` 显示三份内置技能；`install aos-theme` 写入用户目录并在 list 中标记 `user`；`new plugin demo-plugin` 生成 SKILL.md 与 assets/
- [x] `doctor` 输出 OpenCode 技能目录（`~/.config/opencode/skills`）状态
- [x] 未做：未重建镜像（二进制与 skills 已进入构建脚本/Containerfile，随下次镜像验证）

### T34 M7 真实对话后端与用量数据（OpenCode）

- [x] 协议：新增 `Request::AgentReply` / `Event::AgentReply`，合成器广播，面板追加 `::` 消息
- [x] 新增 crate `aos-agent-chat`：订阅 `AgentPrompt`，解析首启选择，回退到第一个已安装 CLI
- [x] CLI 参数映射：仅 OpenCode `run <prompt>`（AOS 只集成 OpenCode）
- [x] 独立线程执行，主循环不阻塞；同一时间只处理一条提示词，忙时立即回提示
- [x] 退出码非 0、空输出、启动失败均转为 `:: 调用失败/没有返回内容`
- [x] 状态机：`BUSY` → `READY` / `ERROR`，详情显示在面板顶部
- [x] `aos-shell.target` 增加 `aos-agent-chat.service`；`build-shell.sh` 与 `Containerfile` 打包
- [x] 额度：OpenCode 无统一额度接口，QUOTA/RESET 保持 `N/A`；删除 Claude OAuth 额度与 `quota.json` 缓存
- [x] 单元测试：CLI 参数映射、AgentReply 协议往返

验收记录（2026-11-17，164 + 灰度 VM）：

- 164：fmt / clippy（`-D warnings`）/ workspace test 全绿；`build-shell.sh` 19 个二进制
- VM 替身 `opencode` 脚本 + 临时 `aos-agent-chat` 服务：面板输入 `hello` → 日志 `收到提示词 len=5`、`Agent 回复已转发`，截图 `build/output/m7-opencode-chat.png` 显示 `> hello` / `:: FAKE-OPENCODE: hello`，状态 `READY`
- VM 替身 `opencode debug paths db` + `sqlite3`：`usage.json` 得 `sessions=3`、`tokens=205`、`cost_usd=0.0142`，面板 TOKENS 行 `205 · 3 SESS · $0.01`
- 首启向导只显示 `AGENT OPENCODE`，截图 `build/output/m7-opencode-welcome.png`
- 替身脚本、临时 HOME 与临时服务已清理；真实 OpenCode 账号与数据库需登录后复验
- 未做：真实 provider 额度（OpenCode 无统一接口）；资讯流 UI

### T35 M7 资讯流接入左栏

- [x] `field.json` 每个智能体增加性格四轴（interest / trust / rhythm / risk）与最近 5 条知识 `recent`
- [x] `last_item` 在重启后从知识库最近条目回填，不再依赖本轮统计
- [x] 新增 `aos-hud/src/agents.rs`：解析快照并映射为左栏 `Agent`（状态色、星点半径、CORPUS / RELEV.）
- [x] 左栏每 2 秒读 `<state>/agents/field.json`，按 `updated_at` 变化重绘；缺失或损坏时保留演示星座
- [x] 知识流右上角显示 `N IN · Q Q`，底部显示最新条目标题与 `来源 · 智能体 · 相关性`
- [x] 详情浮层使用真实性格雷达与最近条目，环标签改为 `CORPUS` / `RELEV.`
- [x] 单元测试：星座映射与最新资讯、空快照/损坏内容回退

验收记录（2026-11-17，164 + 灰度 VM）：

- 164：fmt / clippy（`-D warnings`）/ workspace test 全绿（aos-hud 2 项新测试）；`build-shell.sh` 19 个二进制
- VM 热部署 `aos-agentd` 与 `aos-hud`，用真实配置（ATLAS / SCOUT / MAKER）与 `/etc/aos/agents/notes.txt` 摄入
- 左栏截图 `build/output/m7-feed-hud.png`：三颗星点、`4 IN · 6 Q`、`编译期优化：增量构建与缓存` / `local-notes · MAKER · 25%`
- 详情截图 `build/output/m7-feed-detail.png`：ATLAS · RUNNING · 5% CTX、当前任务 `Wayland 合成器性能调优`、CORPUS 5% / RELEV. 25%、真实性格雷达
- 未做：真实镜像重建（`/etc/aos/agents/notes.txt` 与二进制随下次镜像生效）

### T30 更新与固件（M4 / P0-6）

- [x] 新增 crate `aos-update`：`status|check|upgrade|rollback|channel|firmware`，全部走外部 `bootc` / `fwupdmgr`，不引新依赖
- [x] 通道持久化 `/etc/aos/update-channel`（stable / edge）；切换时按当前镜像引用换 tag 并 `bootc switch`
- [x] `check` 结果缓存 `/var/lib/aos/update-status.json`（0644），供用户会话读取，避免桌面反复访问镜像仓库
- [x] systemd `aos-update-check.service` + `.timer`（开机 5 分钟后、每 24h，随机延迟，Persistent）
- [x] IPC：`Event::UpdateStatus { available, version, channel }`
- [x] `system.rs`：后台线程每 10 分钟执行 `aos-update status --json`，变化时广播；`bootc` 缺失时静默降级
- [x] 顶栏 `UPD` 徽标绑定 `update-available`，徽标文字带版本号
- [x] `fwupdmgr`：`aos-update firmware status|update`；镜像加入 `fwupd`
- [ ] 真机 / VM 验收：升级 → 重启 → 回滚（需可用的镜像仓库，留待发布前）

### T31 安全默认值（M4 / P0-7）

- [x] 新增 crate `aos-security`：`status`、`ssh on|off|status`、`sudo 15m|1h|1d|permanent|off|status`、`firewall status`
- [x] 非 root 自动 `sudo` 重执行；非 TTY 用 `sudo -n`，桌面会话调用失败立即返回提示
- [x] SSH 开启：写 `/etc/ssh/sshd_config.d/90-aos.conf`（禁密码 / 禁 root / 仅公钥 / MaxAuthTries 3 / MaxStartups 3:30:10 / LoginGraceTime 20），`sshd -t` 校验后 `systemctl enable --now sshd`，并放行 firewalld `ssh` 服务
- [x] SSH 关闭：停用 sshd 并收回防火墙放行（保留配置文件）
- [x] 定时免密 sudo：`/etc/sudoers.d/90-aos-timed`（`visudo -cf` 校验）+ `/etc/aos/sudo-grant.json`，用 `systemd-run --on-active` 到期撤销；`off` 立即撤销
- [x] 镜像默认：`firewalld` 启用，`/etc/firewalld/zones/public.xml` 不开放任何服务（默认拒绝入站）；`sshd` 默认不 enable
- [x] 控制中心新增 SECURITY 页：SSH 一键开关、firewalld 状态、免密 sudo 到期时间
- [x] IPC：`Event::SecurityChanged`、`Request::QuerySecurity`、`Request::SetSsh`
- [x] `system.rs`：每 15 秒读 `aos-security status --json`；SSH 操作走 `aos-security ssh on|off`
- [x] 安装默认 LUKS：M6 安装器已提供交互勾选与无人值守 `--encrypted`，随 ISO 实装验收
  - 2026-11-20 实装：`AUTOMATED=1 USER=aos LUKS=aos2026` 产出加密 ISO，全新 24G 磁盘无人值守安装
    → 重启进入 `Please enter passphrase` → 输入口令解锁 → 登录 → AOS 桌面 + 首启向导；
    截图 `build/output/iso-luks-install.png`、`iso-luks-unlock.png`、`iso-luks-desktop.png`

验收记录（2026-11-17，164 构建机 + 灰度虚拟机）：

- 构建：`cargo fmt --all --check`、workspace clippy `-D warnings`、`cargo test --workspace` 全部通过；`build-shell.sh` 产出 14 个二进制
- 镜像：`127.0.0.1:5000/aos/os:nightly-20261117` 构建并推送；`verify-image.sh` 确认 14 个二进制依赖齐全、`90-aos.conf` / `public.xml` / `update-channel` 存在、`sshd` 默认未启用、`firewalld.service` 与 `aos-update-check.timer` 已启用
- 单元文件：`systemd-analyze verify` 通过；`public.xml` XML 解析通过；`sshd -t` 与 `visudo -cf` 片段校验通过
- 灰度 VM（热部署到现有镜像）`sshd -T`：`passwordauthentication no`、`permitrootlogin no`、`maxauthtries 3`、`maxstartups 3:30:10`、`logingracetime 20`
- 灰度 VM：`aos-security ssh off` → sshd inactive；`ssh on` → active（加固 + 防火墙放行）；`sudo 15m` 排程 `aos-sudo-expire.timer`，`sudo -n true` 成功，`sudo off` 后重新要求密码
- 灰度 VM：`aos-update status --json` 正确解析 bootc `status.booted`（版本 0.1、镜像引用），无 bootc 时降级；非 root `check` 明确提示需要 root；检查定时器仓库不可达时写入 `error` 不崩溃
- 顶栏 `UPD 0.1` 徽标与控制中心 SECURITY 页实测通过，截图 `build/output/m4-update-badge.png`、`build/output/m4-security-panel.png`
- 未覆盖：firewalld 实际端口扫描（现有 VM 未装 firewalld 且 `/usr` 只读），随新镜像首次启动复验；真实升级 / 回滚需要可用 registry 与重启

### T32 命令注册表与 aos-menu（M5 / P0-8）

- [x] 新增 `aos-menu` crate：`Cargo.toml` / `build.rs` / `src/main.rs` / `src/registry.rs` / `ui/menu.slint`
- [x] 注册表 `os/rootfs/etc/aos/menu.toml`：INSTALL / SETUP / UPDATE / TRIGGER 四组
- [x] 无新增外部依赖：自研 TOML 子集解析（表头、字符串、单引号字面量、字符串数组），内置默认注册表
- [x] overlay：全屏遮罩 + 760×470 面板，eDEX 细线风格；`1..4` 切组、`↑↓` 选择、`Enter` 执行、`Esc` 关闭
- [x] 命令统一走 IPC：`Launch` / `ToggleLauncher` / `ToggleControlCenter` / `ToggleAgentPanel` / `ToggleTheme` / `Lock` / `InvokeLatestNotification`
- [x] 订阅 `UpdateStatus` 在标题右侧显示 `UPDATE <version>` 或 `UP TO DATE`

验收：`cargo clippy -p aos-menu -p aos-comp --all-targets -- -D warnings`、`cargo test -p aos-menu -p aos-comp` 通过（16 + 3 项）。

### T33 合成器接线（M5）

- [x] `keybindings.rs`：`Super+Space` → `Action::Menu`；`Super+Shift+Space` 保留启动器
- [x] `launch.rs`：`AOS_MENU` 覆盖，`toggle_menu` 复用“存在即关闭、退出即回收”
- [x] `state.rs` 增加 `menu` 进程字段；`reap_children` 回收
- [x] `input.rs` 分发 `Action::Menu`

### T34 默认应用与打包（M5）

- [x] `os/packages/desktop.list`：chromium / nautilus / libreoffice-writer|calc|impress / mpv / imv / gnome-disk-utility / xdg-utils
- [x] `os/rootfs/etc/xdg/mimeapps.list`：浏览器、文件管理器、图片、音视频、办公文档关联
- [x] `build/build-shell.sh`、`os/Containerfile`、`build/verify-image.sh` 加入 `aos-menu`
- [x] `verify-image.sh` 检查 `/etc/aos/menu.toml` 与 `/etc/xdg/mimeapps.list`
- [ ] Obsidian：Fedora 仓库无此包，留待发布前用 Flatpak / 官方包补充

### T35 M5 验收

- [x] 164：fmt / clippy / test / release build（15 个二进制）
- [x] 灰度 VM 直接拉起 `aos-menu`：面板完整、`1..4` 切组、`Enter` 执行 SCREENSHOT（IPC 日志）、`Esc` 退出；截图 `build/output/m5-menu.png`、`m5-update2.png`
- [x] 镜像 `nightly-20261117-m5` 校验通过：15 个二进制依赖齐全，menu.toml / mimeapps.list 存在；8 个桌面文件齐全，`xdg-mime` 返回 Nautilus / Chromium
- [x] 新镜像启动后复验 `Super+Space`（热部署新合成器 + 菜单：打开/再次按下关闭，截图 `build/output/m5-super-open.png`）

### T36 ISO 构建链路（M6 / P0-1）

- [x] `build/build-iso.sh`：rootful podman + bootc-image-builder `--type iso --rootfs xfs`，输出 `build/output/iso`
- [x] 交互模式：不注入 kickstart，语言/键盘/磁盘/LUKS/双系统/用户均由 Anaconda 向导处理
- [x] 无人值守：`AUTOMATED=1` 渲染 `build/install/kickstart.toml.in` 并挂载 `/config.toml`
- [x] `build/build-image.sh` 增加 `PULL=0`，离线构建机复用本地 `fedora-bootc:44`
- [x] `build/release.sh`：镜像推送 → ISO → 可选 qcow2 → `SHA256SUMS` / `RELEASE.txt`
- [x] 在 164 产出实际 ISO（rootful podman + `bootc-image-builder`）
  - 2026-11-20：镜像 `127.0.0.1:5000/aos/os:0.1-20261120`（含 M14 全部修复）→
    `build/output/release/iso/aos-0.1-install.iso`（4.4G，SHA256 `736ae571…a4994b9`，
    `file` 显示 `ISO 9660 … 'Container-Installer-x86_64' (bootable)`）；测试机 5903 可查看实装结果

### T37 无人值守安装配置（M6）

- [x] `build/install/kickstart.toml.in`：`text --non-interactive`、语言、键盘、时区、网络、锁定 root、wheel 用户
- [x] 磁盘：`clearpart --all --initlabel --disklabel=gpt` + `autopart --noswap --type=lvm`
- [x] LUKS：`LUKS=<口令>` 展开为 `--encrypted --passphrase=...`
- [x] `%post` 恢复 `graphical.target`（文本安装默认 target 是 multi-user）
- [x] 不在 Kickstart 中同时使用 `[customizations.user]`（bootc-image-builder 不支持组合）
- [x] 实测：LUKS 自动安装、解锁、登录桌面（`build/output/m6-luks-*.png`）
- [x] 复验 `%post` 修复版 ISO：解锁后直接进入 tuigreet，无需手动切 target（`build/output/m6-final-*.png`）

### T38 首启向导（M6）

- [x] 新增 `aos-welcome` crate：`Cargo.toml` / `build.rs` / `src/main.rs` / `ui/welcome.slint`
- [x] 两行选择器：THEME（AOS DEFAULT / DARK / LIGHT）、AGENT（NONE / CLAUDE / CODEX / OPENCODE）
- [x] `↑↓` 选行、`←→` 换值、`Enter` 完成、`Esc` 提示不可跳过
- [x] 完成后写 `~/.config/aos/{welcome.json,theme,agent,welcome.done}`
- [x] `aos-welcome.service` 加入 `aos-shell.target`，`ConditionPathExists=!%h/.config/aos/welcome.done`
- [x] `aos-firstboot` 仅在无 uid ≥ 1000 用户时创建演示账号
- [x] 打包：`build-shell.sh`、`Containerfile`、`verify-image.sh` 全部纳入（16 个二进制）
- [x] 灰度 VM 验证：面板渲染、`→ ↓ → Enter` 后 `theme=dark` / `agent=claude`、进程退出、桌面恢复；截图 `build/output/m6-welcome.png`、`m6-welcome-done.png`

### T39 M6 验收

- [x] 164：fmt / workspace clippy `-D warnings` / workspace test 通过
- [x] release 构建 16 个二进制（新增 `aos-welcome`）
- [x] 镜像 `127.0.0.1:5000/aos/os:nightly-20261117-m6` 构建并推送，`verify-image.sh` 通过（16 二进制 + `aos-welcome.service`）
- [x] ISO 启动 → Anaconda 自动安装 → 重启进 greetd → `aos/aos` 登录 → AOS 桌面 → 首启向导自动弹出；截图 `build/output/m6-install-*.png`、`m6-installed-*.png`
- [x] 加密安装：LUKS 解锁 → 登录 → 桌面；截图 `build/output/m6-luks-unlock.png`、`m6-luks-desktop2.png`
- [x] `anaconda-iso` 与 `iso` 类型均实测可用（当前 BIB 版本两者都是无人值守）
- [x] `%post graphical.target` 修复版复验通过
- [x] 发布目录 `build/output/release`：通用 ISO + `SHA256SUMS` + `RELEASE.txt`


### T40 M8 开发环境（P1-2）

- [x] 新增 `os/packages/dev.list`：neovim、LazyVim 依赖（git / ripgrep / fd / tree-sitter / gcc / make / unzip / lazygit）、nodejs22、python3、go、rust、cargo、Java、gh、uv、podman-compose
- [x] 默认配置 `/usr/share/aos/nvim`：LazyVim starter + AOS 选项（相对行号、Wayland 剪贴板、tokyonight night）
- [x] `aos-dev-setup.service` 在 `~/.config/nvim/init.lua` 缺失时复制默认配置
- [x] 新增 `aos-dev`：`status` / `stacks` / `install` / `init` / `containers` / `db`
- [x] 语言栈走 `mise use -g`（node@lts / python@3.12 / go@latest / rust@stable / java@21），符合 bootc 只读 `/usr`
- [x] `/etc/profile.d/aos-dev.sh`：`docker` → `podman`、`docker-compose` → `podman-compose`，交互式 shell 激活 mise
- [x] 菜单新增 DEV 组，`EDITOR` 改为 `nvim`
- [x] mise 2026.11.9 从官方 CDN 安装（Fedora 仓库未打包；GitHub 资产过慢）
- [x] 本地 PostgreSQL 开发库：`aos-dev db up|down|status`

验收记录（2026-11-17，164 + Fedora bootc 44 开发验证镜像）：

- 164：`cargo test -p aos-menu` 通过（3 项，含五组菜单 `INSTALL/SETUP/DEV/UPDATE/TRIGGER`）
- 镜像：全部包清单安装成功；`aos-dev status` 显示 NVIM 0.12.6、GIT 2.56.1、RG 15.2.0、FD 10.4.2、LAZYGIT 0.66.3、GH 2.97.0、UV 0.13.7、MISE 2026.11.9、NODE 22.23.1、NPM 10.9.8、PYTHON 3.14.10、GO 1.26.10、RUST/CARGO 1.99.1、PODMAN 5.8.9
- `aos-dev init` 在空 HOME 写入 4 份 LazyVim 配置；Lua 配置语法校验通过
- 容器内从零跑通：`node index.js`、`cargo new/build`、`go build`、`python3 -c`、Java 25 `javac/java`
- `bash -lc 'type docker'` / `docker-compose` 确认映射到 podman；验证日志 `build/output/m8-dev-check.log`
- 完整镜像 `localhost/aos-os-dev:m8` 构建成功，`verify-image.sh` 通过（19 个二进制、开发命令齐全、LazyVim 默认配置、`aos-dev init/status`、`aos-dev-setup.service`）；日志 `build/output/m8-image-verify.log`
- 未覆盖：LazyVim 插件首次同步（构建机 GitHub 带宽下 snacks.nvim 单插件超过 2 分钟，已中止；已校验 lazy.nvim 引导逻辑与 Lua 语法）、`aos-dev db` 拉取 PostgreSQL 镜像

### T41 M9 本地化与输入法（P1-3）

- [x] 合成器接入 `zwp_text_input_v3` + `zwp_input_method_v2` + `zwp_virtual_keyboard_v1`：`state.rs` 全局与 `ime_popup`，`handlers.rs` `InputMethodHandler` + 三个 delegate
- [x] 键盘焦点与文本焦点同步：`input::focus_surface` 调用 `text_input().leave/set_focus/enter`
- [x] 候选窗定位：`input::surface_rect`、`InputMethodHandler::parent_geometry`、`render::collect_elements` 顶层渲染、`send_frame_callbacks`；指针可点选候选词
- [x] `Super+I`：`Action::ToggleInput` + `locale.rs`（持久化 `~/.config/aos/locale`、广播 `LocaleChanged`、`fcitx5-remote -o|-c`）
- [x] `aos-ipc` 新增 `Event::LocaleChanged`，订阅时补发
- [x] 修复 IPC 请求丢失：客户端（菜单 / 启动器）发完请求立即退出时，同帧广播写 EPIPE 会提前移除连接，未读取的请求被丢弃；改为保留连接由 `poll` 读完再按 EOF 移除，并加回归测试
- [x] `os/packages/input.list`：fcitx5 / 中文附加组件 / gtk / qt / configtool
- [x] `/etc/environment.d/aos-ime.conf` + `aos-ime.service`（`WAYLAND_DISPLAY=wayland-1`，`Restart=always`，加入 `aos-shell.target`）；不设 `GTK_IM_MODULE`，保留 `XMODIFIERS`/`QT_IM_MODULE`
- [x] `aos-session` 显式导出并 `import-environment DBUS_SESSION_BUS_ADDRESS`，修复 `fcitx5-remote` 返回 0
- [x] `aos-ime`：`status/init/theme/toggle`，默认 profile、classicui 配置、预生成 `aos-dark` / `aos-light` 两套候选窗主题；明暗切换时改 `Theme=` 并重启前端（classicui 启动时才解析主题）；颜色使用 6 位 `#RRGGBB`
- [x] Slint i18n：`aos-shell-kit` `i18n.rs` + `theme.slint` `Tr`；16 个界面全量双语（顶栏 / HUD / 锁屏 / 截图 / 剪贴板 / 通知 / 欢迎 / 菜单 / 启动器 / 控制中心 / Agent 面板）与 Tick 热切换
- [x] `menu.toml` 增加 `hint_en`，registry 解析与测试；`desktop.list` 增加 `gnome-text-editor` 与菜单条目
- [x] 164：aos-ipc / aos-comp fmt、clippy、测试通过；release 构建 19 个二进制
- [x] 镜像 `localhost/aos-os-dev:m9` 重建，`verify-image.sh` 扩展输入法（双主题、`GTK_IM_MODULE` 未设置）与 i18n 检查，日志 `build/output/m9-image-verify.log`
- [x] 灰度 VM 验收：gnome-text-editor + foot 中文输入与候选窗、候选窗跟随明暗主题、`Super+I` 全界面中英切换、重启后语言/主题/输入法保持
  - 证据：`m9-locale-en.png`、`m9-locale-zh.png`、`m9-ime-editor.png`、`m9-candidate.png`、`m9-candidate-dark.png`、`m9-ime-foot.png`、`m9-reboot.png`、`m9-reboot-ime.png`
  - 补充：菜单/启动器此前“执行无反应”的根因是 IPC 请求被同帧广播丢弃，修复后启动器可直接启动 `Text Editor`
  - 2026-11-20 补修：全新安装首次在终端输入时会弹出 fcitx5「Enable Cloudpinyin」询问框并吞掉首个按键。
    预置 `/usr/share/aos/fcitx5/conf/cloudpinyin.conf`（`EnableCloudPinyin=False`），`aos-ime init`
    改为复制 `$DEFAULT_DIR/conf/*.conf`（缺失才复制），`verify-image.sh` 增加该项校验
- [x] 同步 `ROADMAP.md` M9 复选框

### T42 M10 网络详情与二维码（P1-4 第一批）

- [x] `SystemSnapshot` 增加 `dns` / `gateway` / `band` / `portal`，来源 `nmcli`
- [x] `aos-ipc`：`Event::NetworkDetail` / `SpeedResult` / `WifiQr`，`Request::SpeedTest` / `WifiShare` / `OpenPortal`
- [x] `system` 线程：curl 测速（`AOS_SPEEDTEST_URL`，2 MB / 20 秒）、`qrencode` 生成 Wi-Fi 二维码、读 `nmcli networking connectivity`
- [x] `aos-control` 网络页：DNS/GW/BAND/PORTAL 摘要行，SPEED / SHARE QR / LOGIN 按钮与二维码浮层
- [x] `ipc_bridge`：`OpenPortal` 打开平台门户页；`Subscribe` 补发 `NetworkDetail`
- [x] `net.list` 增加 `qrencode`（实际加在 `base.list`）
- [x] 164：fmt / clippy / test 通过；VM 验收截图 `build/output/m10-net.png`、`m10-speed.png`、`m10-qr.png`

验收记录（2026-11-17，164 灰度 VM，热部署 `/var/home/aos/bin/aos-comp` + drop-in）：

- 网络页显示 `DNS 10.0.2.3 / GW 10.0.2.2 / BAND --`（VM 无无线网卡）
- 测速返回 `2.6 Mbps · 955 ms`；25 MB 默认值在慢链路会超时，已改为 2 MB
- 二维码：`nmcli -s` 读取临时配置 `AosTest` 的 SSID/口令，浮层显示二维码与原始字符串
- 无 Wi-Fi 且无保存配置时提示「当前没有 Wi-Fi 连接，无法分享」，不崩溃
- 坑：VM `/tmp` 已满（1.9 G 被已删除进程占用），二进制改放 `~/bin/`；覆盖运行中的二进制需先下载到新文件再 `mv`

### T43 M10 局域网分享

- [x] `aos-share`：status / on / off / localsend（firewalld 53317 tcp+udp，runtime + permanent）
- [x] LocalSend 检测与 Flatpak 安装引导
- [x] `menu.toml` SHARE 组与镜像打包
- [x] VM：`firewall-cmd --list-ports` 出现/移除 53317

验收记录（2026-11-17，164 灰度 VM）：

- `aos-share on` 自动 `systemctl enable --now firewalld`，`firewall-cmd --list-ports` 出现 `53317/tcp 53317/udp`，`off` 后清空
- VM 无 LocalSend（Fedora 无包），`localsend` 给出 Flatpak/Flathub 引导；`status` 输出 LAN IP 10.0.2.15
- sudo 的 `secure_path` 不含 `~/bin`，测试时用完整路径；镜像内脚本在 `/usr/bin`，菜单 `sudo aos-share` 不受影响
- 后续修复（T46）：非 root 直接 `firewall-cmd --query-port` 被 polkit 拒绝，会把 running/open 误报成
  `stopped/closed`；现改读 zone XML 永久配置并标注 `(permanent)`，`flatpak` 已补入 `net.list`

### T44 M10 Tailscale 面板

- [x] `aos-tailscale`：status --json / up / down / exit-node / taildrop
- [x] 合成器 15 秒轮询 + `Event::TailscaleChanged` + 顶栏 `TS` 状态格
- [x] 控制中心 TAILSCALE 页（连接、出口节点、接收文件、认证 URL）
- [x] `net.list` 增加 `tailscale`，`tailscaled` 随镜像启用
- [x] VM：未登录三态降级、连接流程与认证链接

验收记录（2026-11-17）：

- `aos-tailscale status --json` 输出 `{"installed":false,...}`；面板显示 `Not installed`，顶栏不显示 TS
- 用替身脚本输出已连接状态，15 秒内面板变为 `Connected / 100.64.0.2 / aos-vm / PEERS 3 / home-gw`，顶栏出现 `TS`
- 四个动作按钮经 `Request::Launch` 打开 `foot` 执行脚本（`up` 需要 sudo 与交互认证）
- 未做：真实账号登录（需要用户 Tailscale 认证）

### T45 M10 远程桌面

- [x] 合成器 `zwlr_virtual_pointer_manager_v1` 全局与 `VirtualPointerHandler`
- [x] `net.list` 增加 `wayvnc`，`aos-remote` start / stop / status
- [x] 菜单 REMOTE DESKTOP 入口
- [x] VM：`ss -ltn` 仅 127.0.0.1:5900，vncdo 截图与点击验证

验收记录（2026-11-17）：

- wayvnc 0.9.1 安装后 `aos-remote start` 启动，`ss` 显示 `127.0.0.1:5900`；`status` 打印 SSH 隧道命令
- 经 QEMU `hostfwd`（测试期临时监听 0.0.0.0）用 `vncdo -s 127.0.0.1:1` 连接：截图完整桌面、
  键盘输入 `echo wayvncinputok` 生效、远程点击切换文件浏览器选中项
- 首次连接截图全灰是握手后未等到首帧，`pause` 后正常
- 收尾：恢复 127.0.0.1 监听、移除临时转发、删除测试 Wi-Fi 配置、恢复 firewalld

### T46 M10 验收与文档

- [x] 全量 fmt / clippy / test / release 构建
- [x] 镜像重建与 `verify-image.sh`（qrencode / tailscale / wayvnc / 三个脚本）
- [x] ROADMAP / spec / tasks 同步，输出 M10 摘要

验收记录（2026-11-17/18，164）：

- Rust 全量 `cargo fmt --check` / `clippy -D warnings` / `test` / `--release` 通过（26 个 crate，23 个测试目标全绿）
- 镜像 `localhost/aos-os-dev:m10`（`5d9098f24727`）构建成功，`verify-image.sh` 退出 0：
  `qrencode / tailscale / wayvnc / flatpak` 齐全，`tailscaled.service` 已启用，
  `aos-share / aos-tailscale / aos-remote` 就位且 `ldd` 无缺失；
  镜像内 `aos-control` 含 `TailscaleChanged`、`aos-comp` 含 `VirtualPointer`，确认打入的是 M10 二进制
- 坑：`SKIP_SHELL_BUILD=1` 时 `build/shell/` 仍是旧产物（19:14），首轮镜像装的是 M9 二进制且校验照样通过。
  `verify-image.sh` 不比对版本，后续镜像构建前必须先跑 `build/build-shell.sh`
- 首轮校验发现 `flatpak` 未进包清单（`aos-share localsend` 依赖），已补入 `os/packages/net.list`
- 构建卡点：CDN 把 mise 下载限速到 5 KB/s。改为宿主机预取 36 MB 到 `~/mise-mirror`，
  本地 `http.server` 供构建使用（`Containerfile` 新增 `MISE_URL` 覆盖项，
  `build-image.sh` 新增 `BUILD_ARGS` 透传），STEP 10 一次通过
- 修复 `aos-share status` 非 root 误报：原先 `firewall-cmd --query-port` 被 polkit 拒绝返回非零，
  显示成 `stopped/closed`。现非 root 时优先免密 `sudo -n`，否则读 world-readable 的
  `/etc/firewalld/zones/<zone>.xml`（`<port port="53317" protocol="tcp"/>`）并标注 `(permanent)`；
  镜像内以 `nobody` 实测：默认 `closed`，写入临时 zone 后 `open (permanent)`
- 未做（需真机/账号）：LocalSend 实际互传、门户登录、真实 Tailscale 登录与 Taildrop

### T47 M11 网页应用 / PWA（第一批）

- [x] `aos-webapp`：`list` / `add <url|preset> [名称]` / `remove` / `open` / `presets`
- [x] 内置预置：M365（word / excel / powerpoint / onedrive / outlook / teams）与常用 SaaS
- [x] 生成 `~/.local/share/applications/aos-webapp-<slug>.desktop`（`--app` + `--class`，`X-AOS-Webapp` 标记）
- [x] `menu.toml` INSTALL 组新增 `WEB APPS` 与 `M365`
- [x] `Containerfile` 软链与 `chmod 0755`、`verify-image.sh` 增加 add/list/remove 往返校验
- [x] 启动器翻页：条目超过 8 条时可上下滚动（顺带修复第 9 条起不可选的旧问题）
- [x] 灰度 VM：启动器过滤 `microsoft` 命中 `Microsoft 365`，打开为无地址栏窗口

验收记录（2026-11-18，164）：

- 脚本在宿主机以临时 HOME 跑通：`add word` 生成桌面文件（`Exec=chromium-browser --app=... --class=aos-webapp-word`），
  `list` 双条显示，`open` 拼出正确 `--app` 参数，`remove` 后消失；URL 含 `%` 正确写成 `%%`
- 非法输入（无 `http(s)://`）报错退出 2，不写文件
- 镜像 `localhost/aos-os-dev:m11`（`de4ed7a3d30d`）校验通过，包含 `aos-webapp` 且 add/list/remove 往返成功
- 灰度 VM（热部署）：`aos-webapp add m365` 生成 `/var/home/aos/.local/share/applications/aos-webapp-m365.desktop`；
  启动器过滤 `microsoft` 命中 `Microsoft 365`（`Web App · www.office.com/`），回车后打开
  「Microsoft 365 - Sign into Copilot」无地址栏窗口
- 修复：启动器原来只渲染前 8 条且 `ENTRIES` 显示可见数，第 9 条起无法选中；
  现改为绝对选中 + 滑动窗口，`total` 显示真实条数（VM 实测 17 条可翻页）
- 证据：`build/output/m11-vm-webapp.png`、`m11-vm-filter.png`、`m11-vm-m365.png`、`m11-vm-paging.png`

### T48 M11 速览面板（世界时钟 / 天气 / 日历，第二批）

- [x] 新建 `aos-glance` crate（Cargo.toml / build.rs / `src/{main,world,calendar,weather}.rs` / `ui/glance.slint`），加入 workspace
- [x] `world.rs`：7 城城市表；`/usr/share/zoneinfo` + `libc::localtime_r` 换算，缺 tzdata 退固定偏移；UTC 偏移与日期差
- [x] `calendar.rs`：6×7 月网格、翻月、中英文月份 / 星期；今天与周末样式标记
- [x] `weather.rs`：`curl` 拉取 Open-Meteo，`AOS_WEATHER_URL` / `AOS_WEATHER_PLACE` 覆盖，10 分钟刷新，失败显示 N/A
- [x] `glance.slint`：980×560 三列面板，世界时钟 / 天气 / 4 天预报 / 日历；遮罩点击关闭
- [x] 接线：`Super+G` → `Action::Glance` → `launch::toggle_glance`；`Request::ToggleGlance`；`menu.toml` SETUP 新增 GLANCE
- [x] 镜像：`Containerfile` 软链、`verify-image.sh` 依赖检查加入 `aos-glance`
- [x] 164 全量 fmt / clippy / test；重建 m11 镜像并 verify
- [x] 灰度 VM：`Super+G` 三列显示、翻月 / 回今天 / `Esc` 关闭；断网天气 N/A；截图存证

验收标准：

- 时钟与 `date` 一致，跨日期城市显示 `+1` / `-1`；夏令时由 tzdata 决定
- 天气 6 秒超时不阻塞界面；失败不影响时钟与日历
- 键盘 `←` / `→` / `t` / `Esc` 与鼠标按钮行为一致

验收记录（2026-11-18，164 + 灰度 VM）：

- 164：`cargo fmt --all`、workspace clippy `-D warnings`、`cargo test --offline --workspace` 全绿；
  `aos-glance` 新增 9 项单测（时区偏移 / 日期差 / 月网格 / 翻月 / 中文英文标签 / 天气解析 / 天气码映射）
- `build/build-shell.sh` 产出含 `aos-glance`；镜像 `localhost/aos-os-dev:m11`（`48d3cd7b114`）构建成功，
  `verify-image.sh` 退出 0：`aos-glance missing=0`，`/usr/bin/aos-glance` 软链存在，日志 `build/output/m11-image-verify.log`
- 灰度 VM 热部署 `aos-comp` + `aos-glance` 后，`Super+G` 打开三列面板，再次按键 / `Esc` 关闭
- 世界时钟：VM 时区为 UTC（`date` 23:44），面板显示 SHANGHAI/TOKYO/SINGAPORE/BERLIN 为 `+1`，
  LONDON/NEW YORK/LOS ANGELES 为 `TODAY`，UTC 偏移与城市时间均与 `date` 推算一致；
  日历高亮 17 日（VM 本地日期），`→` 翻到 2026 年 12 月，`t` 回到 11 月
- 天气：VM 无法直连 `api.open-meteo.com`（curl 28，6 秒超时），面板显示 `N/A`
  与超时原因，时钟 / 日历不受影响（`m11-vm-glance-offline.png`）；
  用 `AOS_WEATHER_URL` 指向本机 `weather.json` 样本时，正确显示 `22°`、`PARTLY CLOUDY`、
  体感 / 湿度 / 风速与 4 天预报（`m11-vm-glance-weather2.png`）
- 证据：`m11-vm-glance-key.png`（Super+G）、`m11-vm-glance-next.png`（翻月）、
  `m11-vm-glance-today.png`（回今天）、`m11-vm-glance-weather2.png`、`m11-vm-glance-offline.png`
- 坑：VM 内 fcitx5 会在每次文本焦点变化后重新激活，VNC 注入 ASCII 会被拼音转换；
  热部署时先 `systemctl --user stop aos-ime`，并用逐字符 40ms 间隔注入
- 未做：公网真实天气（VM 出口被拦截）；tzone 为 UTC 的 VM 上无法验证「美西为前一天」的场景

### T49 M11 通知与剪贴板体验收尾（第三批）

- [x] 通知：卡片悬停暂停自动消失（`hover(bool)` + `paused` 剩余时长），移开后恢复
- [x] 通知：正文点击触发默认动作；`Super+Shift+N` 切换勿扰（`Action::ToggleDnd`）
- [x] 剪贴板：`ThemeChanged` 实时换色；点击条目直接粘贴；空历史 / 无匹配提示
- [x] 164 fmt / clippy / test；`super_shift_n_toggles_dnd` 单测
- [x] 重建 m11 镜像并 verify；灰度 VM 验证悬停、正文动作、勿扰、点击粘贴与空态
- [x] 回填 ROADMAP / spec / tasks 验收记录

验收标准：

- 悬停超过通知超时时间卡片不消失，移开后按剩余时间消失
- `Super+Shift+N` 与顶栏 `DND` 状态一致，新通知只进历史
- 点击剪贴板条目即粘贴并关闭面板；空历史与无匹配文案正确

验收记录（2026-11-18，164 + 灰度 VM）：

- 164：`cargo fmt --all`、workspace clippy `-D warnings`、`cargo test --offline --workspace` 全绿；
  `keybindings` 新增 `super_shift_n_toggles_dnd`
- `build/build-shell.sh` 通过；镜像 `localhost/aos-os-dev:m11`（`61433bf52105`）重建成功，
  `verify-image.sh` 退出 0，日志 `build/output/m11-image-verify.log`
- 灰度 VM：`~/bin` 放入 `aos-comp` / `aos-shell-bar` / `aos-notifyd` / `aos-clipboard`，
  `aos-notifyd.service` 增加覆盖单元后重启 `aos-shell.target`，进程路径确认为 `~/bin`
- 悬停暂停：`notify-send -t 2000` 后指针停在卡片上 4.5 秒卡片仍在，移开 2.5 秒后消失
  （`m11-vm-notify-hover.png`、`m11-vm-notify-after.png`）
- 正文默认动作：点击带 `default` 动作的通知摘要行，日志出现
  `通知动作 id=6 action=default`，卡片立即关闭；动作按钮点击同样为 `id=5 action=default`
- 勿扰：`Super+Shift+N` 后顶栏 `DND` 高亮（`m11-vm-dnd.png`），新通知不弹卡片，
  `notifications.json` 追加 `silent-while-dnd`（id 7）；再次按键恢复
- 剪贴板：空历史显示 `Clipboard history is empty`（`m11-vm-clipboard-empty.png`）；
  输入无匹配关键字显示 `No match`；点击第 2 条后面板关闭，终端 `Ctrl+Shift+V` 粘出
  `aos-clip-one`，证明已按原始索引发 `ClipboardPaste`
- 主题：面板打开时 `Super+Shift+D`，面板背景 / 文字即时切换（
  `m11-vm-clipboard.png` 深色，`m11-vm-clipboard-light.png` 浅色）
- 已知问题（非本次范围）：`Super+V` 每次都拉起新进程，连续按键会叠多层面板；
  本次验收用 `Esc` 逐个关闭，后续可加「已打开则关闭」语义

### T50 M12 副驾最小切片（双模式与接管协议）

- [x] `aos-ipc`：`Event::CopilotState / CopilotObserve / AgentControl`，
      `Request::CopilotState / SetCopilotObserve / AgentControl`
- [x] 合成器：副驾状态缓存并在 `Subscribe` 补发；`Request` 转发为同名事件
- [x] `aos-agent-panel`：`KeyboardInteractivity::OnDemand`、失焦不退出、右侧常驻侧坞
- [x] 合成器：指针按下命中 `OnDemand` layer 时只转移键盘焦点，不清空顶栏窗口标题
- [x] 侧坞任务卡：模式 / 任务摘要 + 暂停 / 我来 / 交还；观察开关
- [x] `aos-agent-chat`：状态上报、暂停 / 接管 / 交还、观察时前置焦点窗口上下文
- [x] 顶栏：常驻副驾状态点（空闲 / 观察 / 执行 / 待授权 / 暂停 / 你接管），点击打开侧坞
- [x] 全屏自动勿扰：生效值 = 用户勿扰 || 当前工作区有全屏窗口
- [x] 164：fmt / clippy / test / build-shell；镜像 `m12` 重建并 verify
- [x] 灰度 VM：非模态侧坞、任务卡三动作、观察开关、全屏自动勿扰，截图存证
- [x] 回填 ROADMAP / spec / tasks 验收记录

验收标准：

- 侧坞打开时当前窗口仍是键盘焦点；点击侧坞后可直接输入；点击窗口后侧坞仍在且可再次点击输入
- 任务卡在 Agent 执行时显示提示词摘要；暂停后 CLI 进程结束，交还后回到空闲
- 观察开启时 Agent 收到焦点窗口标题与 `app_id`，关闭后只收到用户提示词
- 全屏窗口出现时通知不弹卡片，退出全屏后恢复用户的勿扰设置

验收记录（2026-11-18，164 + 灰度 VM）：

- 164 全量 `cargo fmt --all`、`clippy --offline --workspace --all-targets -- -D warnings`、
  `cargo test --offline --workspace` 通过；`aos-ipc` 新增副驾协议往返测试，
  `aos-agent-chat` 新增观察关闭 / 开启的上下文前缀测试
- `build/build-shell.sh` 通过；镜像 `localhost/aos-os-dev:m12`（`5ac7bcc269b`）重建成功，
  `verify-image.sh` 退出 0，日志 `build/output/m12-image-verify.log`；
  `aos-comp / aos-shell-bar / aos-agent-panel / aos-agent-chat` 均含 `Copilot` 符号
- 非模态侧坞：`Super+A` 打开后焦点仍在 foot，`echo focus-ok` 进入终端
  （`m12-vm-nofocus.png`）；点击侧坞输入行后 `hello` 进入提示词行
  （`m12-vm-clickfocus.png`）；点击终端后侧坞仍在，`Super+A` 收起
- 任务卡：长任务执行中顶栏显示「执行中」，任务卡显示 `long task`
  （`m12-vm-task2.png`）；点「暂停」后状态「已暂停」、回复追加暂停提示，
  `pgrep -af opencode` 与 `pgrep -a sleep` 均为空（`m12-vm-paused.png`、`m12-vm-kill-check.png`）；
  点「交还」回到「观察」（`m12-vm-handback.png`）；点「我来」显示「你接管」
  （`m12-vm-takeover.png`）
- 观察开关：开启后顶栏与侧坞显示「观察」，替身 CLI 收到
  `[AOS 上下文] 窗口：foot / bash` 前缀（`m12-vm-observe-on.png`、`m12-vm-observe-ctx.png`）；
  关闭后只发送原始提示词
- 全屏自动勿扰：foot 全屏后 `notify-send` 不弹卡片、顶栏「勿扰」高亮
  （`m12-vm-fullscreen-dnd2.png`）；退出全屏后通知恢复、勿扰复位
  （`m12-vm-fullscreen-off.png`）
- 说明：VM 验收用的替身 `~/bin/opencode` 仅用于拉长任务与回显上下文，验收后已删除，
  未进入仓库或镜像

## M3：主题系统（P0-5）

### T51 主题包与运行时

- [x] `aos-ipc::theme`：`ThemePackage` / `ActiveTheme` / `theme.toml` 子集解析 / 颜色归一化
- [x] 内置 6 套 MIT 主题（tron / nord / gruvbox / dracula / solarized / catppuccin），
      镜像复制到 `/usr/share/aos/themes`
- [x] 合成器：启动读取 `~/.config/aos/theme`，`Request::ApplyTheme` 应用并持久化
- [x] `Event::ThemeChanged` 携带完整调色板；`theme.slint` 颜色/字体属性改为 `in-out`
- [x] `aos_shell_kit::apply_theme!`：各 Shell 进程一次写入 `Theme` global
- [x] 明暗变体、壁纸图片（`MemoryRenderBuffer`）、foot 终端配色、输入法候选窗联动
- [x] `aos-theme` CLI：`list` / `current` / `apply <name>` / `picker`
- [x] 选择器 overlay：`Super+Shift+T` 拉起，`↑↓` 选择、`T` 轮换、`Enter` 应用
- [x] 验收：164 fmt / clippy（`-D warnings`）/ test 全绿；`build-shell.sh` 21 个二进制；
      镜像 `localhost/aos-os-dev:m3` 通过 `verify-image.sh`
- [x] 灰度 VM：nord 深/浅色、solarized 选择器与 `T` 轮换、渐变壁纸、重启保持
      （截图 `build/output/m3-*.png`）

## M4：XWayland（P0-9）

### T52 XWayland 集成

- [x] `smithay` 开启 `xwayland` feature；`XWayland::spawn` + `X11Wm::start_wm`
- [x] 事件源挂到 DRM / winit 的 `idle_loop`，每帧排空
- [x] `WindowSurface` 枚举：X11 顶层窗口并入 workspace（布局/焦点/关闭）
- [x] `map_window_request` 先 `set_mapped(true)`，再等 `wl_surface` 关联，
      修复 Xwayland 不提交 surface 的死锁
- [x] override-redirect 窗口单独跟踪与渲染
- [x] `FocusTarget`（Wayland / X11）与 `KeyboardTarget` / `WaylandFocus` 实现
- [x] X11 ↔ Wayland 剪贴板双向桥接（文本 MIME，1.5s 超时）
- [x] `launch` 注入 `DISPLAY=:N`
- [x] 镜像内置 `/usr/local/bin/Xwayland` 包装（`-shm -glamor off`），
      包清单加 `xterm` / `xclip`
- [x] 灰度 VM：Xwayland 24.1 就绪，`mpv --gpu-context=x11` 窗口平铺，
      点击后键盘 `q` 可退出；截图 `build/output/m4-x11-*.png`
- [x] 剪贴板双向实测（RC1 干净安装：`xclip` 设值进入剪贴板历史；面板回填值可被 `xclip -o` 读出）

## C4：eDEX-UI 2.2 复刻（tron-disrupted + Dvorak）

- [x] `aos-hud` crate：左侧双列 SYSTEM + NETWORK、底栏 FILESYSTEM + 屏幕键盘、主终端 foot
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

---

## M13：OpenCode 深度融合（Engine Bridge）

- [x] `os/vendor/opencode.lock`：1.19.6 + npm tarball sha256；`os/vendor/opencode/openapi.json`
- [x] `build/fetch-opencode.sh`：npm registry 下载 / sha256 校验 / 解出 `build/opencode/opencode`
- [x] `build/build-image.sh` 构建前调用；`os/Containerfile` 安装到
      `/usr/libexec/aos/vendor/opencode` 并软链 `/usr/bin/opencode`
- [x] `aos-opencode` 包装脚本 + `aos-opencode.service`；`aos-agent-chat.service`
      `After/Wants`，`aos-shell.target` 纳入
- [x] `aos-ipc`：新增 `AgentStep/AgentPermission/AgentUsage/AgentQueue/AgentDelta`
      与 `Request::AgentPermissionReply`，补 roundtrip 单测
- [x] `aos-comp`：缓存并补发新事件；转发 `AgentPermissionReply`
- [x] `aos-agent-chat` 重写：`engine.rs`（ureq HTTP/SSE、模型解析）、
      `settings.rs`（模型连接读写/测试/重启引擎）、`bridge.rs`（事件与
      `AgentTrace` 映射纯函数）、`main.rs`（IPC/队列/控制）
- [x] 新增 `aos-agent-console` 工作台：输出页（流式对话+输入）、执行过程页
      （`AgentTrace` 时间线/展开详情）、模型连接页（preset/字段/测试/保存）
- [x] 工作台模型页键盘输入：`Tab` / `Shift+Tab` / `↑↓` 切换字段、直接输入与退格
      写回、回车 = 测试连接（不重启引擎）、字段可点击聚焦；焦点用信号色描边。
      VM 实测输入 `http://10.0.2.2:8092/v1` 后回车提示「local/Bonsai-2-27B 可用」，
      截图 `build/output/m13-vm-model-input.png`、`m13-vm-model-test.png`
- [x] 合成器：`Request::ToggleAgentConsole` + `launch.rs` 按需拉起、
      `Super+Shift+A`、关闭回收
- [x] 面板：真实步骤/百分比、授权卡显隐与按钮、排队卡、摘要对话、真实计时、
      USAGE TOKENS 行覆盖、「查看日志」打开工作台
- [x] 顶栏：空标题回退文案用真实 `copilot-mode`
- [x] 164：fmt / clippy `-D warnings` / workspace test 全绿；引擎协议冒烟通过
- [x] 灰度 VM：`aos-opencode` active、工作台三页、模型「测试连接」、
      对话流式往返、执行过程状态与耗时/令牌；截图 `build/output/m13-vm-*.png`
- [x] 灰度 VM 补充（2026-11-20）：授权允许（`permission.asked` → 「允许本次」→
      `权限回复已提交 response=once` 后任务继续）、暂停 / 接管 / 交还（「暂停」→ `已暂停`、
      「我来」→ `你接管`、IPC `handback` → `空闲`）、队列入队（忙碌时第二条提示词出现
      排队卡，空闲后自动派发 `提示词已下发 len=6`）；截图
      `build/output/m13-vm-paused.png`、`m13-vm-takeover.png`、`m13-vm-handback.png`、
      `m13-vm-permission.png`、`m13-vm-allowed.png`、`m13-vm-queue.png`
  - 同时修复：面板顶栏按 `copilot-mode` 显示 `已暂停` / `你接管`（此前一律显示
    「工作中」）；`IpcClient` 增加 `is_closed()`，chat / panel 在合成器重启后自动重连
  - 拒绝路径（`reject`）由单测 `permission_reject_marks_trace_error` 覆盖；
    本地模型不稳定触发工具调用，未在运行时复现第二次授权
- [x] `ROADMAP.md` 追加 M13 记录与验证结论

---

## M14：副驾设置项（模型入口 / 权限策略 / 观察 / 预算）

> spec §31。目标：影响副驾行为的四个开关都能在侧坞里改，点击即生效、重启仍保留；
> 面板是设置的所有者，Agent 核心只消费策略。

- [x] `aos-ipc`：`Event::CopilotSettings` / `Request::CopilotSettings`
      （`observe` / `permissions` / `budget`，取代 `CopilotObserve` / `SetCopilotObserve`）、
      `Request::ShowAgentModel`，补 roundtrip 单测
- [x] `aos-comp`：`state` 缓存 `copilot_observe` / `copilot_permissions` / `copilot_budget`；
      `ipc_bridge` 落状态 + 广播 + `Subscribe` 补发；新增
      `launch::show_agent_console_model`（`AOS_CONSOLE_TAB=2`，已打开则重启一次）
- [x] `aos-agent-panel`：新增 `settings.rs`（读 / 写 / 校验 / 夹取，默认 `false` / `ask` / `2.0`，
      0600 临时文件改名原子写）；`panel.slint` 设置区（模型行、观察 chip、权限三 chip、预算 −/+）；
      点击回调改内存值 → 落盘 → 发请求；启动连上合成器后推一次本地设置并忽略推送前的回环值
- [x] `aos-agent-chat`：消费设置；新增纯函数 `auto_reply(policy, tool)`
      （`deny`→`reject`、`read-only` 白名单→`once`、`ask`→`None`）在事件转发前拦截；
      新增 `Spend` 日账本（`~/.local/state/aos/copilot-spend.json`，`USD_CNY = 7.2`），
      跨天清零，`budget = 0` 视为不限，到额拒绝新任务
- [x] `aos-agent-console`：`AOS_CONSOLE_TAB` 支持初始页（0/1/2）
- [x] 单测：`aos-ipc` 设置往返、`aos-agent-panel` 默认值 / 夹取 / 请求打包、
      `aos-agent-chat` 策略矩阵 / 预算阈值 / 只读白名单
- [x] 真机（<device-host>）：默认上报 `ask` / `2.0`；预置 `read-only` / `5.0` 后重启面板上报一致；
      chat 收到 `deny` / `5.0`；账本 999 元时任务被拒；`ShowAgentModel` 拉起的 console 带
      `AOS_CONSOLE_TAB=2`；测试后恢复默认文件（0600）、删除账本与测试文件
- [ ] 面板按钮点击回归（受 HiDPI 半画影响，修复后补截图）
- [x] `ROADMAP.md` / `spec.md` 同步

## M15：HiDPI 整屏比例与截图回读（spec §32）

> 2560×1600 / scale 2 下「内容只占左上角」的现象由截图回读链引起：
> `output_rect()` 是逻辑尺寸，却被当成物理尺寸建离屏纹理再按物理尺寸回读。

- [x] `render.rs`：抽出 `physical_size(logical, scale)` 纯函数 + 单测，`render_offscreen`
      形参语义固定为 `Size<Physical>`
- [x] `backend/drm.rs`：截图分支用 `output_scale(&name)` 把 `output_rect().size` 换成物理尺寸
- [x] `screencopy.rs`：`service` 在 framebuffer 小于请求 region 时 `failed()`，不再静默出黑图
- [x] 部署链：rsync → 164 `./build/build-shell.sh` → 取 `aos-comp` → AOS 安装并重启
      `aos-comp`（连带重启 shell 组件）
- [x] 真机 `grim` 核验：非黑包围盒 0..2559 × 0..1599；顶栏 ~86px、底栏自 y≈1524 起、
      副驾面板 x≈1760..2528；截屏存 `build/output/before.png` / `after.png`
- [x] `docs/known-issues.md` 第 1 条与 `ROADMAP.md` 同步

## M16：DECK-01 主桌面视觉落地（spec §33）

> 设计稿 `docs/design/aos-deck.html`（2560×1600 / scale 2）落到真机主桌面；
> 只改桌面壳层，不改合成器行为。

- [x] `themes/deep-field.toml`：深色变体换 DECK 色板，终端 ANSI 同步
- [x] `aos-shell-kit/ui/theme.slint`：默认令牌对齐 DECK，补 `ghost` / `line-hot` /
      `data-cyan`，圆角归零
- [x] `aos-shell-kit/src/theme.rs`：窄轨 33、标签行 28、文件架 28、副驾坞铺满顶底栏之间
- [x] `aos-shell-bar/ui/bar.slint`：品牌 / 焦点 / 遥测三区
- [x] `aos-hud/ui/status.slint`：三段底栏
- [x] `aos-hud/ui/tabs.slint`：编号标签 + STAGE 元信息
- [x] `aos-hud/ui/shelf.slint`：方形 + 按钮、计数；surface 右侧让出副驾坞
- [x] `aos-hud/ui/left.slint`：33px 窄轨（工具键 + 工作区 pips），悬停展开观测卡片
- [x] `aos-hud/src/main.rs`：左窄轨四个回调 → IPC；工作区事件驱动 pips
- [x] `aos-agent-panel/ui/panel.slint` + `main.rs`：副驾坞改版与上下锚定
- [x] 单测 `cargo test -p aos-comp -p aos-shell-kit`（34 + 2 通过）
- [x] 真机 `grim` 复核：坞 x≈1760..2528 物理、底栏自 1524 起、文件架止于坞左侧

## M17：外接屏镜像（spec §34）

> 第二块屏默认整屏镜像主屏（等比居中）；扩展模式保留配置入口，本轮不实现。

- [x] `aos-comp/src/scale.rs`：`DisplayMode`（默认 Mirror）、`load_mode` /
      `parse_mode`、`config_paths` 抽取，补单测
- [x] `aos-comp/src/state.rs`：`display_mode` / `mirror_texture` 字段，
      `relayout_outputs` 镜像时原点重合，`remove_output` 释放纹理
- [x] `aos-comp/src/render.rs`：`Texture` 渲染元素、`update_mirror_texture`、
      `mirror_element` 与 `collect_elements` 分支、`fit_to` 纯函数 + 单测
- [x] `aos-comp/src/backend/drm.rs`：每帧更新镜像纹理
- [x] `cargo test -p aos-comp` 与 `clippy -D warnings` 通过
- [x] 164 `./build/build-shell.sh` 全量构建通过
- [x] Xvfb 单输出嵌套回归截图与改动前一致（镜像分支不触发）
- [ ] 真机双输出复核（待 <device-host> 恢复）：镜像等比居中、光标同步、
      拔插恢复、`mode = extend` 回到旧行为

虚拟化预检结论（2026-11-29，164 + QEMU 6.2）：

- `virtio-gpu-pci,max_outputs=2` 在 guest 里确实出现两个 connector
  （`card0-Virtual-1` / `card0-Virtual-2`），说明 DRM 枚举侧可覆盖双输出。
- 但 QEMU 6.2 的 VNC 与 GTK 前端都只挂第一头，第二 connector 始终
  `disconnected`、没有 EDID 与模式，合成器无法点亮它，因此虚拟机上做不了
  镜像画面的端到端截图复核。
- 镜像纹理朝向用离屏 EGL 两段渲染验证过：主屏按 `Transform::Normal` 渲进
  纹理、第二屏按 `Flipped180` 绘制该纹理后回读，标记仍落在左上角（不上下颠倒）。
- 真正点亮第二块屏需要在有双显示器/双 connector 且都能拿到 EDID 的机器上复核。

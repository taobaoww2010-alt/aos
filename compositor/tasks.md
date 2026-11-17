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
- [ ] 安装默认 LUKS：M6 安装器已提供交互勾选与无人值守 `--encrypted`，随 ISO 实装验收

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
- [ ] 在 164 产出实际 ISO（需要 sudo 运行 rootful podman，待授权）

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

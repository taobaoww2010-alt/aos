# AOS 全系统底层逻辑与功能代码级梳理

> 梳理日期：2026-12-09
> 梳理人：高见远（Gao），软件架构师
> 工作区：`/Users/amyyu12/Documents/aos`
> 方法：使用 Read / Grep / Glob 真实读取源码，逐域梳理，每条结论标注 `文件:行号`。

---

## 0. 本文档的性质与阅读方式

本文档**不是** PRD、里程碑、风险登记表或任务分解。它是对 AOS 现有代码"实际怎么跑"的代码级还原，目的是让下一步改代码的工程师有确切的依据。

- 每个功能域按统一六问展开：**真实职责 / 程序入口 / 核心状态结构 / 关键调用链 / 数据流 / 对外接口 / 线程进程模型 / 实际行为 vs 设计偏差**。
- 全文所有 `文件:行号` 均来自对源码的真实读取。
- 第 8 节是汇总的**代码级发现清单**，每条含 `编号 | 文件:行号 | 现象 | 证据 | 影响 | 建议改法 | 可否直接改`，工程师按此执行。
- 第 9 节是关键的 Mermaid 调用链 / 数据流图汇总。

---

## 1. 全局架构总览

### 1.1 进程与状态权威模型

AOS 是一个"单权威状态 + 多进程订阅"的架构：

- **合成器 `aos-comp` 是全局状态的唯一权威**（`compositor/crates/aos-ipc/src/lib.rs:1-6` 明确写明："合成器是唯一状态权威、Unix socket NDJSON"）。所有窗口、工作区、layer、系统状态、Agent 缓存都集中在 `AosState`（`compositor/crates/aos-comp/src/state.rs:219-391`）。
- 其余所有进程（顶栏、HUD、Agent 面板、胶囊、语音、空闲、系统服务等）都是**通过 IPC 读写这个权威状态的客户端**，自己不持有权威副本。
- 会话以合成器为锚点：`aos-shell.target` 的 `BindsTo=aos-comp.service`（`os/rootfs/usr/lib/systemd/user/aos-shell.target:5`），合成器退出则整个 target 停止，`aos-session` 的 `systemctl --user --wait start` 返回，greetd 回到登录界面（`os/rootfs/usr/libexec/aos/aos-session:28-31`）。

### 1.2 进程全景图

```mermaid
graph TB
    GREETD[greetd/tuigreet<br/>os/rootfs/etc/greetd/config.toml:7] -->|登录后 exec| SESSION[aos-session<br/>os/rootfs/usr/libexec/aos/aos-session]
    SESSION -->|systemctl --user --wait start| TARGET[aos-shell.target<br/>BindsTo=aos-comp]

    TARGET --> COMP[aos-comp 合成器<br/>唯一状态权威 AosState]
    TARGET --> BAR[aos-shell-bar 顶栏]
    TARGET --> HUD[aos-hud-* 三块 HUD]
    TARGET --> PANEL[aos-agent-panel 副驾面板]
    TARGET --> CAPSULE[aos-capsule 输入胶囊]
    TARGET --> VOICED[aos-voiced 语音]
    TARGET --> IDLE[aos-idle 空闲状态机]
    TARGET --> AGENTD[aos-agentd 资讯 Agent]
    TARGET --> CHAT[aos-agent-chat 对话后端]
    TARGET --> OPENCODE[aos-opencode OpenCode 引擎<br/>127.0.0.1:4096]

    COMP <-->|Unix socket NDJSON<br/>/tmp/aos-ipc.sock| BAR
    COMP <--> PANEL
    COMP <--> CAPSULE
    COMP <--> VOICED
    COMP <--> IDLE
    COMP <--> AGENTD
    CHAT -->|Request 写状态| COMP
    CHAT <-->|HTTP /event SSE + prompt_async| OPENCODE
    STARMAP[aos-starmap] --> COMP
    NOTIFYD[aos-notifyd] --> COMP

    COMP -->|DRM backend| DRM[libseat/udev/libinput<br/>wayland-1]
    COMP -->|winit backend| WINIT[嵌套窗口<br/>wayland-5]
```

### 1.3 三条主数据流

| 流 | 起点 | 变换 | 终点 | 证据 |
|----|------|------|------|------|
| 窗口/输入流 | libinput 事件 | `handle_input_event` → `FocusTarget` → `apply_action` | 窗口栈/工作区/焦点 → 渲染 → page-flip | `input.rs:658-702`, `input.rs:119-207`, `input.rs:324-415` |
| Agent 对话流 | OpenCode `/event` SSE | 独立线程解析 → mpsc → `BridgeState::apply` → `Request` | 合成器广播 → 面板/工作台 | `engine.rs:183-210`, `bridge.rs:74-288`, `ipc_bridge.rs:405-519` |
| 系统状态流 | wpctl/nmcli/bluetoothctl/upower 等 CLI | 独立 worker 线程 `read_snapshot` → `Update` | 快照缓存 + IPC 广播 | `system.rs:198-240`, `system.rs:618-721`, `system.rs:1093-1136` |

---

## 2. 功能域一：合成器核心（aos-comp）

### 2.1 真实职责与程序入口

`aos-comp` 是 Smithay 实现的 Wayland 合成器，同时承担：窗口管理、工作区管理、输入路由、layer surface 管理、屏幕锁、截图、scencopy、系统状态聚合、IPC 权威状态、Shell 子进程 spawn/reap。

- 程序入口：`compositor/crates/aos-comp/src/main.rs:46-87`（`main`）。
- 后端二选一：`main.rs:89-115`（`select_backend`）。DRM socket `wayland-1`，winit 嵌套 socket `wayland-5`（`main.rs:35-38`）。
- 启动序列（`main.rs:46-87`）：创建 `Display` → 绑定 Wayland socket → 设置子进程环境 → 绑定 IPC server → 创建 `AosState` → 初始化 idle loop → 进入后端。

### 2.2 核心状态结构（权威）

`AosState`（`state.rs:219-391`）是全局权威。关键字段：

| 字段 | 类型/含义 | 行号 |
|------|-----------|------|
| `workspace` | `Workspace` — 窗口栈/工作区/焦点 | `state.rs:219` 附近 |
| `outputs` | `Vec<OutputEntry>` — 输出与 insets | `state.rs` 输出布局 `517-781` |
| `ipc` | `IpcServer` — IPC 服务端 | `state.rs` 字段区 |
| `copilot_observe / copilot_permissions / copilot_budget` | 副驾可观测/授权策略/预算 | `state.rs:219-391` |
| `system` | `SystemBridge` — 系统状态桥 | `state.rs:219-391` |
| Agent 缓存 | Agent 事件/回复缓存 | `ipc_bridge.rs:405-519` |
| 剪贴板/主题/子进程 | 剪贴板、主题、spawn 的 Shell 子进程 | `state.rs:219-391` |

辅助结构：`OutputEntry`（`state.rs:49-78`）、`LayerEntry`（`state.rs:80-89`）、`WorkspaceAnim`（`state.rs:109-133`）。`AosState::new` 在 `state.rs:393-515`，其中 screencopy global 注册为 v3（`state.rs:411-414`）。

### 2.3 关键调用链

#### (A) 一次 page-flip 的完整路径（DRM 后端）

```mermaid
sequenceDiagram
    participant Timer as calloop timer<br/>(16ms)
    participant Loop as LoopData::frame
    participant Render as render::render
    participant Drm as DrmOutput::render
    participant PageFlip as queue_frame/frame_submitted
    participant VBlank as DRM VBlank 事件线程

    Timer->>Loop: frame() 触发 (drm.rs:453-477, timer 615-628)
    Loop->>Render: render(&mut state, ...)
    Render->>Render: collect_elements 收集窗口/layer/光标 (render.rs:164-405)
    loop 截图请求存在
        Render->>Render: 整帧重绘 offscreen (render.rs:89-106)
    end
    Render-->>Drm: 提交帧
    Drm->>PageFlip: queue_frame (drm.rs:433-441)
    PageFlip->>PageFlip: pending 计数/时间戳；>500ms 强制重置 (drm.rs:386-398)
    VBlank->>Loop: crtc handle 写入 Rc<RefCell<Vec<handle>>> (drm.rs:165-183)
    Loop->>PageFlip: drain pending 后 frame_submitted()
```

关键证据：
- 固定 `FRAME_INTERVAL = 16ms`（`backend/drm.rs:47-48`）。
- `DrmDevice::new(fd, false)` 关闭裸机模式设置之外的能力（`drm.rs:162`）。
- VBlank 事件写入 `Rc<RefCell<Vec<crtc::Handle>>>`（`drm.rs:165-183`）。
- pending 超时 500ms 强制重置（`drm.rs:386-398`），`queue_frame` 在 `drm.rs:433-441`。
- `run` 主循环与 timer 注册在 `drm.rs:480-634`（timer `615-628`）。
- 输出构建 `build_outputs`（`drm.rs:636-737`）、`make_output`（`drm.rs:749-812`）。

#### (B) 窗口/工作区状态维护

- `Workspace`（`workspace.rs:161-175`）维护窗口栈、当前工作区。常量 `WORKSPACE_COUNT = 10`（`workspace.rs:17-18`）、`BROWSER_WORKSPACE = 1`（`workspace.rs:20-21`）。
- `Window`（`workspace.rs:53-71`）是单个窗口条目。
- 布局 `arrange_at`（`workspace.rs:423-494`）：浏览器工作区全屏、其他工作区右侧抽屉逻辑（`workspace.rs:452-470`）。
- Quake 窗口 `quake_windows`（`workspace.rs:497-516`）。

#### (C) 输入事件路由

```mermaid
flowchart LR
    EV[libinput/winit 事件] --> HANDLE[handle_input_event<br/>input.rs:658-702]
    HANDLE --> FT[focus_target 计算 FocusTarget<br/>input.rs:260-280]
    FT --> PRIO[焦点优先级:<br/>会话锁 > 独占 layer > 普通窗口<br/>input.rs:119-207]
    HANDLE --> KEY[on_key<br/>input.rs:291-322]
    KEY --> ACT[apply_action<br/>input.rs:324-415]
    HANDLE --> PTR[pointer motion + layer hit test<br/>input.rs:422-656]
    ACT --> WS[switch_workspace<br/>input.rs:749-772]
    ACT --> REL[relayout<br/>input.rs:830-861]
```

- 点击聚焦会 raise 窗口（`input.rs:422-656`）。
- `usable_area` 扣除 insets（`input.rs:32-46`）。
- 屏幕键盘注入在 `input.rs:880-1051`。
- 快捷键映射 `keybindings.rs`：动作枚举 `Action`（`keybindings.rs:17-72`），解析 `resolve_raw`（`keybindings.rs:106-189`）。

### 2.4 对外接口 / 线程进程模型

- DRM 后端：calloop 单线程事件循环 + udev/libseat/libinput，DRM VBlank 由 libseat/udev 事件线程写入共享 `Rc<RefCell<...>>`。
- winit 后端（`backend/winit.rs:82-197`）：winit event loop 驱动输入/渲染，帧后 poll IPC；`BUFFER_AGE = 2`（`winit.rs:24-28`），damage tracker 提交变化区域。
- Shell 子进程 spawn/reap：`launch.rs` 的 `command` 设置 `WAYLAND_DISPLAY/X11_DISPLAY/GDK_BACKEND`（`launch.rs:12-40`），overlay toggles（`launch.rs:100-528`），`reap_children`（`launch.rs:530-663`），`launch_command`（`launch.rs:665-671`）。

### 2.5 实际行为 vs 设计偏差

| 编号 | 偏差 | 证据 |
|------|------|------|
| D-COMP-1 | `keybindings.rs` 顶部注释仍描述 Omarchy 数字键切工作区/Super+Shift+数字移窗语义，但代码与测试已改成"单桌面忽略数字键" | `keybindings.rs` 顶部注释 vs 测试 `keybindings.rs:228-239` |
| D-COMP-2 | 渲染窗口透明度硬编码 `WINDOW_ALPHA = 0.88` | `render.rs:689` |
| D-COMP-3 | 截图时强制整帧重绘（而非增量 damage），性能路径与设计意图有差异 | `render.rs:89-106` |

---

## 3. 功能域二：IPC 协议（aos-ipc）

### 3.1 真实职责

`aos-ipc` 定义进程间契约：全部 `Event`（合成器→客户端广播）与 `Request`（客户端→合成器）枚举，以及 NDJSON 编解码、server/client 实现。

### 3.2 NDJSON 编解码与订阅模型

- 传输：Unix socket 上一行一个 JSON 对象；`#[serde(tag = "type")]` 区分变体（`proto.rs:59-61` 与 `proto.rs:261-263`）。
- `Event` 枚举定义于 `proto.rs:58-258`，`Request` 定义于 `proto.rs:260-482`。
- **订阅模型**：只有发过 `Request::Subscribe { name }` 的客户端才会收到广播——server 在收到 Subscribe 时设置 `client.name`（`server.rs:94-100`），`broadcast` 只向已订阅客户端写（`server.rs:121-151`）。
- **无 request-reply 关联 ID**：协议没有请求 ID 字段；所谓"回复"是通过广播 `Event` 实现的，例如 `QueryFocusedWindow` 触发 `FocusedWindowGeometry` 广播。
- 默认 socket 路径 `default_socket_path`（`lib.rs:21-30`）。

### 3.3 关键调用链

```mermaid
sequenceDiagram
    participant C as 客户端进程
    participant CC as IpcClient
    participant S as 合成器 IpcServer::poll
    participant B as ipc_bridge::poll
    participant ST as AosState

    C->>CC: send(Request::Subscribe) (client.rs:37-57)
    CC->>S: NDJSON 一行写入 socket
    S->>S: 解析行，设置 client.name (server.rs:94-100)
    C->>CC: send(Request::Xxx)
    S->>B: poll 取出请求 (ipc_bridge.rs:290-554)
    B->>ST: 读写权威状态
    B->>S: broadcast(Event) (server.rs:121-151)
    S-->>CC: 仅向已订阅客户端写 NDJSON
    CC->>C: poll 解析 Event (client.rs:59-91)
```

server 细节：
- `IpcServer`（`server.rs:23-28`）、`bind`（`server.rs:30-54`）、`poll`（`server.rs:61-119`）。
- 测试覆盖断线检测、stale socket、请求先于 broadcast 到达时不丢（`server.rs:188-343`）。
- client 细节：`IpcClient`（`client.rs:11-18`）、`is_closed`（`client.rs:32-35`）、`send`（`client.rs:37-57`）、`poll`（`client.rs:59-91`）。

### 3.4 实际行为 vs 设计偏差（重点）

| 编号 | 偏差 | 证据 |
|------|------|------|
| D-IPC-1 | **spec 与代码严重漂移**：`compositor/spec.md` IPC 章节仅列 8 个 Event / 8 个 Request，并称 C0 只实现少量类型；代码实测 `Event` 47 个变体、`Request` 67 个变体 | `spec.md:252-284` vs `proto.rs:58-482` |
| D-IPC-2 | `proto.rs` 中 `String` 出现 117 次（旧评审记录为 109），大量使用字符串传递结构化语义，类型安全弱 | `proto.rs:58-482`（实测计数） |
| D-IPC-3 | `lib.rs` 注释称 fallback 为 `/tmp/aos-<uid>/ipc.sock`，代码实际是 `/tmp/aos-ipc.sock` | `lib.rs:1-6` 注释 vs `lib.rs:21-30` 实现 |
| D-IPC-4 | 协议无 request-reply 关联 ID，回复依赖广播副作用，客户端需自行按类型匹配，容易串扰 | `proto.rs:260-482`（Request 无 id 字段） |

### 3.5 数据流示例：Agent 事件

```rust
// proto.rs:58-61（节选）
#[serde(tag = "type")]
pub enum Event {
    AgentDelta { id: String, text: String },
    AgentPermission { id: String, title: String, detail: String },
    AgentTrace { items: Vec<AgentTraceItem> },
    // ...
}
```
`AgentTraceItem` 定义于 `proto.rs:41-56`。合成器在 `ipc_bridge.rs:405-519` 缓存并广播 Agent 事件，`Subscribe` 后补发完整状态（`ipc_bridge.rs:520-548`）。

---

## 4. 功能域三：Agent 运行时（重点）

Agent 运行时由四部分组成：`aos-agent-chat`（对话后端）、`aos-agentd`（资讯守护）、`aos-skills`（技能 CLI）、`aos-capsule`（输入胶囊）。其中对话后端是重点，链路最长。

### 4.1 SSE → mpsc → 事件 → 面板的完整链路

这是本系统最复杂的一条链。完整时序如下：

```mermaid
sequenceDiagram
    participant OC as OpenCode 引擎<br/>127.0.0.1:4096
    participant TH as engine.rs SSE 独立线程
    participant MPSC as mpsc::Receiver
    participant MAIN as agent-chat main 主循环<br/>(POLL=150ms)
    participant BR as bridge.rs BridgeState::apply
    participant IPC as IpcClient
    participant COMP as 合成器 ipc_bridge
    participant PANEL as aos-agent-panel

    OC->>TH: GET /event (SSE 长连接)
    TH->>TH: BufReader.lines() 逐行解析 "data: " 前缀 (engine.rs:183-210)
    TH->>MPSC: serde_json::from_str::<Value> 后 tx.send (engine.rs:183-210)
    Note over TH,MPSC: 断线 sleep 1s 重连 (engine.rs:183-210)
    MPSC->>MAIN: poll 收到 Value (main.rs:348-392)
    MAIN->>BR: apply(event) 纯函数映射 (bridge.rs:74-288)
    BR-->>MAIN: 产出 Vec<Request>
    MAIN->>IPC: send(Request)
    IPC->>COMP: NDJSON
    COMP->>COMP: 缓存 Agent 事件 (ipc_bridge.rs:405-519)
    COMP-->>PANEL: broadcast Event (server.rs:121-151)
    PANEL->>PANEL: poll_ipc 按 part id 合并 transcript (panel/main.rs:627-638)
```

关键证据：

- **引擎 HTTP 客户端**（`engine.rs`）：
  - `base_url` 默认 `http://127.0.0.1:4096`（`engine.rs:14-17`）。
  - 两个 ureq agent：普通请求超时 15s，SSE 仅连接超时（`engine.rs:19-42`）。
  - `json_call`（`engine.rs:48-84`）。
  - `prompt` 调 `/session/{id}/prompt_async`（`engine.rs:115-133`）。
  - `subscribe` 独立线程（`engine.rs:183-210`），核心代码：
    ```rust
    pub fn subscribe(&self) -> Receiver<Value> {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || loop {
            match engine.stream.get(&url).call() {
                Ok(response) => {
                    let reader = BufReader::new(response.into_reader());
                    for line in reader.lines() {
                        let Some(payload) = line.strip_prefix("data: ") else { continue };
                        if let Ok(value) = serde_json::from_str::<Value>(payload) {
                            if tx.send(value).is_err() { return; }
                        }
                    }
                }
                Err(error) => tracing::debug!(%error, "引擎事件流连接失败"),
            }
            thread::sleep(Duration::from_secs(1));
        });
        rx
    }
    ```

- **事件映射纯函数**（`bridge.rs`）：
  - `BridgeState`（`bridge.rs:11-36`）、`apply`（`bridge.rs:74-288`）。
  - `message.part.delta → AgentDelta`（`bridge.rs:190-200`）。
  - `permission.asked → AgentPermission + WAITING + trace`（`bridge.rs:212-245`）。
  - `permission.replied → 清空授权卡 + BUSY`（`bridge.rs:246-277`）。
  - `idle`（`bridge.rs:290-313`）、`part/tool/todos/trace_insert`（`bridge.rs:315-559`）。

### 4.2 授权策略分支（allow/deny）

`main.rs` 主循环与授权判断：

- 常量 `POLL = 150ms`、`QUEUE_CAP = 8`（`main.rs:24-26`）；`Queue`（`main.rs:28-70`）；`main`（`main.rs:72-412`）。
- 预算拒绝分支（`main.rs:142-166`）、busy 入队（`main.rs:167-182`）。
- `AgentPermissionReply` 提交引擎（`main.rs:226-239`）。
- 引擎事件处理（`main.rs:348-392`），其中权限自动处理（`main.rs:358-369`）。
- **授权策略核心**（`main.rs:707-722`）：
  ```rust
  fn auto_reply(policy: &str, tool: &str) -> Option<&'static str> {
      match policy {
          "deny" => Some("reject"),
          "read-only" if is_read_only(tool) => Some("once"),
          _ => None,
      }
  }

  fn is_read_only(tool: &str) -> bool {
      matches!(
          tool.trim().to_lowercase().as_str(),
          "read" | "list" | "glob" | "grep" | "webfetch" | "websearch" | "todoread"
      )
  }
  ```
  - `deny`：自动 reject。
  - `read-only`：对白名单工具自动 once，其余仍弹授权卡。
  - **白名单包含 `webfetch` / `websearch`**（`main.rs:717-718`）——这两个是联网工具，归入"只读"存在争议。

### 4.3 预算账本逻辑

- `spend.sync(bridge.cost())`（`main.rs:394-395`）。
- `USD_CNY: f64 = 7.2` 硬编码汇率（`main.rs:758-759`）。
- `Spend`（`main.rs:761-873`）：将引擎返回的美元累计花费增量按 `7.2` 折成人民币，按日写入 `<state>/aos/copilot-spend.json`。切天依赖外部 `date +%F`。

**关键 bug（D-AGENT-6，桥重启重复计费）**：`Spend` 用 `seen`（上次看到的引擎累计美元）计算增量，但 `seen` 从未持久化——

- `load()`（`main.rs:775-798`）只从 JSON 恢复 `day` 与 `yuan`（`main.rs:786-795`），`seen` 固定初始化为 `0.0`（`main.rs:779`）。
- `save()`（`main.rs:829-852`）只写 `{day, yuan}`（`main.rs:841`），从不写 `seen`。
- `sync()`（`main.rs:812-822`）在 `cost_usd > seen` 时把差值当增量累加（`main.rs:813-816`）。

后果：aos-agent-chat 桥进程重启、但 OpenCode 引擎未重启时（引擎累计花费仍为 X），下一轮 `sync(X)` 因 `seen=0` 判定 `X > 0` 成立，把 X **全额重复累加**进当天 `yuan`，导致预算账本重复计费、额度被错误提前耗尽。现有测试 `budget_blocks_only_when_reached`（`main.rs:899-911`）直接构造 `Spend`，未覆盖 load/save/sync 的 `seen` 持久化路径。

改法：`save()` 写入时带上 `seen`，`load()` 恢复 `seen`；`sync()` 的 `else if cost_usd < seen` 分支（`main.rs:818-821`，引擎重启累计归零）在恢复 `seen` 后仍兼容。加单测覆盖"桥重启、引擎未重启"场景。详见 §9 清单 D-AGENT-6。

### 4.4 模型设置（aos-agent-chat/settings.rs）

- 默认 fallback `aos-local/Bonsai-2-27B`，baseURL `127.0.0.1:8092/v1`（`settings.rs:44-58`）。
- `save`（`settings.rs:111-184`）：写 0600 配置，API key 通过 `auth_set` 保存到 OpenCode 自己的 auth.json，**不落 AOS 配置文件**。
- `restart_engine` 调 `systemctl --user restart aos-opencode`（`settings.rs:228-239`）。
- `wait_ready` 12 秒轮询（`settings.rs:241-255`）。

### 4.5 知识库共享（aos-agent-chat/learn.rs 与 aos-agentd）

- `aos-agent-chat::learn` 与 `aos-agentd` 共用 `<state>/agents/atlas/knowledge.jsonl`（`learn.rs:1-9` 设计说明）。
- `context_block`（`learn.rs:107-140`）、`remember`（`learn.rs:142-186`）、手写 RFC3339（`learn.rs:188-215`）。
- `aos-agentd::ingest_agent` 每轮重新从磁盘载入知识库（`agentd/main.rs:266-346`），因此能看到 chat 沉淀的条目——这是两者共享的动态链路。

### 4.6 aos-agentd（资讯守护进程）

- 只产出文件、不接 IPC（`agentd/main.rs:1-15`）。
- `TICK / USAGE_INTERVAL / MAX_ITEMS_PER_SOURCE`（`agentd/main.rs:35-40`）。
- `run`（`agentd/main.rs:175-239`）、`fetch`（`agentd/main.rs:348-378`）、`write_snapshot`（`agentd/main.rs:380-419`）。
- 人格化筛选（`score.rs`）：`source_trust_threshold`（`score.rs:33-36`）、`relevance_threshold`（`score.rs:38-41`）、`relevance`（`score.rs:43-76`）、`evaluate`（`score.rs:78-104`）。
- 知识库存储（`store.rs`）：`StoredItem`（`store.rs:25-39`）、`AgentStore::load`（`store.rs:55-84`）、`ingest`（`store.rs:103-153`）、`item_key`（`store.rs:168-175`）、`write_field`（`store.rs:228-244`）。
- 用量探测（`usage.rs`）：扫描 OpenCode 本地 session 文件，`MAX_FILES/MAX_FILE_BYTES/MAX_DEPTH`（`usage.rs:23-30`）、`refresh`（`usage.rs:100-117`）、`probe`（`usage.rs:141-183`）、`scan_opencode`（`usage.rs:194-204`）。

### 4.7 aos-skills（技能 CLI）

- 命令行 `list/install/new/path/doctor`（`skills/main.rs:25-42`）。
- `install`（`skills/main.rs:93-139`）：安装到 `~/.local/share/aos/skills`，可选软链到 OpenCode skills。
- `template`（`skills/main.rs:283-325`）：模板含 AOS 开发约束与验收命令。

### 4.8 aos-capsule（输入胶囊）

- `CapsuleApp`（`capsule/main.rs:32-60`）。
- `current_model` 手写 JSON 解析（`capsule/main.rs:95-132`）。
- `ensure_ipc`（`capsule/main.rs:159-172`）。
- `submit`（`capsule/main.rs:355-419`）：先发 `ShowAgentPanel`，再发 `AgentPrompt`。
- Tick 回调与语音进程处理（`capsule/main.rs:620-729`），`main`（`capsule/main.rs:741-752`）。

### 4.9 实际行为 vs 设计偏差

| 编号 | 偏差 | 证据 |
|------|------|------|
| D-AGENT-1 | **汇率硬编码** `USD_CNY = 7.2`，无法配置，人民币记账随汇率波动失真 | `main.rs:758-759` |
| D-AGENT-2 | **read-only 白名单含 `webfetch`/`websearch`**，联网工具被当作只读自动放行 | `main.rs:717-718` |
| D-AGENT-3 | 预算按日切分依赖外部 `date +%F`（进程/时区敏感） | `main.rs:761-873` |
| D-AGENT-4 | SSE 断线重连固定 sleep 1s，无退避，引擎长时间不可用时高频重连 | `engine.rs:183-210` |
| D-AGENT-5 | 知识库 JSONL 被 chat 与 agentd 双方并发读写，无文件锁，存在行交错风险 | `learn.rs:142-186` vs `agentd/store.rs:103-153` |
| D-AGENT-6 | **`seen`（引擎累计美元）未持久化**：桥重启引擎未重启时全额重复计费，预算额度被错误提前耗尽 | `main.rs:775-798`（load 只恢复 day/yuan，seen=0）、`main.rs:841`（save 只写 day/yuan）、`main.rs:812-822`（sync 按 seen 算增量） |

---

## 5. 功能域四：Shell UI 与 UI 工具包

### 5.1 统一框架 aos-shell-kit

所有 Slint Shell 应用共享一套运行框架：Slint 软件渲染 + Wayland layer shell + calloop 事件循环 + IPC。

- `ShellApp` trait 与 `ShellEvent` / `ShellAction`（`shell-kit/app.rs:14`, `42`, `50-123`）。
- `run`（`shell-kit/run.rs:193-442`）：
  - 500ms `ShellEvent::Tick` 驱动各 UI 拉取 IPC（`run.rs:311-314`）。
  - Slint 渲染到 `SlotPool` 并提交 layer surface（`run.rs:323-366`）。
  - `event_loop.dispatch` 与 `app.on_event`（`run.rs:369-389`）。
  - IME 生命周期（`run.rs:391-417`）、动态输入区域（`run.rs:419-440`）。

### 5.2 各 UI 进程功能定位与 IPC 契约

| 进程 | 功能定位 | 主要 Request（发） | 主要 Event（收） | 证据 |
|------|----------|-------------------|------------------|------|
| aos-shell-bar | 顶栏：工作区/时钟/系统托盘/更新徽标 | Subscribe、系统控制 | Workspace/System/Agent 状态 | `shell-bar/`（域概述） |
| aos-hud（4 实例） | HUD：状态/左/标签/底部坞，坞内播放 | Subscribe | HUD 相关 Event | `os/rootfs/usr/lib/systemd/user/aos-hud-*.service` |
| aos-starmap | 星图/窗口概览 | Subscribe | 窗口/工作区 Event | `aos-shell.target:7` |
| aos-launcher | 应用启动器 | Launch 类 Request | — | `launch.rs` 配合 |
| aos-control | 控制中心 | 系统控制 Request | SystemSnapshot Event | `system.rs:1236-1281` |
| aos-notifyd | 通知中心 | Subscribe | 通知 Event | `aos-shell.target:7` |
| aos-lock | 屏幕锁 | SessionLock 相关 | 锁状态 | `handlers.rs:489-537` |
| aos-glance | 速览 | Subscribe | 状态 Event | 域概述 |
| aos-welcome | 首次欢迎 | — | — | `aos-shell.target:7` |
| aos-menu | 菜单 | — | — | 域概述 |
| aos-show | 展示/投屏 | Subscribe | — | `Containerfile:119` |
| aos-agent-panel | 副驾面板 | Subscribe、AgentPermissionReply、CopilotSettings | AgentDelta/Permission/Trace | `panel/main.rs:602-744` |
| aos-agent-console | Agent 控制台 | Subscribe | Agent 状态 | `Containerfile:119` |

### 5.3 aos-agent-panel 细节

- `poll_ipc`（`panel/main.rs:602-744`）。
- `AgentDelta` 按 part id 合并到 transcript（`panel/main.rs:627-638`）。
- `AgentPermission`（`panel/main.rs:652-660`）。
- `CopilotSettings` 只在 `settings_published` 后接受回环（`panel/main.rs:692-711`）——防止自己发的设置被当成外部更新。
- IPC closed 重连（`panel/main.rs:736-741`）。
- layer 配置为 Overlay、右侧 OnDemand（`panel/main.rs:756-789`）。
- 面板是设置文件所有者（`panel/settings.rs:1-5`）：`PERMISSIONS` 与预算范围（`settings.rs:14-20`）、`save` 0600 原子写（`settings.rs:75-93`）、`request`（`settings.rs:95-102`）。

### 5.4 实际行为 vs 设计偏差

| 编号 | 偏差 | 证据 |
|------|------|------|
| D-SHELL-1 | 多数 Shell 客户端仅 `ensure_ipc()`，没有像 agent-panel / chat / voiced 那样检查 `is_closed()`，合成器重启后可能卡在旧连接。agent-panel 已有重连（`panel/main.rs:736-741`）反衬其他进程缺失 | `capsule/main.rs:159-172` 等 vs `panel/main.rs:736-741` |
| D-SHELL-2 | 500ms 固定 Tick 轮询 IPC，非事件驱动，状态变化有最多 500ms 延迟 | `shell-kit/run.rs:311-314` |

---

## 6. 功能域五：系统服务

### 6.1 系统状态后端 aos-comp/system.rs

系统状态并非独立进程，而是合成器内的 `SystemBridge`：

- `SystemSnapshot`（`system.rs:32-62`）。
- `SystemBridge`（`system.rs:163-196`）含 `tx/rx` 与快照缓存。
- `worker`（`system.rs:198-240`）：独立线程执行 `wpctl / nmcli / bluetoothctl / upower / brightnessctl` 等 CLI。
- `read_snapshot`（`system.rs:618-721`）、`poll`（`system.rs:1045-1091`）、`broadcast_diff`（`system.rs:1093-1136`）、`handle_request`（`system.rs:1236-1281`）。
- 常量（`system.rs:18-31`）。

模式：主线程非阻塞接收 worker 的 `Update`，更新快照并广播差异（`broadcast_diff`），避免 CLI 阻塞渲染循环。

### 6.2 aos-idle（空闲状态机）

- `Config` 默认值：dim 240s、lock 300s、suspend 0（`idle/main.rs:33-58`）。
- `config_path/load/parse_config`（`idle/main.rs:87-169`）。
- `State`（`idle/main.rs:171-207`）；`ensure_ipc/poll_ipc/on_idled/on_resumed/step`（`idle/main.rs:221-326`）。
- systemd：`Requires=aos-comp.service`，`WAYLAND_DISPLAY=wayland-1`（`aos-idle.service:3-12`）。

### 6.3 aos-voiced（语音守护）

- 重连订阅循环（`voiced/main.rs:29-44`）。
- `AgentReply → speak`（`voiced/main.rs:49-53`）。
- `VoiceListen → listen → AgentPrompt`（`voiced/main.rs:54-65`）。
- `listen` 阻塞调用 `/usr/libexec/aos/aos-voice listen`（`voiced/main.rs:92-119`）。
- `speakable`（`voiced/main.rs:209-239`）。

### 6.4 其余系统服务定位

| 进程 | 功能 | 证据 |
|------|------|------|
| aos-capture | 截图/录屏，走 screencopy v3 | `state.rs:411-414`, `render.rs:89-106` |
| aos-clipboard | 剪贴板管理 | `state.rs` 剪贴板字段 |
| aos-crash | 崩溃收集 | `Containerfile:119` |
| aos-update | 更新检查（`aos-update check`），结果缓存给顶栏 | `aos-update-check.service:8` |
| aos-security | 安全加固 | `Containerfile:119` |

### 6.5 实际行为 vs 设计偏差

| 编号 | 偏差 | 证据 |
|------|------|------|
| D-SYS-1 | `aos-voiced::listen` 是阻塞调用，阻塞 voiced 主循环直到语音采集结束 | `voiced/main.rs:92-119` |
| D-SYS-2 | 系统状态依赖外部 CLI 输出解析（wpctl/nmcli 等），格式变化即失效，缺乏契约测试 | `system.rs:198-240` |

---

## 7. 功能域六：安装器

### 7.1 三层分层

安装器分三层：`core`（纯逻辑与命令计划）/ `setup`（Linux live 执行 11 步）/ `winboot`（Windows 端分区与写盘）。

- `installer/core/src/lib.rs:1-10`：core 是安装逻辑唯一权威，返回 `Cmd` 由调用方执行，不自己执行副作用。

### 7.2 安装描述数据模型（core/model.rs）

| 结构 | 含义 | 行号 |
|------|------|------|
| `InstallMode` | 安装模式枚举 | `model.rs:3-10` |
| `Account` / `Network` | 账户与网络配置 | `model.rs:12-27` |
| `InstallPlan` | 总安装计划 | `model.rs:29-44` |
| `validate` | 计划校验 | `model.rs:46-74` |
| `StagingManifest` | 暂存包清单（winboot/setup 消费） | `model.rs:83-107` |
| `required_bytes` | 空间需求计算 | `model.rs:114-117` |

首启配置（`core/firstboot.rs`）：`owner_conf`（`firstboot.rs:8-13`）、`hash_cmd`（`firstboot.rs:16-19`，`openssl passwd -6 -stdin`）、`clean_firstboot_done_cmd`（`firstboot.rs:22-27`）、`enable_ssh_cmds`（`firstboot.rs:34+`）。

### 7.3 BLS / fstab / LUKS 生成

- **BLS**（`core/bls.rs`）：规则说明 `bls.rs:1-10`，`sanitize_options`（`bls.rs:17+`）过滤 `nomodeset` / `rhgb`。
- **fstab**（`core/fstab.rs:7-15`）：生成 `/boot`、`/boot/efi`、`/var` bind 三行。
- **LUKS**（`core/luks.rs`）：`MAPPER = "aosroot"`（`luks.rs:6`），`format_cmd` 用 `cryptsetup luksFormat --type luks2 --pbkdf pbkdf2 ...`（`luks.rs:9+`）。
- 引导配置（`core/grub.rs`）、CIDATA（`core/cidata.rs`）、分区（`core/partition.rs`）、载荷（`core/payload.rs`）、无人值守（`core/unattend.rs`）。

### 7.4 引导断言（core/verify.rs）— 关键

`boot_assertions`（`verify.rs:24-130`）在安装末尾执行，全部失败即中止：

- 遍历所有 BLS 条目，检查 root UUID、`rd.luks.uuid`、`nomodeset`、`linux/initrd` 存在（`verify.rs:48-96`）。
- rescue menu 检查（`verify.rs:110-121`）。
- ESP BOOTX64 检查（`verify.rs:123-127`）。
- `takeover_assertions`（`verify.rs:132-146`）。

### 7.5 setup 执行引擎（11 步）

- `STEPS` 11 步（`setup/engine.rs:252-265`）。
- `RunOptions` 默认 `/run/aos-setup/state.json` 与 `/mnt/aosroot`（`engine.rs:271-289`）。
- `Engine`（`engine.rs:291-303`）。
- `step_takeover`（`engine.rs:1001-1024`）、`step_verify`（`engine.rs:1026-1044`）、`step_efiboot`（`engine.rs:1046+`，设置 BootNext `engine.rs:1066-1068`）。
- 大量测试验证 LUKS / BLS / fstab / owner.conf / ESP / 重入 / 断言失败行为（`engine.rs:1389-1646`）。
- setup 入口 `setup/src/main.rs`，UI 在 `setup/src/{tui,screen,wizard}.rs` 与 `setup/ui/main.slint`，探测在 `setup/src/probe.rs`。
- 首启单元 `installer/setup/systemd/aos-setup.service`：`ConditionPathExists=/dev/disk/by-label/AOSSTAGE`，独占 tty1，重启自动重入续跑（`aos-setup.service:1-28`）。

### 7.6 winboot（Windows 端）

- 单元文件说明：写 BootNext + 永久项，绝不碰 BCD（`winboot/src/write.rs:1-9`）。
- `enable_env_privilege`（`write.rs:1046-1078`）、`fw_get`（`write.rs:1080-1108`）、`fw_set`（`write.rs:1110-1126`，属性 `7 = NV|BOOTSERVICES|RUNTIME`）。
- `install_boot_vars`（`write.rs:1128-1163`）：写 `Boot####`、`BootOrder`、`BootNext`；BootOrder 写入失败不致命，BootNext 写入失败致命。
- 下载（`winboot/src/download.rs`）：多源下载，期望值全部来自 `staging.json`（`download.rs:1-6`），`LAN_BASE` 默认空、`WAN_BASE = https://www.daoyi.xin/downloads/aos/staging`（`download.rs:21-23`）。
- 分区规划 `winboot/src/diskplan.rs`、UI `winboot/src/ui/mod.rs`、入口 `winboot/src/main.rs`。

### 7.7 三阶段流程总览

```mermaid
flowchart LR
    A[构建载荷<br/>build-root-image.sh] --> B[构建暂存包<br/>build-staging.sh<br/>aos-stage.img.zst]
    B --> C[Windows 向导 winboot<br/>下载/stage 直写/分区/UEFI NVRAM]
    B --> D[Live 向导 setup<br/>11 步安装]
    C --> E[引导断言 verify<br/>BLS/LUKS/ESP/rescue]
    D --> E
    E --> F[首启 aos-firstboot<br/>owner.conf/SSH/NM]
```

### 7.8 实际行为 vs 设计偏差

| 编号 | 偏差 | 证据 |
|------|------|------|
| D-INST-1 | winboot 公网下载地址 `daoyi.xin` 为硬编码外部域名，内网源默认空，离线/合规场景需手改源码 | `winboot/src/download.rs:21-23` |
| D-INST-2 | `build-staging.sh` 内置兜底 `aos-setup.service` 的 TODO(P2) 注释仍在，但 `installer/setup/systemd/aos-setup.service` 已交付，兜底分支与注释已过时 | `build-staging.sh:202-244` vs `installer/setup/systemd/aos-setup.service` |
| D-INST-3 | setup 兜底单元缺 `TTYPath/StandardInput=tty` 独占语义与 `ConditionPathExists`（交付版有），若回退到兜底版行为不同 | `build-staging.sh:221-240` vs `aos-setup.service:7-24` |

---

## 8. 功能域七：构建与底座

### 8.1 镜像构建链（bootc）

地基是 Fedora 44 bootc（不可变 + 原子升级 + 回滚），上层叠加 AOS 自研层（`os/Containerfile:1-12`）。

- `build/build-image.sh`：
  - engine 优先 podman（`build-image.sh:18-35`），podman 3.4 rootless 用 `--isolation chroot --format docker` 绕开 resolv.conf 挂载 bug。
  - 先 `fetch-opencode.sh`（`build-image.sh:39-42`）与 `build-shell.sh`（`build-image.sh:44-51`）。
  - 防呆：`SKIP_SHELL_BUILD=1` 时若产物早于源码会告警（`build-image.sh:47-51`）。
  - `podman build ... -f os/Containerfile -t $IMAGE:$TAG`（`build-image.sh:65-74`）。
- `os/Containerfile` 分层：
  1. 系统软件包（`Containerfile:26-36`）。
  2. **内核锁定 7.2.15**（`KERNEL_PIN`, `Containerfile:38-55`）：因 7.3.4/7.3.5 上自家 Smithay full userspace modeset 与 i915 补丁时序冲突导致花屏（事故链注释 `Containerfile:39-45`）；先移除基础镜像自带 7.3.5 避免新旧内核共存。
  3. i915 DSI 面板补丁（`Containerfile:57-75`）：只覆盖 `i915.ko.xz`，压缩铁律 `xz --check=crc32 --block-size=3MiB -9`（`Containerfile:64-67`），blacklist xe（`Containerfile:69-71`）。
  4. H.264/AAC/MP3 解码（`Containerfile:77-81`）、Broadcom wl 编译（`Containerfile:83-100`）。
  5. mise（`Containerfile:102-111`）。
  6. 交互层二进制与软链（`Containerfile:113-122`）：32 个 aos-* 二进制 + opencode。
  7. Skills/主题（`Containerfile:124-126`）、rootfs 覆盖与权限修正、enable 服务（`Containerfile:128-148`）。
  8. 版本标记 `/usr/lib/aos-release`（`Containerfile:150-152`）。
- `build/fetch-opencode.sh`：从 `os/vendor/opencode.lock` 读 VERSION/PACKAGE/SHA256（`fetch-opencode.sh:13-24`），从 npm registry 下载并校验 SHA256（`fetch-opencode.sh:31-45`）。

### 8.2 安装载荷构建链

- `build/build-root-image.sh`：bootc install to-disk 到 loop → 定位根分区/ESP → 导出 root.img / boot.tar / esp.tar → zstd 压缩 + SHA256SUMS + payload.json（记录 image_id/digest/kernel 防旧载荷打新标，`build-root-image.sh:146-157`）。
- `build/build-staging.sh`：7 步组装 aos-stage.img（构建 setup 二进制 → 取 core::grub 模板 → dnf --installroot 最小根 → 注入 setup/骨架/单元 → 从 root.img 注入内核树 → dracut initramfs → 动态定大小组装 ext4）；大小策略"内容实测 ×1.1 + 1GiB 余量，禁止写死"（`build-staging.sh:26`, `336-346`）；自校验 staging.json 能被 `StagingManifest` 解析（`build-staging.sh:378-393`）。

### 8.3 ISO / 发布链

- `build/build-installer.sh`（v1 Omarchy 式 ISO，源码在 `reference/installer-v1`）：
  - P0 防呆：base.list 必含 `intel-gpu-firmware`，否则拒绝出包（真机黑屏，`build-installer.sh:46-52`）。
  - 载荷内核版本硬校验（镜像 vs boot.tar，`build-installer.sh:183-199`）+ 镜像 ID 校验（`build-installer.sh:200-211`）。
  - 组装 ISO9660 + squashfs + El Torito UEFI（`build-installer.sh:354-388`）。
- `build/build-iso.sh`（Anaconda/bootc-image-builder 路线，`ISO_TYPE=anaconda-iso`）：支持 `AUTOMATED=1` 注入 kickstart（`build-iso.sh:47-76`）。
- `build/release.sh`：4 步——构建推送镜像 → 构建 ISO → 归还权限 → 生成校验和（`release.sh:23-50`）。
- `build/build-bundled.sh` / `build/build-writer.sh`：Windows 写盘器打包，把 ISO 追加到 EXE 尾部并写 24 字节尾（`AOSISO01` + 偏移 + 长度，`build-bundled.sh:1-5,44-48`）；≥4GiB 走双文件分发（`build-bundled.sh:31-42`）。

### 8.4 首启与 systemd 单元

| 单元 | 作用 | 证据 |
|------|------|------|
| greetd | 登录管理器，tuigreet → aos-session | `greetd/config.toml:1-8` |
| aos-session | 会话入口，起 aos-shell.target，sway 回退 | `aos-session:1-33` |
| aos-shell.target | Shell 会话锚点，BindsTo 合成器 | `aos-shell.target:1-8` |
| aos-comp.service | 合成器，DRM 后端，wayland-1 | `aos-comp.service:1-15` |
| aos-firstboot.service | 首启建号，oneshot，`firstboot.done` 幂等 | `aos-firstboot.service:1-14` |
| aos-ssh-relabel.service | 修复 sshd 主机密钥 SELinux 标签（真机 2026-12-05 事故） | `aos-ssh-relabel.service:1-22` |
| aos-update-check.timer | 更新检查，OnBootSec=5min，每天，±15min 抖动 | `aos-update-check.timer:1-11` |
| aos-opencode.service | OpenCode 引擎，NoNewPrivileges + PrivateTmp | `aos-opencode.service:1-16` |

镜像内 enable 的服务在 `Containerfile:137-147`（greetd / seatd / firewalld / tailscaled / aos-update-check.timer / sshd / aos-ssh-relabel / aos-firstboot；mask sleep/suspend/hibernate）。

### 8.5 实际行为 vs 设计偏差（重点）

```mermaid
flowchart TD
    RS[release.sh:29<br/>build-iso.sh Anaconda] --> ISO1[build/output/iso<br/>Anaconda ISO]
    BI[build-installer.sh<br/>v1 Omarchy] --> ISO2[build/output/installer/aos-1.1.iso]
    BB[build-bundled.sh:13<br/>依赖 ISO2] --> W[Windows 安装包]
    BW[build-writer.sh:20<br/>installer/writer] --> X[目录不存在!]
    BB2[build-bundled.sh:23-24<br/>installer/writer/src/download.rs] --> Y[目录/常量不存在!]
```

| 编号 | 偏差 | 证据 |
|------|------|------|
| D-BUILD-1 | **`build-bundled.sh` / `build-writer.sh` 引用不存在的 `installer/writer/` 目录**：实际目录是 `installer/winboot/`。`build-bundled.sh:23-24` 要 sed 修改的 `ISO_SIZE/ISO_SHA` 常量在 winboot 源码中也不存在（已改为从 staging.json 读取）。这是 v1 写盘器脚本未随 v2 迁移的死链 | `build-bundled.sh:23-24`, `build-writer.sh:20` vs `installer/winboot/` 存在、`installer/writer/` 不存在 |
| D-BUILD-2 | **版本号严重散落不一致**：`VERSION=2.0`，但 `os-release` 写 `VERSION="0.1 (Rolling)"` / `AOS_VERSION=1.1`，构建脚本默认镜像 tag 又写 `1.1`（build-root-image.sh / build-installer.sh / build-bundled.sh） | `VERSION:1`, `os-release:4,7-8`, `build-root-image.sh:21,27`, `build-installer.sh:22,27-28`, `build-bundled.sh:13` |
| D-BUILD-3 | **systemd 单元死引用**：`aos-comp.service:3` 的 `Before=` 引用 `aos-hud-right.service`，但该文件不存在（实际只有 bottom/left/status/tabs 四个 HUD 单元） | `aos-comp.service:3` vs `aos-hud-*.service` 实际清单 |
| D-BUILD-4 | `release.sh` 调 `build-iso.sh`（Anaconda 路线，输出 `build/output/iso`），与 `build-bundled.sh` 依赖的 `build/output/installer/aos-1.1.iso`（v1 Omarchy 路线）不是同一产物，发布链与 Windows 打包链不闭合 | `release.sh:29` vs `build-bundled.sh:13` |
| D-BUILD-5 | `build-staging.sh:86` 注释仍写"7.3.4-200.fc44 是定制内核"，但 Containerfile 已锁 `KERNEL_PIN=7.2.15`，注释与载荷内核漂移 | `build-staging.sh:86-87` vs `Containerfile:46` |
| D-BUILD-6 | 多处硬编码国内 CDN/镜像源（USTC crates 镜像 `build-staging.sh:51`、daoyi.xin `download.rs:23`），网络环境变化需改源码 | `build-staging.sh:51`, `winboot/download.rs:23` |
| D-BUILD-7 | `build-bundled.sh:23-24` 用 sed 原地改源码文件（ISO_SIZE/ISO_SHA），构建过程污染工作树 | `build-bundled.sh:23-24` |

---

## 9. 代码级发现清单（汇总）

> 说明：`可否直接改` = 是，表示该问题边界清晰、改动局部、无需跨模块设计决策，工程师可直接执行；= 否，表示涉及策略/跨模块契约/需先决策。

| 编号 | 文件:行号 | 现象 | 证据 | 影响 | 建议改法 | 可否直接改 |
|------|-----------|------|------|------|----------|-----------|
| D-IPC-3 | `aos-ipc/src/lib.rs:1-6` vs `:21-30` | fallback socket 路径注释写 `/tmp/aos-<uid>/ipc.sock`，代码是 `/tmp/aos-ipc.sock` | 注释与 `default_socket_path` 实现不符 | 误导排障；多用户下路径冲突（无 uid 隔离） | 统一：改注释或让实现加 uid（后者需同步所有客户端） | 是（仅改注释） |
| D-COMP-1 | `aos-comp/src/keybindings.rs` 顶部注释 vs `:228-239` | 注释仍描述数字键切工作区/移窗，代码测试已改成忽略数字键 | 注释与 `resolve_raw` 行为 + 测试冲突 | 误导维护者 | 更新顶部注释为当前"单桌面忽略数字键"语义 | 是 |
| D-BUILD-5 | `build/build-staging.sh:86-87` vs `Containerfile:46` | 注释写"7.3.4 定制内核"，实际 `KERNEL_PIN=7.2.15` | 注释与镜像锁定内核漂移 | 误导构建排障 | 更新注释为 7.2.15 | 是 |
| D-BUILD-3 | `os/.../aos-comp.service:3` | `Before=` 引用不存在的 `aos-hud-right.service` | 实际只有 bottom/left/status/tabs 四个 HUD 单元 | 死引用；systemd 忽略但暴露单元清单不同步 | 从 `Before=` 删除该项（或补建单元，需确认产品意图） | 是（删除死引用） |
| D-INST-2 | `build/build-staging.sh:202-244` | TODO(P2) 兜底单元注释仍在，但 `installer/setup/systemd/aos-setup.service` 已交付 | 交付版单元已存在，兜底分支不会触发 | 死代码 + 误导；兜底版语义还不一致（见 D-INST-3） | 删除兜底分支与 TODO 注释，强制用交付单元 | 是 |
| D-IPC-1 | `spec.md:252-284` vs `proto.rs:58-482` | IPC spec 8 Event / 8 Request，代码 47 / 67 | 实测枚举变体计数 | 契约文档失真，新人按 spec 实现会漏 39/59 个类型 | 更新 spec.md 的 IPC 章节对齐代码（或生成式同步） | 是（更新文档） |
| D-AGENT-6 | `aos-agent-chat/main.rs:775-798, 812-822, 841` | `seen`（引擎累计美元）未持久化：load 固定 seen=0、save 不写 seen、sync 按 seen 算增量 | load 只恢复 day/yuan（`main.rs:786-795`）；save 只写 `{day,yuan}`（`main.rs:841`）；sync 在 `cost_usd>seen` 时累加全额（`main.rs:813-816`） | **桥重启、引擎未重启时把引擎累计 X 全额重复计入当天 yuan，预算额度被错误提前耗尽** | `save()` 写入带上 `seen`、`load()` 恢复 `seen`；`sync()` 的引擎归零分支（`main.rs:818-821`）恢复后仍兼容；加单测覆盖"桥重启、引擎未重启" | 是 |
| D-AGENT-1 | `aos-agent-chat/main.rs:758-759` | 汇率 `USD_CNY = 7.2` 硬编码 | `Spend` 用它把美元折人民币 | 汇率波动致预算账本失真 | 提取为配置文件/环境变量，默认 7.2 | 否（需定配置来源） |
| D-AGENT-2 | `aos-agent-chat/main.rs:717-718` | read-only 白名单含 `webfetch`/`websearch` | `is_read_only` 匹配列表 | 联网工具被自动放行，可能违背"只读=无副作用"预期 | 产品确认后从白名单移除并改为需授权 | 否（策略决策） |
| D-AGENT-5 | `learn.rs:142-186` vs `agentd/store.rs:103-153` | 知识库 JSONL 被两进程并发读写，无文件锁 | 双方各自 `OpenOptions` 追加 | 行交错/数据损坏风险 | 加文件锁（flock）或改单写者模型 | 否（需设计） |
| D-AGENT-4 | `aos-agent-chat/engine.rs:183-210` | SSE 断线固定 sleep 1s，无指数退避 | 重连分支固定 1s | 引擎长期不可用时高频重连刷日志 | 加指数退避 + 上限 | 是 |
| D-SHELL-1 | `capsule/main.rs:159-172` 等多处 vs `panel/main.rs:736-741` | 多数 Shell 客户端无 `is_closed()` 重连检查 | agent-panel/chat/voiced 有重连，其他没有 | 合成器重启后客户端卡在旧连接 | 统一在 shell-kit 层提供重连封装并接入各进程 | 否（跨进程改动） |
| D-BUILD-1 | `build/build-bundled.sh:23-24`, `build/build-writer.sh:20` | 引用不存在的 `installer/writer/`，且要改的 `ISO_SIZE/ISO_SHA` 常量在新 winboot 中不存在 | 实际目录 `installer/winboot/`，download.rs 改为从 staging.json 读 | Windows 打包链整体失效（脚本必然失败） | 迁移脚本到 winboot，移除 sed 改常量逻辑 | 否（需重构打包链） |
| D-BUILD-2 | `VERSION:1`, `os-release:4,7-8`, `build-*.sh` 默认值 | 版本号 2.0 / 0.1 / 1.1 三处不一致 | 多处硬编码不同版本 | 发布版本标识混乱，资产对不上 | 统一版本源，构建时注入 | 否（需定版本策略） |
| D-BUILD-4 | `release.sh:29` vs `build-bundled.sh:13` | 发布链产 Anaconda ISO，Windows 打包依赖 v1 Omarchy ISO | 两条 ISO 路线产物路径不同 | 发布产物与 Windows 包不闭合 | 统一 ISO 路线或让 release 显式产出两套 | 否（需定发布策略） |
| D-BUILD-6 | `build-staging.sh:51`, `winboot/download.rs:23` | 硬编码国内 CDN/外部域名 | USTC / daoyi.xin | 网络/合规变化需改源码 | 提升为环境变量，默认保留现值 | 是 |
| D-BUILD-7 | `build/build-bundled.sh:23-24` | 构建过程 sed 原地改源码 | 直接写 `installer/.../download.rs` | 污染工作树，CI 产物不确定 | 改为生成临时文件/构建参数 | 是 |
| D-IPC-2 | `proto.rs:58-482` | `String` 出现 117 次，弱类型传递 | 实测计数（旧评审 109） | 类型安全弱，易错配 | 逐步用 newtype/结构体替换高频字段 | 否（大范围重构） |
| D-IPC-4 | `proto.rs:260-482` | 无 request-reply 关联 ID，回复靠广播副作用 | Request 无 id 字段 | 并发请求易串扰 | 协议加 request_id，回复 Event 携带 | 否（协议变更） |
| D-SYS-1 | `voiced/main.rs:92-119` | `listen` 阻塞主循环 | 同步调用 aos-voice listen | 语音采集期间无法处理其他 IPC | 移入独立线程 + mpsc | 是 |
| D-INST-1 | `winboot/download.rs:21-23` | 公网下载地址硬编码，内网源默认空 | `LAN_BASE=""` / `WAN_BASE=daoyi.xin` | 离线/合规场景需改源码 | 同 D-BUILD-6 | 是 |
| D-COMP-2 | `render.rs:689` | 窗口透明度硬编码 `WINDOW_ALPHA=0.88` | 常量 | 无法按主题/配置调整 | 提升为主题配置 | 是 |
| D-SHELL-2 | `shell-kit/run.rs:311-314` | 500ms 固定 Tick 轮询 IPC | 非事件驱动 | 状态更新最多 500ms 延迟 | 关键状态改事件推送，Tick 作为兜底 | 否（架构调整） |

### 9.1 "可否直接改=是"条目（按价值/确定性排序，供派工）

1. **D-AGENT-6**：`Spend` 持久化 `seen`（save 写入 + load 恢复）+ 补单测 —— 真实逻辑 bug（桥重启重复计费），改动局部、改法明确，价值最高。
2. **D-BUILD-3**：删除 `aos-comp.service:3` 的 `aos-hud-right.service` 死引用 —— 一行删除，零风险。
3. **D-IPC-3**：改 `lib.rs:1-6` 注释对齐真实 socket 路径 —— 纯注释。
4. **D-COMP-1**：更新 `keybindings.rs` 顶部注释 —— 纯注释。
5. **D-BUILD-5**：更新 `build-staging.sh:86-87` 内核版本注释 —— 纯注释。
6. **D-INST-2**：删除 `build-staging.sh:202-244` 过时的 P2 兜底分支与 TODO —— 删死代码。
7. **D-IPC-1**：更新 `spec.md:252-284` IPC 章节对齐 47/67 —— 文档同步。
8. **D-BUILD-7**：`build-bundled.sh:23-24` 构建不再 sed 改源码 —— 消除工作树污染。
9. **D-BUILD-6 / D-INST-1**：硬编码 CDN/下载地址提升为环境变量 —— 边界清晰。
10. **D-AGENT-4**：`engine.rs:183-210` 加 SSE 重连指数退避 —— 局部改动。
11. **D-SYS-1**：`voiced/main.rs` 的 listen 移入线程 —— 局部改动。
12. **D-COMP-2**：`WINDOW_ALPHA` 提升为配置 —— 局部改动。

---

## 10. 关键数据流 / 调用链图汇总

### 10.1 Agent 对话全链路（端到端）

```mermaid
flowchart TD
    U[用户输入<br/>aos-capsule submit<br/>capsule/main.rs:355-419] -->|ShowAgentPanel + AgentPrompt| C[aos-comp]
    C -->|Request 转发| CH[aos-agent-chat main<br/>dispatch main.rs:473-571]
    CH -->|prompt_async| OC[OpenCode 引擎]
    OC -->|SSE /event| TH[SSE 线程<br/>engine.rs:183-210]
    TH -->|mpsc| LOOP[主循环 apply_control<br/>main.rs:573-647]
    LOOP --> BR[bridge.rs apply<br/>bridge.rs:74-288]
    BR -->|Vec<Request>| IPC[IpcClient send]
    IPC --> C2[aos-comp 缓存+广播<br/>ipc_bridge.rs:405-519]
    C2 -->|AgentDelta/Permission/Trace| PANEL[aos-agent-panel<br/>panel/main.rs:602-744]
    C2 -->|AgentReply| VOICED[aos-voiced speak<br/>voiced/main.rs:49-53]
    CH -->|spend.sync| LEDGER[copilot-spend.json<br/>main.rs:761-873]
```

### 10.2 系统状态流

```mermaid
flowchart LR
    CLI[wpctl/nmcli/bluetoothctl/upower/brightnessctl] --> W[SystemBridge worker 线程<br/>system.rs:198-240]
    W -->|mpsc Update| MAIN[合成器主线程 poll<br/>system.rs:1045-1091]
    MAIN --> SNAP[SystemSnapshot 缓存<br/>system.rs:32-62]
    MAIN -->|broadcast_diff| IPC[IpcServer broadcast<br/>system.rs:1093-1136]
    IPC --> UI[shell-bar / control / agent-panel]
```

### 10.3 一次按键聚焦窗口

```mermaid
sequenceDiagram
    participant In as libinput
    participant H as input.rs handle_input_event
    participant F as focus_target
    participant A as apply_action
    participant W as Workspace
    participant R as render::collect_elements

    In->>H: ButtonPress (input.rs:658-702)
    H->>F: focus_target() 计算 (input.rs:260-280)
    F->>F: 优先级 会话锁>独占layer>窗口 (input.rs:119-207)
    H->>H: 点击聚焦 raise 窗口 (input.rs:422-656)
    In->>H: KeyEvent
    H->>A: on_key → apply_action (input.rs:291-322,324-415)
    A->>W: switch_workspace / relayout (input.rs:749-772,830-861)
    W->>R: 下一帧元素变化 (render.rs:164-405)
```

---

## 11. 梳理边界与未决问题

1. 本轮为**代码级梳理，未修改任何代码**。所有发现均已记录到第 9 节清单，供工程师下一阶段执行。
2. 部分外围 Shell 进程（aos-hud 四实例、aos-launcher、aos-menu、aos-glance、aos-show 等）仅给出确切功能定位与入口，未逐行深挖其内部逻辑；核心 crate 已深挖。
3. 若干发现需产品/架构决策后方可改（清单中标"否"者），已在建议改法中说明所需决策点。
4. `D-BUILD-1`（installer/writer 死链）与 `D-BUILD-4`（两条 ISO 路线）建议作为一组统一处理，避免拆开改导致发布链进一步分裂。

---

**文档结束。** 所有结论均来自真实源码读取，`文件:行号` 可逐条复核。


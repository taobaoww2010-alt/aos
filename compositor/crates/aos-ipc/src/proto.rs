//! 协议类型

use serde::{Deserialize, Serialize};

/// 一个窗口的精简描述，用于给 Shell 展示窗口列表
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurfaceInfo {
    pub id: u32,
    pub title: String,
    pub app_id: String,
    pub workspace: usize,
}

/// 一条剪贴板历史
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardItem {
    pub text: String,
    /// Unix 毫秒时间戳
    pub created_at: u64,
}

/// 一个可连接的 Wi-Fi 网络
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WifiNetwork {
    pub ssid: String,
    /// 信号强度 0–100
    pub signal: u32,
    pub secure: bool,
    pub active: bool,
}

/// 一个已发现/已配对的蓝牙设备
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BluetoothDevice {
    pub address: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
}

/// Agent 执行过程的一条记录（工作台时间线）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentTraceItem {
    /// 引擎侧的 part / step id
    pub id: String,
    /// step | tool | permission
    pub kind: String,
    pub title: String,
    pub detail: String,
    /// running | done | error | pending
    pub state: String,
    /// 耗时（毫秒）
    pub ms: u64,
    pub tokens: u64,
    pub cost: f64,
}

/// 合成器 → Shell 进程的事件
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Event {
    /// 当前工作区变化
    WorkspaceChanged { index: usize, count: usize },
    /// 焦点窗口变化
    SurfaceFocused {
        id: u32,
        title: String,
        app_id: String,
    },
    /// 窗口关闭
    SurfaceClosed { id: u32 },
    /// 窗口列表快照
    SurfaceList { items: Vec<SurfaceInfo> },
    /// 输出尺寸或缩放变化
    OutputResized { width: i32, height: i32, scale: f64 },
    /// 呈现位状态：kind 为空表示已关闭；layout ∈ none / dock / copilot / full / both
    PresentChanged {
        kind: String,
        path: String,
        layout: String,
    },
    /// 主题变化，含当前变体、完整调色板与字体/壁纸
    ThemeChanged {
        theme: Box<crate::theme::ActiveTheme>,
    },
    /// 界面语言变化，`zh` / `en`
    LocaleChanged { lang: String },
    /// 启动器显隐
    LauncherToggled { visible: bool },
    /// 会话已锁定
    SessionLocked,
    /// 会话已解锁
    SessionUnlocked,
    /// 焦点窗口的几何（相对主输出左上角，供截图工具裁切）
    FocusedWindowGeometry {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    },
    /// Agent 状态更新
    AgentStatus { state: String, detail: String },
    /// 请求开始一次语音输入；常驻的 `aos-voiced` 负责录音与识别
    VoiceListen {
        seconds: u32,
    },
    /// Agent 回复正文（由 Agent 核心进程发布，面板追加到对话）
    AgentReply { text: String },
    /// 副驾状态：`mode` ∈ idle / observe / busy / waiting / paused / manual / error
    CopilotState {
        mode: String,
        task: String,
        detail: String,
    },
    /// 副驾设置：观察开关、权限策略与每日预算（面板保存后广播）
    CopilotSettings {
        observe: bool,
        /// ask | read-only | deny
        permissions: String,
        /// 每日预算上限（元），0 表示不限
        budget: f64,
    },
    /// 任务卡动作：pause / takeover / handback
    AgentControl { action: String },
    /// 权限卡回复（合成器转发给 Agent 核心）：response ∈ once / always / reject
    AgentPermissionReply { id: String, response: String },
    /// 当前任务步骤（index 从 1 开始；total=0 表示未知）
    AgentStep {
        index: u32,
        total: u32,
        done: u32,
        title: String,
        state: String,
    },
    /// 待授权请求；id 为空表示收起授权卡
    AgentPermission {
        id: String,
        title: String,
        detail: String,
    },
    /// 引擎上报的 token / 花费 / 会话数
    AgentUsage {
        input: u64,
        output: u64,
        cost: f64,
        sessions: u32,
    },
    /// 排队中的提示词；task 为空表示没有排队
    AgentQueue { task: String },
    /// 流式文本增量，按 part id 归并
    AgentDelta { id: String, text: String },
    /// 执行过程完整快照（新的在前或按时间顺序，由发送方决定）
    AgentTrace { items: Vec<AgentTraceItem> },
    /// 当前模型连接状态：ready | missing | error | saving
    AgentModel {
        provider: String,
        model: String,
        /// 已保存的 baseURL，供工作台回填；旧版上报为空
        #[serde(default)]
        base_url: String,
        state: String,
        detail: String,
    },
    /// 工作台发起的模型命令，由 Agent 核心接收
    AgentModelQuery,
    AgentModelTest {
        provider: String,
        model: String,
        base_url: String,
        api_key: String,
        preset: String,
    },
    AgentModelSave {
        provider: String,
        model: String,
        base_url: String,
        api_key: String,
        preset: String,
    },
    /// 剪贴板历史（新的在前）
    ClipboardList { items: Vec<ClipboardItem> },
    /// 勿扰模式开关
    DndChanged { enabled: bool },
    /// 请求通知守护触发最新一条通知的默认动作
    InvokeLatestNotification,
    /// 面板发出的提示词，广播给订阅的 Agent 核心进程
    AgentPrompt { text: String },
    /// 音量 / 静音 / 麦克风状态
    AudioChanged {
        available: bool,
        volume: u32,
        muted: bool,
        mic_muted: bool,
    },
    /// 网络状态
    NetworkChanged {
        available: bool,
        wifi_enabled: bool,
        ethernet: bool,
        ssid: String,
        signal: u32,
        ip: String,
    },
    /// 蓝牙适配器状态
    BluetoothChanged {
        available: bool,
        powered: bool,
        adapter: String,
    },
    /// 电池状态
    BatteryChanged {
        present: bool,
        percent: u32,
        charging: bool,
    },
    /// 屏幕亮度
    BrightnessChanged { available: bool, percent: u32 },
    /// 可用 Wi-Fi 列表
    WifiList { items: Vec<WifiNetwork> },
    /// 蓝牙设备列表
    BluetoothDevices { items: Vec<BluetoothDevice> },
    /// 系统操作结果提示（成功/失败短句）
    SystemNotice { message: String },
    /// 更新状态（来自 `aos-update status` 的缓存）
    UpdateStatus {
        available: bool,
        version: String,
        channel: String,
    },
    /// 网络安全状态（SSH / 防火墙 / 免密 sudo）
    SecurityChanged {
        ssh_enabled: bool,
        firewall: bool,
        sudo_active: bool,
        sudo_until: String,
    },
    /// 网络细节：DNS / 网关 / 频段 / 门户状态
    NetworkDetail {
        dns: String,
        gateway: String,
        band: String,
        portal: bool,
    },
    /// 测速结果：下行千比特每秒与首字节延迟
    SpeedResult { down_kbps: u32, latency_ms: u32 },
    /// Wi-Fi 分享二维码：原始字符串与生成的 PNG 路径
    WifiQr { text: String, path: String },
    /// Tailscale 状态
    TailscaleChanged {
        installed: bool,
        running: bool,
        logged_in: bool,
        ip: String,
        hostname: String,
        peers: u32,
        exit_node: String,
    },
    /// 意志快照：WillGet / WillSnapshot 的定向回包，`request_id` 与请求一致
    WillSnapshot {
        request_id: u64,
        generation: u64,
        theme_package: String,
    },
    /// 意志变更广播：发给所有订阅者，按设计文档语义不带 `request_id`
    WillChanged {
        generation: u64,
        actor: String,
        path: String,
        reason: String,
    },
    /// 意志提交结果：Will* 请求的定向回包，`request_id` 与请求一致
    WillApplied {
        request_id: u64,
        generation: u64,
        ok: bool,
        error: String,
    },
}

/// Shell 进程 → 合成器的请求
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Request {
    SwitchWorkspace {
        index: usize,
    },
    FocusSurface {
        id: u32,
    },
    CloseSurface {
        id: u32,
    },
    ToggleLauncher,
    Launch {
        command: Vec<String>,
    },
    /// 拉起应用并让它以全屏呈现（媒体全屏观看）
    LaunchFullscreen {
        command: Vec<String>,
    },
    Lock,
    /// 请求一次语音输入，由常驻的 `aos-voiced` 录音识别后直接提问
    VoiceListen {
        seconds: u32,
    },
    /// 空闲调暗：合成器在画面上叠加半透明黑色遮罩
    SetDim {
        enabled: bool,
    },
    /// 查询焦点窗口几何，回复 `FocusedWindowGeometry`
    QueryFocusedWindow,
    /// 查询剪贴板历史，回复 `ClipboardList`
    ClipboardHistory,
    /// 把第 index 条历史放回剪贴板（新的在前）
    ClipboardPaste {
        index: usize,
    },
    /// 删除第 index 条历史
    ClipboardDelete {
        index: usize,
    },
    /// 切换勿扰模式（顶栏铃铛）
    ToggleDnd,
    /// 操作最新一条通知：优先触发其默认 action
    InvokeLatestNotification,
    ToggleAgentPanel,
    /// 确保 Agent 面板在前台（已在运行时不再切换）
    ShowAgentPanel,
    /// 聚焦或启动舞台标签对应的应用：terminal / browser / media
    ActivateApp {
        app: String,
    },
    /// 切换文件抽屉（舞台标签「文件」与文件架「＋」）
    ToggleFilesDrawer,
    /// AI 呈现位：在右半屏展示文件或媒体（kind: file | media）
    ShowPresent {
        kind: String,
        path: String,
    },
    /// 关闭呈现位（浏览器随之恢复全屏）
    ClosePresent,
    /// 查询呈现位状态，回复 `PresentChanged`
    PresentStatus,
    /// 切换明暗主题
    ToggleTheme,
    /// 应用指定主题包并持久化
    ApplyTheme {
        name: String,
    },
    /// 屏幕键盘输入的可打印文本，由合成器逐字符注入焦点窗口
    TypeText {
        text: String,
    },
    /// 屏幕键盘的特殊键（ENTER / BACK / TAB / ESC / LEFT 等）
    PressKey {
        key: String,
    },
    /// Agent 核心进程上报状态，由合成器转发给面板
    AgentStatus {
        state: String,
        detail: String,
    },
    /// Agent 核心进程上报回复正文，由合成器转发给面板
    AgentReply {
        text: String,
    },
    AgentPrompt {
        text: String,
    },
    /// Agent 核心上报副驾状态，合成器缓存后广播
    CopilotState {
        mode: String,
        task: String,
        detail: String,
    },
    /// 面板保存副驾设置，合成器缓存并广播
    CopilotSettings {
        observe: bool,
        /// ask | read-only | deny
        permissions: String,
        budget: f64,
    },
    /// 打开 Agent 工作台并切到模型连接页
    ShowAgentModel,
    /// 面板任务卡动作
    AgentControl {
        action: String,
    },
    /// Agent 核心上报步骤
    AgentStep {
        index: u32,
        total: u32,
        done: u32,
        title: String,
        state: String,
    },
    /// Agent 核心上报授权请求（id 为空表示收起）
    AgentPermission {
        id: String,
        title: String,
        detail: String,
    },
    /// Agent 核心上报 token / 花费 / 会话数
    AgentUsage {
        input: u64,
        output: u64,
        cost: f64,
        sessions: u32,
    },
    /// Agent 核心上报排队提示词（空表示无排队）
    AgentQueue { task: String },
    /// Agent 核心上报流式文本增量
    AgentDelta { id: String, text: String },
    /// Agent 核心上报执行过程快照
    AgentTrace { items: Vec<AgentTraceItem> },
    /// Agent 核心上报模型连接状态
    AgentModel {
        provider: String,
        model: String,
        #[serde(default)]
        base_url: String,
        state: String,
        detail: String,
    },
    /// 权限卡回复：response ∈ once / always / reject
    AgentPermissionReply { id: String, response: String },
    /// 打开 / 关闭 Agent 工作台（输出 / 执行过程 / 模型连接）
    ToggleAgentConsole,
    /// 查询当前模型连接
    AgentModelQuery,
    /// 测试模型连接（不发送模型请求）
    AgentModelTest {
        provider: String,
        model: String,
        base_url: String,
        api_key: String,
        preset: String,
    },
    /// 保存模型连接并重启引擎
    AgentModelSave {
        provider: String,
        model: String,
        base_url: String,
        api_key: String,
        preset: String,
    },
    /// 查询当前系统状态，回复五类 `*Changed` 事件
    QuerySystem,
    /// 打开 / 关闭控制中心
    ToggleControlCenter,
    /// 打开 / 关闭速览面板（世界时钟 / 天气 / 日历）
    ToggleGlance,
    SetVolume {
        percent: u32,
    },
    ToggleMute,
    ToggleMicMute,
    SetBrightness {
        percent: u32,
    },
    WifiSetEnabled {
        enabled: bool,
    },
    /// 扫描 Wi-Fi，回复 `WifiList`
    WifiScan,
    WifiConnect {
        ssid: String,
        password: String,
    },
    WifiDisconnect,
    BluetoothSetEnabled {
        enabled: bool,
    },
    /// 扫描蓝牙设备，回复 `BluetoothDevices`
    BluetoothScan,
    /// 已配对则连接/断开，未配对则先配对再连接
    BluetoothToggleDevice {
        address: String,
    },
    SetPowerProfile {
        profile: String,
    },
    /// lock / logout / suspend / reboot / poweroff
    PowerAction {
        action: String,
    },
    /// 查询安全状态，回复 `SecurityChanged`
    QuerySecurity,
    /// 开启 / 关闭 SSH（仅公钥登录 + 连接限速）
    SetSsh {
        enabled: bool,
    },
    /// 运行一次下行测速，回复 `SpeedResult`
    SpeedTest,
    /// 生成当前 Wi-Fi 的分享二维码，回复 `WifiQr`
    WifiShare,
    /// 打开系统门户登录页
    OpenPortal,
    Subscribe {
        name: String,
    },

    // ---- Will（意志）子系统 -------------------------------------------------
    // 说明：request_id 关联**仅在本 Will 子系统的新增变体中提供**；
    // 全局 D-IPC-4（现有 Request 无 request-reply 关联 ID）仍为独立未决项，
    // 本次改动不改变任何既有 Request 变体及其线上 JSON 形状。
    // 设计依据：aos-malleable-layer-deep-dive-2026-12-09.md:370-390。
    /// 读取意志快照，定向回复 `Event::WillSnapshot`
    WillGet {
        request_id: u64,
    },
    /// 提交一条点分路径意志变更，定向回复 `Event::WillApplied`
    WillPatch {
        request_id: u64,
        actor: String,
        path: String,
        new: serde_json::Value,
        reason: String,
    },
    /// 给当前意志状态打快照标签（记入账本，不改意图文档）
    WillSnapshot {
        request_id: u64,
        label: String,
    },
    /// 回滚到指定 generation（作为新账本条目追加）
    WillRollback {
        request_id: u64,
        to_generation: u64,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_roundtrip() {
        let ev = Event::WorkspaceChanged { index: 2, count: 9 };
        let text = serde_json::to_string(&ev).unwrap();
        assert_eq!(text, r#"{"type":"WorkspaceChanged","index":2,"count":9}"#);
        let back: Event = serde_json::from_str(&text).unwrap();
        assert_eq!(back, ev);
    }

    #[test]
    fn unit_variant_roundtrip() {
        let req = Request::ToggleLauncher;
        let text = serde_json::to_string(&req).unwrap();
        assert_eq!(text, r#"{"type":"ToggleLauncher"}"#);
        let back: Request = serde_json::from_str(&text).unwrap();
        assert_eq!(back, req);
    }

    #[test]
    fn focused_event_roundtrip() {
        let ev = Event::SurfaceFocused {
            id: 7,
            title: "终端".into(),
            app_id: "weston-terminal".into(),
        };
        let text = serde_json::to_string(&ev).unwrap();
        let back: Event = serde_json::from_str(&text).unwrap();
        assert_eq!(back, ev);
    }

    #[test]
    fn agent_messages_roundtrip() {
        let request = Request::AgentPrompt {
            text: "查看磁盘占用".into(),
        };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(text, r#"{"type":"AgentPrompt","text":"查看磁盘占用"}"#);
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);

        let event = Event::AgentStatus {
            state: "running".into(),
            detail: "df -h".into(),
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);

        let request = Request::AgentReply {
            text: "磁盘使用率 62%".into(),
        };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(text, r#"{"type":"AgentReply","text":"磁盘使用率 62%"}"#);
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);

        let event = Event::AgentReply {
            text: "磁盘使用率 62%".into(),
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);
    }

    #[test]
    fn copilot_messages_roundtrip() {
        let state = Event::CopilotState {
            mode: "busy".into(),
            task: "整理下载目录".into(),
            detail: "opencode 正在处理".into(),
        };
        let text = serde_json::to_string(&state).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), state);

        let observe = Event::CopilotSettings {
            observe: true,
            permissions: "read-only".into(),
            budget: 2.0,
        };
        let text = serde_json::to_string(&observe).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), observe);

        let control = Event::AgentControl {
            action: "pause".into(),
        };
        let text = serde_json::to_string(&control).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), control);

        let request = Request::CopilotState {
            mode: "paused".into(),
            task: "整理下载目录".into(),
            detail: "已暂停".into(),
        };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);

        let request = Request::CopilotSettings {
            observe: true,
            permissions: "deny".into(),
            budget: 5.0,
        };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);

        let request = Request::ShowAgentModel;
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(text, r#"{"type":"ShowAgentModel"}"#);
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);

        let request = Request::AgentControl {
            action: "takeover".into(),
        };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);
    }

    #[test]
    fn idle_messages_roundtrip() {
        let request = Request::SetDim { enabled: true };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(text, r#"{"type":"SetDim","enabled":true}"#);
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);

        let event = Event::SessionUnlocked;
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);
    }

    #[test]
    fn capture_messages_roundtrip() {
        let request = Request::QueryFocusedWindow;
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);

        let event = Event::FocusedWindowGeometry {
            x: 12,
            y: 34,
            width: 800,
            height: 600,
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);
    }

    #[test]
    fn glance_message_roundtrip() {
        let request = Request::ToggleGlance;
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(text, r#"{"type":"ToggleGlance"}"#);
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);
    }

    #[test]
    fn clipboard_messages_roundtrip() {
        let request = Request::ClipboardPaste { index: 3 };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);

        let event = Event::ClipboardList {
            items: vec![ClipboardItem {
                text: "hello".into(),
                created_at: 1,
            }],
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);
    }

    #[test]
    fn theme_messages_roundtrip() {
        let event = Event::ThemeChanged {
            theme: Box::new(
                crate::theme::load("nord")
                    .expect("内置 nord 主题应可用")
                    .active(false),
            ),
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);

        let request = Request::ToggleTheme;
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);

        let request = Request::ApplyTheme {
            name: "dracula".into(),
        };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);
    }

    #[test]
    fn keyboard_messages_roundtrip() {
        let text = serde_json::to_string(&Request::TypeText { text: "ls".into() }).unwrap();
        assert_eq!(
            serde_json::from_str::<Request>(&text).unwrap(),
            Request::TypeText { text: "ls".into() }
        );

        let text = serde_json::to_string(&Request::PressKey {
            key: "ENTER".into(),
        })
        .unwrap();
        assert_eq!(
            serde_json::from_str::<Request>(&text).unwrap(),
            Request::PressKey {
                key: "ENTER".into()
            }
        );
    }

    #[test]
    fn system_messages_roundtrip() {
        let request = Request::WifiConnect {
            ssid: "aos".into(),
            password: "secret".into(),
        };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);

        let request = Request::PowerAction {
            action: "reboot".into(),
        };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);

        let event = Event::AudioChanged {
            available: true,
            volume: 65,
            muted: false,
            mic_muted: true,
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);

        let event = Event::WifiList {
            items: vec![WifiNetwork {
                ssid: "aos".into(),
                signal: 78,
                secure: true,
                active: true,
            }],
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);

        let event = Event::BluetoothDevices {
            items: vec![BluetoothDevice {
                address: "AA:BB:CC:DD:EE:FF".into(),
                name: "耳机".into(),
                paired: true,
                connected: false,
            }],
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);
    }

    #[test]
    fn locale_messages_roundtrip() {
        let event = Event::LocaleChanged { lang: "en".into() };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(text, r#"{"type":"LocaleChanged","lang":"en"}"#);
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);
    }

    #[test]
    fn update_security_messages_roundtrip() {
        let event = Event::UpdateStatus {
            available: true,
            version: "0.1.2".into(),
            channel: "stable".into(),
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);

        let event = Event::SecurityChanged {
            ssh_enabled: false,
            firewall: true,
            sudo_active: true,
            sudo_until: "2026-11-17T09:00:00+08:00".into(),
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);

        let request = Request::SetSsh { enabled: true };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(text, r#"{"type":"SetSsh","enabled":true}"#);
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);

        let request = Request::QuerySecurity;
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);
    }

    #[test]
    fn network_detail_messages_roundtrip() {
        let event = Event::NetworkDetail {
            dns: "1.1.1.1,8.8.8.8".into(),
            gateway: "192.0.2.1".into(),
            band: "5 GHz · ch 44".into(),
            portal: false,
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);

        let event = Event::SpeedResult {
            down_kbps: 94_512,
            latency_ms: 38,
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);

        let event = Event::WifiQr {
            text: "WIFI:T:WPA;S:aos;P:secret;;".into(),
            path: "/run/user/1000/aos/wifi-qr.png".into(),
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);

        for request in [Request::SpeedTest, Request::WifiShare, Request::OpenPortal] {
            let text = serde_json::to_string(&request).unwrap();
            assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);
        }

        let event = Event::TailscaleChanged {
            installed: true,
            running: true,
            logged_in: false,
            ip: String::new(),
            hostname: "aos".into(),
            peers: 0,
            exit_node: String::new(),
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);
    }

    #[test]
    fn engine_messages_roundtrip() {
        let event = Event::AgentStep {
            index: 2,
            total: 5,
            done: 1,
            title: "运行 bash".into(),
            state: "running".into(),
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);

        let event = Event::AgentPermission {
            id: "per-1".into(),
            title: "bash".into(),
            detail: "mkdir -p ~/AOS".into(),
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);

        let event = Event::AgentUsage {
            input: 1200,
            output: 340,
            cost: 0.004,
            sessions: 3,
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);

        let event = Event::AgentQueue {
            task: "检查依赖更新".into(),
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);

        let event = Event::AgentDelta {
            id: "part-1".into(),
            text: "OK".into(),
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);

        let event = Event::AgentTrace {
            items: vec![AgentTraceItem {
                id: "part-2".into(),
                kind: "tool".into(),
                title: "bash".into(),
                detail: "ls -la".into(),
                state: "done".into(),
                ms: 42,
                tokens: 10,
                cost: 0.0,
            }],
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);

        let event = Event::AgentModel {
            provider: "opencode".into(),
            model: "deepseek-v4.1-flash-free".into(),
            base_url: "http://192.0.2.10:8092/v1".into(),
            state: "ready".into(),
            detail: String::new(),
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);

        let request = Request::AgentPermissionReply {
            id: "per-1".into(),
            response: "once".into(),
        };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);

        let request = Request::ToggleAgentConsole;
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(text, r#"{"type":"ToggleAgentConsole"}"#);
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);

        let request = Request::AgentModelSave {
            provider: "aos".into(),
            model: "qwen3".into(),
            base_url: "http://127.0.0.1:8080/v1".into(),
            api_key: "secret".into(),
            preset: "openai-compatible".into(),
        };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);
    }

    #[test]
    fn will_requests_roundtrip_with_request_id() {
        let get = Request::WillGet { request_id: 7 };
        let text = serde_json::to_string(&get).unwrap();
        assert_eq!(text, r#"{"type":"WillGet","request_id":7}"#);
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), get);

        let patch = Request::WillPatch {
            request_id: 9,
            actor: "agent".into(),
            path: "theme.package".into(),
            new: serde_json::json!("Tokyo Night"),
            reason: "user requested".into(),
        };
        let text = serde_json::to_string(&patch).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), patch);

        let snapshot = Request::WillSnapshot {
            request_id: 11,
            label: "before-upgrade".into(),
        };
        let text = serde_json::to_string(&snapshot).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), snapshot);

        let rollback = Request::WillRollback {
            request_id: 13,
            to_generation: 2,
        };
        let text = serde_json::to_string(&rollback).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), rollback);
    }

    #[test]
    fn will_events_keep_request_id_only_on_targeted_replies() {
        let applied = Event::WillApplied {
            request_id: 9,
            generation: 3,
            ok: true,
            error: String::new(),
        };
        let text = serde_json::to_string(&applied).unwrap();
        assert_eq!(
            text,
            r#"{"type":"WillApplied","request_id":9,"generation":3,"ok":true,"error":""}"#
        );
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), applied);

        let snapshot = Event::WillSnapshot {
            request_id: 7,
            generation: 2,
            theme_package: "Nord".into(),
        };
        let text = serde_json::to_string(&snapshot).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), snapshot);

        // 广播语义：WillChanged 不带 request_id
        let changed = Event::WillChanged {
            generation: 3,
            actor: "agent".into(),
            path: "theme.package".into(),
            reason: "user requested".into(),
        };
        let text = serde_json::to_string(&changed).unwrap();
        assert_eq!(
            text,
            r#"{"type":"WillChanged","generation":3,"actor":"agent","path":"theme.package","reason":"user requested"}"#
        );
        assert!(!text.contains("request_id"), "广播事件不得携带 request_id");
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), changed);
    }
}

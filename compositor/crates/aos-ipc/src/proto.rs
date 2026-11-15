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
    OutputResized {
        width: i32,
        height: i32,
        scale: f64,
    },
    /// 启动器显隐
    LauncherToggled { visible: bool },
    /// 会话已锁定
    SessionLocked,
    /// Agent 状态更新
    AgentStatus { state: String, detail: String },
}

/// Shell 进程 → 合成器的请求
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Request {
    SwitchWorkspace { index: usize },
    FocusSurface { id: u32 },
    CloseSurface { id: u32 },
    ToggleLauncher,
    Launch { command: Vec<String> },
    Lock,
    AgentPrompt { text: String },
    Subscribe { name: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_roundtrip() {
        let ev = Event::WorkspaceChanged {
            index: 2,
            count: 9,
        };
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
}

//! `org.freedesktop.Notifications` D-Bus 服务
//!
//! 服务运行在独立线程里，只负责协议解析、id 分配与信号回发；
//! 弹窗、动作与超时由 UI 主循环处理，两边用标准库 channel 通信。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

use zbus::zvariant::OwnedValue;

/// 一条收到的通知
#[derive(Debug, Clone)]
pub struct Incoming {
    pub id: u32,
    pub app: String,
    pub summary: String,
    pub body: String,
    /// 图标名或绝对路径
    pub icon: String,
    /// 动作对（key, label）
    pub actions: Vec<(String, String)>,
    /// 毫秒；`-1` 表示不自动消失，`0` 表示用服务端默认值
    pub expire_ms: i32,
}

/// D-Bus 服务 → UI 主循环
#[derive(Debug, Clone)]
pub enum Command {
    Notify(Incoming),
    Close(u32),
}

/// UI 主循环 → D-Bus 服务
#[derive(Debug, Clone)]
pub enum Outgoing {
    ActionInvoked { id: u32, action: String },
    Closed { id: u32, reason: u32 },
}

/// D-Bus 接口实现
pub struct NotificationService {
    tx: Sender<Command>,
    next_id: AtomicU32,
}

impl NotificationService {
    fn new(tx: Sender<Command>) -> Self {
        Self {
            tx,
            next_id: AtomicU32::new(0),
        }
    }
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl NotificationService {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
    ) -> u32 {
        let id = if replaces_id != 0 {
            replaces_id
        } else {
            self.next_id.fetch_add(1, Ordering::Relaxed) + 1
        };
        // notify-send 等客户端把图标放在 hints 里，取不到时退回 app_icon
        let icon = ["image-path", "image_path"]
            .iter()
            .find_map(|key| hints.get(*key))
            .and_then(|value| value.downcast_ref::<String>().ok())
            .filter(|value| !value.is_empty())
            .unwrap_or(app_icon);
        // actions 是 (key, label) 成对出现的扁平数组
        let actions = actions
            .chunks(2)
            .filter_map(|pair| match pair {
                [key, label] => Some((key.clone(), label.clone())),
                _ => None,
            })
            .collect();
        let _ = self.tx.send(Command::Notify(Incoming {
            id,
            app: app_name,
            summary,
            body,
            icon,
            actions,
            expire_ms: expire_timeout,
        }));
        id
    }

    fn close_notification(&self, id: u32) {
        let _ = self.tx.send(Command::Close(id));
    }

    fn get_capabilities(&self) -> Vec<String> {
        vec![
            "body".to_string(),
            "actions".to_string(),
            "persistence".to_string(),
        ]
    }

    fn get_server_information(&self) -> (String, String, String, String) {
        (
            "aos-notifyd".to_string(),
            "AOS".to_string(),
            env!("CARGO_PKG_VERSION").to_string(),
            "1.2".to_string(),
        )
    }
}

/// 在独立线程中注册 D-Bus 名称并保持连接
pub fn serve(tx: Sender<Command>, outgoing: Receiver<Outgoing>) -> zbus::Result<()> {
    let connection = zbus::blocking::Connection::session()?;
    connection.object_server().at(
        "/org/freedesktop/Notifications",
        NotificationService::new(tx),
    )?;
    connection.request_name("org.freedesktop.Notifications")?;
    tracing::info!("通知服务已注册 org.freedesktop.Notifications");

    loop {
        match outgoing.recv_timeout(Duration::from_secs(30)) {
            Ok(Outgoing::ActionInvoked { id, action }) => {
                if let Err(error) = connection.emit_signal(
                    None::<&str>,
                    "/org/freedesktop/Notifications",
                    "org.freedesktop.Notifications",
                    "ActionInvoked",
                    &(id, action.as_str()),
                ) {
                    tracing::warn!(%error, "发送 ActionInvoked 失败");
                }
            }
            Ok(Outgoing::Closed { id, reason }) => {
                if let Err(error) = connection.emit_signal(
                    None::<&str>,
                    "/org/freedesktop/Notifications",
                    "org.freedesktop.Notifications",
                    "NotificationClosed",
                    &(id, reason),
                ) {
                    tracing::warn!(%error, "发送 NotificationClosed 失败");
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                tracing::warn!("通知 UI 已退出，D-Bus 服务结束");
                return Ok(());
            }
        }
        if connection.is_closed() {
            tracing::warn!("D-Bus 连接已断开");
            return Ok(());
        }
    }
}

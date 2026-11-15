//! `org.freedesktop.Notifications` D-Bus 服务
//!
//! 服务运行在独立线程里，只负责协议解析与 id 分配；
//! 弹窗与超时由 UI 主循环处理，两边用标准库 channel 通信。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;

use zbus::zvariant::OwnedValue;

/// 一条收到的通知
#[derive(Debug, Clone)]
pub struct Incoming {
    pub id: u32,
    pub app: String,
    pub summary: String,
    pub body: String,
    /// 毫秒；`-1` 表示不自动消失，`0` 表示用服务端默认值
    pub expire_ms: i32,
}

/// UI 主循环要处理的动作
#[derive(Debug, Clone)]
pub enum Command {
    Notify(Incoming),
    Close(u32),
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
        // C2 不渲染图标与 action 按钮，直接降级为纯文本
        let _ = (app_icon, actions, hints);

        let id = if replaces_id != 0 {
            replaces_id
        } else {
            self.next_id.fetch_add(1, Ordering::Relaxed) + 1
        };
        let _ = self.tx.send(Command::Notify(Incoming {
            id,
            app: app_name,
            summary,
            body,
            expire_ms: expire_timeout,
        }));
        id
    }

    fn close_notification(&self, id: u32) {
        let _ = self.tx.send(Command::Close(id));
    }

    fn get_capabilities(&self) -> Vec<String> {
        vec!["body".to_string(), "persistence".to_string()]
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
pub fn serve(tx: Sender<Command>) -> zbus::Result<()> {
    let connection = zbus::blocking::Connection::session()?;
    connection.object_server().at(
        "/org/freedesktop/Notifications",
        NotificationService::new(tx),
    )?;
    connection.request_name("org.freedesktop.Notifications")?;
    tracing::info!("通知服务已注册 org.freedesktop.Notifications");

    // 连接丢给别人时退出线程，避免 UI 继续空等
    loop {
        std::thread::sleep(std::time::Duration::from_secs(30));
        if connection.is_closed() {
            tracing::warn!("D-Bus 连接已断开");
            return Ok(());
        }
    }
}

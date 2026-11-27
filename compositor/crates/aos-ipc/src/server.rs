//! `aos-ipc` 的 Unix socket 服务端
//!
//! 由合成器持有。所有操作都是非阻塞的：主循环每帧调用 [`IpcServer::poll`] 取请求，
//! 状态变化时调用 [`IpcServer::broadcast`] 推给已订阅的 Shell 进程。

use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

use tracing::{debug, warn};

use crate::proto::{Event, Request};

struct Client {
    stream: UnixStream,
    /// 尚未解析的字节
    rx: Vec<u8>,
    /// `Subscribe` 上报的名字，仅用于日志
    name: Option<String>,
}

/// IPC 服务端
pub struct IpcServer {
    listener: UnixListener,
    path: PathBuf,
    clients: Vec<Client>,
}

impl IpcServer {
    /// 绑定 socket。
    ///
    /// 会自动创建父目录，并清理上次异常退出遗留的 socket 文件。
    pub fn bind(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        match fs::remove_file(&path) {
            Ok(()) => debug!(path = %path.display(), "清理遗留 socket"),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }

        let listener = UnixListener::bind(&path)?;
        listener.set_nonblocking(true)?;
        debug!(path = %path.display(), "IPC 服务端就绪");

        Ok(Self {
            listener,
            path,
            clients: Vec::new(),
        })
    }

    /// socket 文件路径
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 取走本轮的请求。
    ///
    /// 不阻塞；解析失败的单行会被丢弃并记日志，不会影响其他客户端。
    pub fn poll(&mut self) -> Vec<Request> {
        self.accept_new_clients();

        let mut requests = Vec::new();
        let mut dropped = Vec::new();

        for (index, client) in self.clients.iter_mut().enumerate() {
            let mut chunk = [0u8; 4096];
            loop {
                match client.stream.read(&mut chunk) {
                    Ok(0) => {
                        dropped.push(index);
                        break;
                    }
                    Ok(n) => client.rx.extend_from_slice(&chunk[..n]),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) => {
                        warn!(client = ?client.name, error = %e, "读取 IPC 客户端失败");
                        dropped.push(index);
                        break;
                    }
                }
            }

            while let Some(newline) = client.rx.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = client.rx.drain(..=newline).collect();
                let line = &line[..line.len() - 1];
                if line.is_empty() {
                    continue;
                }
                match serde_json::from_slice::<Request>(line) {
                    Ok(request) => {
                        if let Request::Subscribe { name } = &request {
                            client.name = Some(name.clone());
                            debug!(name, "客户端订阅");
                        }
                        requests.push(request);
                    }
                    Err(e) => warn!(error = %e, "无法解析 IPC 请求，已丢弃"),
                }
            }
        }

        for index in dropped.into_iter().rev() {
            self.clients.remove(index);
        }

        if !requests.is_empty() {
            debug!(
                count = requests.len(),
                clients = self.clients.len(),
                "IPC 请求到达"
            );
        }
        requests
    }

    /// 向所有已连接客户端广播事件
    pub fn broadcast(&mut self, event: &Event) {
        let mut line = match serde_json::to_vec(event) {
            Ok(bytes) => bytes,
            Err(e) => {
                warn!(error = %e, "序列化 IPC 事件失败");
                return;
            }
        };
        line.push(b'\n');

        self.clients.retain_mut(|client| {
            // 只推送给显式订阅的客户端。未订阅方（如启动器）不读广播，
            // 带着未读数据退出会让内核回 RST，可能连带丢掉它刚发的请求。
            if client.name.is_none() {
                return true;
            }
            match client.stream.write_all(&line) {
                Ok(()) => true,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    // 对端处理不过来时丢弃这一条，不阻塞合成器
                    warn!(client = ?client.name, "IPC 客户端写满，丢弃事件");
                    true
                }
                // 对端已退出（EPIPE）：先保留连接，让本帧的 `poll` 读完
                // socket 里尚未解析的请求再按 EOF 移除。直接删掉会丢掉
                // 「发完命令立刻退出」的客户端（如命令菜单、启动器）的请求。
                Err(_) => true,
            }
        });
    }

    /// 当前连接数，用于决定是否需要推送状态快照
    pub fn client_count(&self) -> usize {
        self.clients.len()
    }

    fn accept_new_clients(&mut self) {
        loop {
            match self.listener.accept() {
                Ok((stream, _addr)) => {
                    if stream.set_nonblocking(true).is_err() {
                        continue;
                    }
                    debug!("新的 IPC 客户端接入");
                    self.clients.push(Client {
                        stream,
                        rx: Vec::new(),
                        name: None,
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => {
                    warn!(error = %e, "accept IPC 连接失败");
                    break;
                }
            }
        }
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::IpcClient;
    use std::time::{Duration, Instant};

    fn temp_dir(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("aos-ipc-test-{}-{tag}", std::process::id()))
    }

    #[test]
    fn server_receives_request_from_client() {
        let dir = temp_dir("req");
        let _ = fs::remove_dir_all(&dir);
        let path = crate::socket_path_in(&dir);

        let mut server = IpcServer::bind(&path).unwrap();
        let mut client = IpcClient::connect(&path).unwrap();
        client.send(&Request::SwitchWorkspace { index: 3 }).unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut got = Vec::new();
        while Instant::now() < deadline && got.is_empty() {
            got = server.poll();
            if got.is_empty() {
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        assert_eq!(got, vec![Request::SwitchWorkspace { index: 3 }]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn client_receives_broadcast_event() {
        let dir = temp_dir("evt");
        let _ = fs::remove_dir_all(&dir);
        let path = crate::socket_path_in(&dir);

        let mut server = IpcServer::bind(&path).unwrap();
        let mut client = IpcClient::connect(&path).unwrap();
        client
            .send(&Request::Subscribe {
                name: "test".into(),
            })
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && server.client_count() == 0 {
            server.poll();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(server.client_count() > 0, "客户端没有接入");

        let event = Event::WorkspaceChanged { index: 1, count: 9 };
        server.broadcast(&event);

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut got = Vec::new();
        while Instant::now() < deadline && got.is_empty() {
            got = client.poll();
            if got.is_empty() {
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        assert_eq!(got, vec![event]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn client_detects_server_shutdown() {
        // 合成器重启/退出后，客户端必须能察觉并重连，
        // 否则会永远订阅一个不再有事件的 socket。
        let dir = temp_dir("shutdown");
        let _ = fs::remove_dir_all(&dir);
        let path = crate::socket_path_in(&dir);

        let mut server = IpcServer::bind(&path).unwrap();
        let mut client = IpcClient::connect(&path).unwrap();
        client
            .send(&Request::Subscribe {
                name: "panel".into(),
            })
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && server.client_count() == 0 {
            server.poll();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(server.client_count() > 0, "客户端没有接入");
        assert!(!client.is_closed());

        drop(server);

        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && !client.is_closed() {
            let _ = client.poll();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(client.is_closed(), "合成器退出后客户端未察觉");
        assert!(client.send(&Request::ToggleTheme).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_socket_file_is_replaced() {
        let dir = temp_dir("stale");
        let _ = fs::remove_dir_all(&dir);
        let path = crate::socket_path_in(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, b"leftover").unwrap();

        let server = IpcServer::bind(&path).unwrap();
        assert_eq!(server.path(), path.as_path());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn request_survives_client_exit_before_poll() {
        // 菜单/启动器发送请求后立刻退出：同一帧里广播先遇到 EPIPE，
        // 不能因此丢掉 socket 中尚未读取的请求。
        let dir = temp_dir("exit-before-poll");
        let _ = fs::remove_dir_all(&dir);
        let path = crate::socket_path_in(&dir);

        let mut server = IpcServer::bind(&path).unwrap();
        let mut client = IpcClient::connect(&path).unwrap();
        client
            .send(&Request::Subscribe {
                name: "menu".into(),
            })
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && server.poll().is_empty() {
            std::thread::sleep(Duration::from_millis(10));
        }

        client.send(&Request::ToggleTheme).unwrap();
        drop(client);

        // 模拟 Wayland 断连触发的广播：此时对端已关闭，写会得到 EPIPE
        server.broadcast(&Event::ThemeChanged {
            theme: Box::new(crate::theme::ThemePackage::default().active(false)),
        });

        let requests = server.poll();
        assert!(
            requests.iter().any(|r| matches!(r, Request::ToggleTheme)),
            "退出客户端发送的请求被丢弃：{requests:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

//! `aos-ipc` 的客户端，Shell 各进程使用

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;

use tracing::warn;

use crate::proto::{Event, Request};

/// IPC 客户端
pub struct IpcClient {
    stream: UnixStream,
    rx: Vec<u8>,
}

impl IpcClient {
    /// 连接到合成器
    pub fn connect(path: impl AsRef<Path>) -> io::Result<Self> {
        let stream = UnixStream::connect(path)?;
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream,
            rx: Vec::new(),
        })
    }

    /// 发送一个请求
    pub fn send(&mut self, request: &Request) -> io::Result<()> {
        let mut line = serde_json::to_vec(request)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        line.push(b'\n');
        self.stream.write_all(&line)
    }

    /// 取走已到达的事件，不阻塞
    pub fn poll(&mut self) -> Vec<Event> {
        let mut chunk = [0u8; 4096];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => self.rx.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => {
                    warn!(error = %e, "读取 IPC 事件失败");
                    break;
                }
            }
        }

        let mut events = Vec::new();
        while let Some(newline) = self.rx.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.rx.drain(..=newline).collect();
            let line = &line[..line.len() - 1];
            if line.is_empty() {
                continue;
            }
            match serde_json::from_slice::<Event>(line) {
                Ok(event) => events.push(event),
                Err(e) => warn!(error = %e, "无法解析 IPC 事件，已丢弃"),
            }
        }
        events
    }
}

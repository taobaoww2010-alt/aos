//! 坞内播放：GStreamer 解码成 RGBA 帧，按坞宽缩放后交给 Slint 呈现
//!
//! 用 `gst-launch-1.0 playbin` 播放，视频分支缩放到坞宽（不足补黑边）写到
//! stdout，读帧线程按固定帧长取帧塞进通道，由 HUD 的 Tick 在 UI 线程取走；
//! 音频交给 autoaudiosink。暂停/继续用 SIGSTOP/SIGCONT，停止直接杀进程。

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// 一帧 RGBA 的字节数
fn frame_bytes(width: u32, height: u32) -> usize {
    (width as usize) * (height as usize) * 4
}

/// 坞内播放实例：持有解码进程、读帧线程与最新一帧
pub struct Player {
    child: Child,
    paused: bool,
    width: u32,
    height: u32,
    frames: Receiver<Vec<u8>>,
    latest: Option<Vec<u8>>,
    /// 解码进程已结束（播完或出错）
    ended: bool,
}

impl Player {
    /// 开始播放：`width/height` 为坞内画面尺寸
    pub fn start(path: &Path, width: u32, height: u32) -> Option<Self> {
        let gst = find_gst()?;
        // playbin 自带音视频分流；视频交给自定义 sink 链，无视频流时该链不参与
        let chain = format!(
            "videoconvert ! videoscale add-borders=true ! \
             video/x-raw,format=RGBA,width={width},height={height} ! fdsink sync=true"
        );
        let stderr = std::fs::File::create("/tmp/aos-player.err")
            .map(Stdio::from)
            .unwrap_or_else(|_| Stdio::null());
        let mut child = Command::new(gst)
            .args([
                "-q",
                "playbin",
                &format!("uri={}", file_uri(path)),
                &format!("video-sink={chain}"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .spawn()
            .map_err(|error| tracing::warn!(%error, "拉起 gst-launch-1.0 失败"))
            .ok()?;
        tracing::info!(pid = child.id(), width, height, "坞内播放进程已启动");

        let mut stdout = child.stdout.take()?;
        let (tx, frames) = mpsc::sync_channel::<Vec<u8>>(2);
        std::thread::spawn(move || {
            let mut buf = vec![0u8; frame_bytes(width, height)];
            let mut frames = 0usize;
            while stdout.read_exact(&mut buf).is_ok() {
                frames += 1;
                // 解码快于渲染时丢帧，保证画面跟得上
                if tx.try_send(buf.clone()).is_err() {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            tracing::info!(frames, "坞内播放读帧结束");
        });

        Some(Self {
            child,
            paused: false,
            width,
            height,
            frames,
            latest: None,
            ended: false,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// 解码线程已收尾（播完或进程退出）
    pub fn ended(&self) -> bool {
        self.ended
    }

    /// 取走最新一帧（渲染线程每 Tick 调一次）
    pub fn take_frame(&mut self) -> Option<Vec<u8>> {
        loop {
            match self.frames.try_recv() {
                Ok(frame) => self.latest = Some(frame),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.ended = true;
                    break;
                }
            }
        }
        self.latest.take()
    }

    /// 暂停 / 继续（进程级冻结，音频一起停）
    pub fn toggle_pause(&mut self) -> bool {
        let signal = if self.paused {
            libc::SIGCONT
        } else {
            libc::SIGSTOP
        };
        if unsafe { libc::kill(self.child.id() as i32, signal) } == 0 {
            self.paused = !self.paused;
        }
        self.paused
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn find_gst() -> Option<&'static str> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|dir| dir.join("gst-launch-1.0"))
        .find(|candidate| candidate.is_file())
        .map(|_| "gst-launch-1.0")
}

/// 简单转义：空格与百分号，足够覆盖常见文件名
fn file_uri(path: &Path) -> String {
    let mut text = path.display().to_string();
    text = text.replace('%', "%25").replace(' ', "%20");
    format!("file://{text}")
}

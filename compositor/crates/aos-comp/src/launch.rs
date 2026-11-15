//! 按需启动外部程序
//!
//! 启动器与普通应用都由合成器 spawn，子进程继承 Wayland / IPC 环境变量。

use std::io;
use std::process::{Child, Command};
use std::sync::OnceLock;

use crate::ipc_bridge;
use crate::state::AosState;

/// 本合成器的 Wayland socket 名，由 `main` 在绑定后写入
static WAYLAND_DISPLAY: OnceLock<String> = OnceLock::new();

/// 记录 socket 名，供子进程环境使用
pub fn set_wayland_display(name: &str) {
    let _ = WAYLAND_DISPLAY.set(name.to_string());
}

/// 构造一个连回本合成器的命令
fn command(program: &str, args: &[String]) -> Command {
    let mut command = Command::new(program);
    command.args(args);
    if let Some(display) = WAYLAND_DISPLAY.get() {
        command.env("WAYLAND_DISPLAY", display);
    }
    command
}

/// 启动一个命令
pub fn spawn(command_line: &[String]) -> io::Result<Child> {
    let Some((program, args)) = command_line.split_first() else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "启动命令为空"));
    };
    command(program, args).spawn()
}

/// 启动器可执行文件，可用 `AOS_LAUNCHER` 覆盖（开发时指向 target/debug）
fn launcher_binary() -> String {
    std::env::var("AOS_LAUNCHER").unwrap_or_else(|_| "aos-launcher".to_string())
}

/// 唤起或关闭启动器
///
/// 启动器是进程级一次性组件：正在运行说明本次按键是关闭请求，
/// 否则 spawn 一个新实例，由它自己显示遮罩并取得独占键盘。
pub fn toggle_launcher(state: &mut AosState) {
    if let Some(mut child) = state.launcher.take() {
        match child.try_wait() {
            Ok(Some(_)) => {
                // 已经自行退出，继续拉起新实例
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                tracing::info!("关闭启动器");
                ipc_bridge::broadcast_launcher(state, false);
                return;
            }
            Err(error) => tracing::warn!(%error, "无法查询启动器状态"),
        }
    }

    let binary = launcher_binary();
    match command(&binary, &[]).spawn() {
        Ok(child) => {
            state.launcher = Some(child);
            tracing::info!(binary, "拉起启动器");
            ipc_bridge::broadcast_launcher(state, true);
        }
        Err(error) => tracing::warn!(binary, %error, "启动器拉起失败"),
    }
}

/// 回收已经退出的启动器，避免留下僵尸进程
pub fn reap_launcher(state: &mut AosState) {
    let Some(mut child) = state.launcher.take() else {
        return;
    };
    match child.try_wait() {
        Ok(None) => state.launcher = Some(child),
        Ok(Some(status)) => {
            tracing::info!(?status, "启动器已退出");
            ipc_bridge::broadcast_launcher(state, false);
        }
        Err(error) => {
            tracing::warn!(%error, "无法查询启动器状态");
            state.launcher = Some(child);
        }
    }
}

/// 启动一个应用（来自启动器的 IPC `Launch`）
pub fn launch_command(command: &[String]) {
    match spawn(command) {
        Ok(child) => tracing::info!(pid = child.id(), ?command, "启动应用"),
        Err(error) => tracing::warn!(?command, %error, "应用启动失败"),
    }
}

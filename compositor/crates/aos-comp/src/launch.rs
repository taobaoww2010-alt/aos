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
/// XWayland 的 DISPLAY，X11 WM 就绪后写入；所有子进程自动继承
static X11_DISPLAY: OnceLock<String> = OnceLock::new();

/// 记录 socket 名，供子进程环境使用
pub fn set_wayland_display(name: &str) {
    let _ = WAYLAND_DISPLAY.set(name.to_string());
}

/// 记录 XWayland 的 display 号
pub fn set_x11_display(number: u32) {
    let _ = X11_DISPLAY.set(format!(":{number}"));
}

/// 构造一个连回本合成器的命令
fn command(program: &str, args: &[String]) -> Command {
    let mut command = Command::new(program);
    command.args(args);
    if let Some(display) = WAYLAND_DISPLAY.get() {
        command.env("WAYLAND_DISPLAY", display);
    }
    if let Some(display) = X11_DISPLAY.get() {
        command.env("DISPLAY", display);
    }
    // GTK 应用优先走 Wayland，才能跟随输出 2 倍缩放
    command.env("GDK_BACKEND", "wayland,x11");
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

/// 锁屏可执行文件，可用 `AOS_LOCK` 覆盖
fn lock_binary() -> String {
    std::env::var("AOS_LOCK").unwrap_or_else(|_| "aos-lock".to_string())
}

/// Agent 面板可执行文件，可用 `AOS_AGENT_PANEL` 覆盖
fn agent_panel_binary() -> String {
    std::env::var("AOS_AGENT_PANEL").unwrap_or_else(|_| "aos-agent-panel".to_string())
}

/// HUD 可执行文件（文件抽屉），可用 `AOS_HUD` 覆盖
fn hud_binary() -> String {
    std::env::var("AOS_HUD").unwrap_or_else(|_| "aos-hud".to_string())
}

/// 截图工具可执行文件，可用 `AOS_CAPTURE` 覆盖
fn capture_binary() -> String {
    std::env::var("AOS_CAPTURE").unwrap_or_else(|_| "aos-capture".to_string())
}

/// 剪贴板面板可执行文件，可用 `AOS_CLIPBOARD` 覆盖
fn clipboard_binary() -> String {
    std::env::var("AOS_CLIPBOARD").unwrap_or_else(|_| "aos-clipboard".to_string())
}

/// 控制中心可执行文件，可用 `AOS_CONTROL` 覆盖
fn control_binary() -> String {
    std::env::var("AOS_CONTROL").unwrap_or_else(|_| "aos-control".to_string())
}

/// 速览面板可执行文件，可用 `AOS_GLANCE` 覆盖
fn glance_binary() -> String {
    std::env::var("AOS_GLANCE").unwrap_or_else(|_| "aos-glance".to_string())
}

/// 命令菜单可执行文件，可用 `AOS_MENU` 覆盖
fn menu_binary() -> String {
    std::env::var("AOS_MENU").unwrap_or_else(|_| "aos-menu".to_string())
}

/// 主题选择器可执行文件，可用 `AOS_THEME_PICKER` 覆盖
fn theme_picker_binary() -> String {
    std::env::var("AOS_THEME_PICKER").unwrap_or_else(|_| "aos-theme".to_string())
}

/// 唤起或关闭主题选择器
pub fn toggle_theme_picker(state: &mut AosState) {
    if let Some(mut child) = state.theme_picker.take() {
        match child.try_wait() {
            Ok(Some(_)) => {}
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                tracing::info!("关闭主题选择器");
                return;
            }
            Err(error) => tracing::warn!(%error, "无法查询主题选择器状态"),
        }
    }

    let binary = theme_picker_binary();
    let args = vec!["picker".to_string()];
    match command(&binary, &args).spawn() {
        Ok(child) => {
            state.theme_picker = Some(child);
            tracing::info!(binary, "拉起主题选择器");
        }
        Err(error) => tracing::warn!(binary, %error, "主题选择器拉起失败"),
    }
}

/// 唤起或关闭控制中心
pub fn toggle_control_center(state: &mut AosState) {
    if let Some(mut child) = state.control_center.take() {
        match child.try_wait() {
            Ok(Some(_)) => {}
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                tracing::info!("关闭控制中心");
                return;
            }
            Err(error) => tracing::warn!(%error, "无法查询控制中心状态"),
        }
    }

    let binary = control_binary();
    match command(&binary, &[]).spawn() {
        Ok(child) => {
            state.control_center = Some(child);
            tracing::info!(binary, "拉起控制中心");
        }
        Err(error) => tracing::warn!(binary, %error, "控制中心拉起失败"),
    }
}

/// 唤起或关闭速览面板
pub fn toggle_glance(state: &mut AosState) {
    if let Some(mut child) = state.glance.take() {
        match child.try_wait() {
            Ok(Some(_)) => {}
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                tracing::info!("关闭速览面板");
                return;
            }
            Err(error) => tracing::warn!(%error, "无法查询速览面板状态"),
        }
    }

    let binary = glance_binary();
    match command(&binary, &[]).spawn() {
        Ok(child) => {
            state.glance = Some(child);
            tracing::info!(binary, "拉起速览面板");
        }
        Err(error) => tracing::warn!(binary, %error, "速览面板拉起失败"),
    }
}

/// 唤起或关闭命令菜单
pub fn toggle_menu(state: &mut AosState) {
    if let Some(mut child) = state.menu.take() {
        match child.try_wait() {
            Ok(Some(_)) => {}
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                tracing::info!("关闭命令菜单");
                return;
            }
            Err(error) => tracing::warn!(%error, "无法查询命令菜单状态"),
        }
    }

    let binary = menu_binary();
    match command(&binary, &[]).spawn() {
        Ok(child) => {
            state.menu = Some(child);
            tracing::info!(binary, "拉起命令菜单");
        }
        Err(error) => tracing::warn!(binary, %error, "命令菜单拉起失败"),
    }
}

/// 唤起或关闭文件抽屉（左观测栏右侧的浮层）
pub fn toggle_files_drawer(state: &mut AosState) {
    if let Some(mut child) = state.files_drawer.take() {
        match child.try_wait() {
            Ok(Some(_)) => {}
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                tracing::info!("关闭文件抽屉");
                return;
            }
            Err(error) => tracing::warn!(%error, "无法查询文件抽屉状态"),
        }
    }

    let binary = hud_binary();
    let args = vec!["--region".to_string(), "bottom".to_string()];
    match command(&binary, &args).spawn() {
        Ok(child) => {
            state.files_drawer = Some(child);
            tracing::info!(binary, "拉起文件抽屉");
        }
        Err(error) => tracing::warn!(binary, %error, "文件抽屉拉起失败"),
    }
}

/// 打开 AI 呈现位（右半屏），展示文件或媒体
///
/// 呈现位是 layer surface（独占区 = 屏宽一半），合成器据此把舞台让到左半，
/// 因此这里只负责拉起进程；窗口让位由 layer 独占区自动完成。
pub fn show_present(state: &mut AosState, kind: &str, path: &str) {
    // 同一内容重复请求直接忽略，避免一次任务里界面闪一下
    if state.present.is_some() && state.present_kind == kind && state.present_path == path {
        return;
    }
    close_present(state, false);
    // 右侧同一条侧带只允许一个面板：副驾让位（收起，不并排）
    hide_agent_panel(state);
    let binary = hud_binary();
    let args = vec![
        "--region".to_string(),
        "present".to_string(),
        "--kind".to_string(),
        kind.to_string(),
        "--path".to_string(),
        path.to_string(),
    ];
    match command(&binary, &args).spawn() {
        Ok(child) => {
            state.present = Some(child);
            state.present_kind = kind.to_string();
            state.present_path = path.to_string();
            tracing::info!(kind, path, "拉起 AI 呈现位");
        }
        Err(error) => tracing::warn!(binary, %error, "呈现位拉起失败"),
    }
    crate::ipc_bridge::broadcast_present(state);
}

/// 关闭呈现位；`broadcast` 为 false 时由调用方负责广播
pub fn close_present(state: &mut AosState, broadcast: bool) {
    if let Some(mut child) = state.present.take() {
        let _ = child.kill();
        let _ = child.wait();
        tracing::info!("关闭 AI 呈现位");
    }
    state.present_kind.clear();
    // present_path 保留为“最近一次交付”，供键位再次唤起
    if broadcast {
        crate::ipc_bridge::broadcast_present(state);
    }
}

/// Super+Shift+F / M：有呈现位就收起，没有就按 kind 重新打开最近一次内容
pub fn toggle_present(state: &mut AosState, kind: &str) {
    if state.present.is_some() {
        close_present(state, true);
        return;
    }
    let path = if state.present_path.is_empty() {
        std::env::var("HOME").unwrap_or_else(|_| "/".to_string())
    } else {
        state.present_path.clone()
    };
    show_present(state, kind, &path);
}

/// 拉起截图菜单或直接截图
pub fn spawn_capture(state: &mut AosState, args: &[&str]) {    spawn_helper(state, &capture_binary(), args);
}

/// 拉起剪贴板历史面板
pub fn spawn_clipboard(state: &mut AosState) {
    spawn_helper(state, &clipboard_binary(), &[]);
}

/// 拉起一个用完即退的辅助进程并登记回收
fn spawn_helper(state: &mut AosState, binary: &str, args: &[&str]) {
    let args: Vec<String> = args.iter().map(|item| item.to_string()).collect();
    match command(binary, &args).spawn() {
        Ok(child) => {
            state.helpers.push(child);
            tracing::info!(binary, ?args, "拉起辅助进程");
        }
        Err(error) => tracing::warn!(binary, %error, "辅助进程拉起失败"),
    }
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

/// 拉起诉锁屏；已经在运行时不重复拉起
///
/// 锁屏进程被杀死不代表解锁：会话保持锁定，需要重新认证。
pub fn spawn_lock(state: &mut AosState) {
    if let Some(mut child) = state.lock_child.take() {
        match child.try_wait() {
            Ok(None) => {
                tracing::info!("锁屏已在运行");
                state.lock_child = Some(child);
                return;
            }
            Ok(Some(status)) => tracing::info!(?status, "锁屏进程已退出，重新拉起"),
            Err(error) => tracing::warn!(%error, "无法查询锁屏状态"),
        }
    }

    let binary = lock_binary();
    match command(&binary, &[]).spawn() {
        Ok(child) => {
            state.lock_child = Some(child);
            tracing::info!(binary, "拉起锁屏");
        }
        Err(error) => tracing::warn!(binary, %error, "锁屏拉起失败"),
    }
}

/// Quake 下拉终端命令；`AOS_QUAKE_TERMINAL` 可覆盖整条命令（含参数）
fn quake_command() -> Vec<String> {
    std::env::var("AOS_QUAKE_TERMINAL")
        .unwrap_or_else(|_| "foot --app-id=aos-quake".to_string())
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// 唤起或关闭 Quake 下拉终端
pub fn toggle_quake(state: &mut AosState) {
    if let Some(mut child) = state.quake.take() {
        match child.try_wait() {
            Ok(Some(_)) => {}
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                tracing::info!("关闭 Quake 控制台");
                return;
            }
            Err(error) => tracing::warn!(%error, "无法查询 Quake 控制台状态"),
        }
    }

    let parts = quake_command();
    let Some((program, args)) = parts.split_first() else {
        return;
    };
    match command(program, args).spawn() {
        Ok(child) => {
            state.quake = Some(child);
            state.quake_pending = true;
            tracing::info!(program, ?args, "拉起 Quake 控制台");
        }
        Err(error) => tracing::warn!(program, %error, "Quake 控制台拉起失败"),
    }
}

/// 收起 Agent 面板（若未运行则什么也不做）
///
/// 进入「应用操作」时调用：点舞台标签切应用，副驾浮层会遮挡窗口，
/// 先收起再聚焦，避免用户看到半个窗口。
pub fn hide_agent_panel(state: &mut AosState) {
    if let Some(mut child) = state.agent_panel.take() {
        if matches!(child.try_wait(), Ok(None)) {
            let _ = child.kill();
            let _ = child.wait();
            tracing::info!("收起 Agent 面板");
        }
    }
}

/// 唤起或关闭 Agent 面板
pub fn toggle_agent_panel(state: &mut AosState) {
    if let Some(mut child) = state.agent_panel.take() {
        match child.try_wait() {
            Ok(Some(_)) => {}
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                tracing::info!("关闭 Agent 面板");
                return;
            }
            Err(error) => tracing::warn!(%error, "无法查询 Agent 面板状态"),
        }
    }

    let binary = agent_panel_binary();
    // 副驾与呈现位共用右侧侧带：副驾出现时坞让位
    close_present(state, true);
    match command(&binary, &[]).spawn() {
        Ok(child) => {
            state.agent_panel = Some(child);
            tracing::info!(binary, "拉起 Agent 面板");
        }
        Err(error) => tracing::warn!(binary, %error, "Agent 面板拉起失败"),
    }
}

/// 确保 Agent 面板在前台：未运行时拉起，已运行时保持不变
pub fn show_agent_panel(state: &mut AosState) {
    if let Some(child) = state.agent_panel.as_mut() {
        if matches!(child.try_wait(), Ok(None)) {
            return;
        }
        state.agent_panel = None;
    }
    toggle_agent_panel(state);
}

/// 唤起或关闭 Agent 工作台
pub fn toggle_agent_console(state: &mut AosState) {
    if let Some(mut child) = state.agent_console.take() {
        match child.try_wait() {
            Ok(Some(_)) => {}
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                tracing::info!("关闭 Agent 工作台");
                return;
            }
            Err(error) => tracing::warn!(%error, "无法查询 Agent 工作台状态"),
        }
    }

    let binary =
        std::env::var("AOS_AGENT_CONSOLE").unwrap_or_else(|_| "aos-agent-console".to_string());
    match command(&binary, &[]).spawn() {
        Ok(child) => {
            state.agent_console = Some(child);
            tracing::info!(binary, "拉起 Agent 工作台");
        }
        Err(error) => tracing::warn!(binary, %error, "Agent 工作台拉起失败"),
    }
}

/// 打开 Agent 工作台并直接停在模型连接页
///
/// 工作台关闭时拉起并在环境变量里带初始页；已打开时重启一次，
/// 避免额外引入「切页」协议。
pub fn show_agent_console_model(state: &mut AosState) {
    if let Some(mut child) = state.agent_console.take() {
        match child.try_wait() {
            Ok(Some(_)) => {}
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
            }
            Err(error) => tracing::warn!(%error, "无法查询 Agent 工作台状态"),
        }
    }

    let binary =
        std::env::var("AOS_AGENT_CONSOLE").unwrap_or_else(|_| "aos-agent-console".to_string());
    let mut spawner = command(&binary, &[]);
    spawner.env("AOS_CONSOLE_TAB", "2");
    match spawner.spawn() {
        Ok(child) => {
            state.agent_console = Some(child);
            tracing::info!(binary, "拉起 Agent 工作台（模型页）");
        }
        Err(error) => tracing::warn!(binary, %error, "Agent 工作台拉起失败"),
    }
}

/// 回收所有按需启动的子进程
pub fn reap_children(state: &mut AosState) {
    reap_launcher(state);

    state.helpers.retain_mut(|child| match child.try_wait() {
        Ok(None) => true,
        Ok(Some(status)) => {
            tracing::info!(?status, "辅助进程已退出");
            false
        }
        Err(error) => {
            tracing::warn!(%error, "无法查询辅助进程状态");
            true
        }
    });

    if let Some(mut child) = state.lock_child.take() {
        match child.try_wait() {
            Ok(None) => state.lock_child = Some(child),
            Ok(Some(status)) => {
                tracing::info!(?status, locked = state.locked, "锁屏进程已退出");
                if state.locked {
                    // 崩溃或被杀死都不等于解锁：清掉失效 surface，稍后重新拉起认证界面
                    state.lock_surfaces.clear();
                    state.lock_retry_at =
                        Some(std::time::Instant::now() + std::time::Duration::from_millis(500));
                }
            }
            Err(error) => {
                tracing::warn!(%error, "无法查询锁屏状态");
                state.lock_child = Some(child);
            }
        }
    }

    // 到点后重新拉起锁屏客户端
    if let Some(at) = state.lock_retry_at {
        if std::time::Instant::now() >= at {
            state.lock_retry_at = None;
            if state.locked {
                tracing::info!("重新拉起锁屏客户端");
                spawn_lock(state);
            }
        }
    }

    if let Some(mut child) = state.agent_panel.take() {
        match child.try_wait() {
            Ok(None) => state.agent_panel = Some(child),
            Ok(Some(status)) => tracing::info!(?status, "Agent 面板已退出"),
            Err(error) => {
                tracing::warn!(%error, "无法查询 Agent 面板状态");
                state.agent_panel = Some(child);
            }
        }
    }

    if let Some(mut child) = state.agent_console.take() {
        match child.try_wait() {
            Ok(None) => state.agent_console = Some(child),
            Ok(Some(status)) => tracing::info!(?status, "Agent 工作台已退出"),
            Err(error) => {
                tracing::warn!(%error, "无法查询 Agent 工作台状态");
                state.agent_console = Some(child);
            }
        }
    }

    if let Some(mut child) = state.files_drawer.take() {
        match child.try_wait() {
            Ok(None) => state.files_drawer = Some(child),
            Ok(Some(status)) => tracing::info!(?status, "文件抽屉已退出"),
            Err(error) => {
                tracing::warn!(%error, "无法查询文件抽屉状态");
                state.files_drawer = Some(child);
            }
        }
    }

    if let Some(mut child) = state.control_center.take() {
        match child.try_wait() {
            Ok(None) => state.control_center = Some(child),
            Ok(Some(status)) => tracing::info!(?status, "控制中心已退出"),
            Err(error) => {
                tracing::warn!(%error, "无法查询控制中心状态");
                state.control_center = Some(child);
            }
        }
    }

    if let Some(mut child) = state.glance.take() {
        match child.try_wait() {
            Ok(None) => state.glance = Some(child),
            Ok(Some(status)) => tracing::info!(?status, "速览面板已退出"),
            Err(error) => {
                tracing::warn!(%error, "无法查询速览面板状态");
                state.glance = Some(child);
            }
        }
    }

    if let Some(mut child) = state.menu.take() {
        match child.try_wait() {
            Ok(None) => state.menu = Some(child),
            Ok(Some(status)) => tracing::info!(?status, "命令菜单已退出"),
            Err(error) => {
                tracing::warn!(%error, "无法查询命令菜单状态");
                state.menu = Some(child);
            }
        }
    }

    if let Some(mut child) = state.theme_picker.take() {
        match child.try_wait() {
            Ok(None) => state.theme_picker = Some(child),
            Ok(Some(status)) => tracing::info!(?status, "主题选择器已退出"),
            Err(error) => {
                tracing::warn!(%error, "无法查询主题选择器状态");
                state.theme_picker = Some(child);
            }
        }
    }

    if let Some(mut child) = state.quake.take() {
        match child.try_wait() {
            Ok(None) => state.quake = Some(child),
            Ok(Some(status)) => tracing::info!(?status, "Quake 控制台已退出"),
            Err(error) => {
                tracing::warn!(%error, "无法查询 Quake 控制台状态");
                state.quake = Some(child);
            }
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

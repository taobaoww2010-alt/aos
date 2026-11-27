#![cfg_attr(windows, windows_subsystem = "windows")]

mod state;

#[cfg(windows)]
mod bundle;
#[cfg(windows)]
mod download;
#[cfg(windows)]
mod iso;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    state::init();
    if let Err(err) = win::ensure_admin() {
        state::raw(format!("获取管理员权限失败：{err}"));
        win::message(&format!("需要管理员权限：{err}"));
        return;
    }

    match win::preflight() {
        Ok(pre) => {
            state::raw(format!("预检：{}", pre.summary()));
            if !pre.gpt || !pre.uefi {
                state::raw("中止：不是 UEFI + GPT 启动");
                win::message(
                    "当前系统不是 UEFI + GPT 启动，无法使用免 U 盘安装。\n\
                     请使用 UEFI 启动的安装 ISO，或先把磁盘转换为 GPT。",
                );
                return;
            }
            ui::run(pre);
        }
        Err(err) => {
            state::raw(format!("预检失败：{err}"));
            win::message(&format!(
                "预检失败：{err}\n\n完整日志：{}",
                state::log_path().display()
            ));
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("aos-install 是 Windows 图形安装向导；请在构建机上交叉编译为 x86_64-pc-windows-gnu。");
}

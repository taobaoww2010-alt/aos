//! AOS 启动器
//!
//! 计划在 C2 里程碑实现：`.desktop` 扫描、搜索、键盘导航。
//! 当前版本尚未提供，显式报错而不是静默退出，便于会话脚本发现缺口。

fn main() {
    eprintln!("aos-launcher: 计划于 C2 实现，当前版本未提供该组件");
    std::process::exit(1);
}

// 编译 ui/main.slint（仅 Linux 目标：macOS 开发机上 gui 模块被 cfg 门控，跳过以免无谓构建）。
fn main() {
    println!("cargo:rerun-if-changed=ui/main.slint");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        slint_build::compile("ui/main.slint").expect("编译 Slint 界面失败");
    }
}

//! headless-only 静态内核入口（严格链 / QEMU 用）。
//!
//! 与 `main.rs` 共用 `headless.rs` + `ipc_bridge_headless.rs`，但**不**编译
//! 任何显示模块（backend/winit/drm、state、handlers、render、xwayland…），
//! 因此不链接 smithay / winit / libgbm / libseat / libinput /
//! libxkbcommon / libwayland-server。用 `RUSTFLAGS=-C target-feature=+crt-static`
//! 编出静态 ELF 后可进 sysroot3 与 QEMU 镜像，复跑 L3 四门。
//!
//! 用法：`aos-comp-headless --backend headless`（本二进制只支持 headless；
//! 传入其它值按 fail-closed 报错退出，避免误以为能替代显示合成器）。

mod headless;
mod ipc_bridge_headless;

use tracing_subscriber::EnvFilter;

fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    // fail-closed：本二进制的唯一合法后端是 headless
    let args: Vec<String> = std::env::args().skip(1).collect();
    for arg in &args {
        let backend = arg
            .strip_prefix("--backend=")
            .or_else(|| arg.strip_prefix("--backend "));
        if let Some(backend) = backend {
            if backend != "headless" {
                anyhow::bail!("aos-comp-headless 仅支持 --backend headless，收到 {backend}");
            }
        }
    }
    // `--backend headless` 两参数形式：上一循环只认 `--backend=`，这里补查
    if let Some(index) = args.iter().position(|arg| arg == "--backend") {
        let value = args.get(index + 1).map(String::as_str).unwrap_or("");
        if value != "headless" {
            anyhow::bail!("aos-comp-headless 仅支持 --backend headless，收到 {value}");
        }
    }

    tracing::info!(version = env!("CARGO_PKG_VERSION"), "AOS headless 静态内核启动");
    let state = headless::HeadlessState::new(aos_ipc::default_socket_path())?;
    headless::run(state)
}

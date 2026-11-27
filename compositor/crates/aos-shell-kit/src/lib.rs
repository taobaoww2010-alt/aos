//! AOS Shell 共享库
//!
//! 职责：把一个 Slint 组件变成合成器的 layer-shell 客户端。
//! 只被 Shell 进程使用，合成器不依赖本 crate。

pub mod app;
pub mod i18n;
pub mod platform;
pub mod run;
pub mod theme;

pub use app::{ShellAction, ShellApp, ShellEvent};
pub use run::{run, screen_size, AosPixel};

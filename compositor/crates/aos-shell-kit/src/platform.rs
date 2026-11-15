//! Slint 平台适配
//!
//! Slint 只负责把组件渲染成像素，窗口由 layer surface 承担。
//! 这里提供最小实现：一个进程一个窗口，时间源用进程启动时刻。

use std::rc::Rc;
use std::time::Instant;

use slint::platform::software_renderer::MinimalSoftwareWindow;
use slint::platform::{Platform, WindowAdapter};
use slint::PlatformError;

/// Slint 平台
pub struct AosPlatform {
    window: Rc<MinimalSoftwareWindow>,
    start: Instant,
}

impl AosPlatform {
    pub fn new(window: Rc<MinimalSoftwareWindow>) -> Self {
        Self {
            window,
            start: Instant::now(),
        }
    }
}

impl Platform for AosPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> std::time::Duration {
        self.start.elapsed()
    }
}

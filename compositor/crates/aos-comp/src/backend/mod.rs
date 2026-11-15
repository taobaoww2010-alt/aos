//! 输出后端
//!
//! `winit`：嵌套在已有桌面里跑，用于回归调试。
//! `drm`：裸机 udev + libseat + GBM/EGL，直接接管 TTY。

pub mod drm;
pub mod winit;

use crate::state::AosState;

/// 输出尺寸变化后重新给 layer surface 下发 configure
pub(crate) fn refresh_layer_surfaces(state: &mut AosState) {
    let surfaces: Vec<_> = state
        .layer_surfaces
        .iter()
        .map(|entry| entry.surface.clone())
        .collect();
    for surface in surfaces {
        let size = state.layer_configure_size(&surface);
        surface.with_pending_state(|layer_state| {
            layer_state.size = Some(size);
        });
        surface.send_configure();
    }
}

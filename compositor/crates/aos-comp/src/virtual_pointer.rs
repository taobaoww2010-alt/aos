//! 远程指针：`zwlr_virtual_pointer_v1` 服务端
//!
//! wayvnc 通过该协议注入指针事件；我们把相对位移换算成 AOS 的全局逻辑坐标，
//! 再复用 `input` 的命中测试与点击聚焦逻辑。只支持单指针，不区分设备。

use smithay::reexports::wayland_protocols_wlr::virtual_pointer::v1::server::zwlr_virtual_pointer_manager_v1::{
    Request as ManagerRequest, ZwlrVirtualPointerManagerV1,
};
use smithay::reexports::wayland_protocols_wlr::virtual_pointer::v1::server::zwlr_virtual_pointer_v1::{
    Request as PointerRequest, ZwlrVirtualPointerV1,
};
use smithay::backend::input::ButtonState as SmithayButtonState;
use smithay::reexports::wayland_server::protocol::wl_pointer::{Axis, ButtonState as WlButtonState};
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New,
};
use smithay::utils::{Logical, Point};

use crate::input;
use crate::state::AosState;

/// 注册全局，版本 1 覆盖 wayvnc 0.9
pub fn init(dh: &DisplayHandle) {
    dh.create_global::<AosState, ZwlrVirtualPointerManagerV1, ()>(1, ());
}

impl GlobalDispatch<ZwlrVirtualPointerManagerV1, ()> for AosState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        manager: New<ZwlrVirtualPointerManagerV1>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(manager, ());
    }
}

impl Dispatch<ZwlrVirtualPointerManagerV1, ()> for AosState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _manager: &ZwlrVirtualPointerManagerV1,
        request: ManagerRequest,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let ManagerRequest::CreateVirtualPointer { id, .. } = request {
            data_init.init(id, ());
        }
    }
}

impl Dispatch<ZwlrVirtualPointerV1, ()> for AosState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _pointer: &ZwlrVirtualPointerV1,
        request: PointerRequest,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let size = state.output_size;
        match request {
            PointerRequest::Motion { dx, dy, .. } => {
                let current = state.pointer_location;
                let next = Point::from((
                    (current.x + dx).clamp(0.0, size.w as f64 - 1.0),
                    (current.y + dy).clamp(0.0, size.h as f64 - 1.0),
                ));
                input::on_pointer_motion(state, next);
            }
            PointerRequest::MotionAbsolute {
                x,
                y,
                x_extent,
                y_extent,
                ..
            } => {
                if x_extent == 0 || y_extent == 0 {
                    return;
                }
                let next = Point::<f64, Logical>::from((
                    x as f64 / x_extent as f64 * size.w as f64,
                    y as f64 / y_extent as f64 * size.h as f64,
                ));
                input::on_pointer_motion(state, next);
            }
            PointerRequest::Button {
                button,
                state: button_state,
                ..
            } => {
                if let Ok(pressed) = button_state.into_result() {
                    let pressed = pressed == WlButtonState::Pressed;
                    input::on_pointer_button(
                        state,
                        button,
                        if pressed {
                            SmithayButtonState::Pressed
                        } else {
                            SmithayButtonState::Released
                        },
                    );
                }
            }
            PointerRequest::Axis { axis, value, .. } => {
                if let Ok(axis) = axis.into_result() {
                    axis_event(state, axis, value);
                }
            }
            PointerRequest::AxisDiscrete { axis, value, .. } => {
                if let Ok(axis) = axis.into_result() {
                    // 协议中一档为 120
                    axis_event(state, axis, value / 120.0 * 15.0);
                }
            }
            _ => {}
        }
    }
}

fn axis_event(state: &mut AosState, axis: Axis, value: f64) {
    let (horizontal, vertical) = match axis {
        Axis::HorizontalScroll => (value, 0.0),
        Axis::VerticalScroll => (0.0, value),
        _ => (0.0, 0.0),
    };
    input::on_pointer_axis(state, horizontal, vertical);
}

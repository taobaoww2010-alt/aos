//! winit 嵌套后端的输入转换

use smithay::backend::input::{
    AbsolutePositionEvent, Event, InputEvent, KeyboardKeyEvent, PointerButtonEvent,
};
use smithay::backend::winit::WinitEvent;

use crate::input;
use crate::state::AosState;

/// 把 winit 事件翻译成合成器输入
pub fn handle_event(state: &mut AosState, event: WinitEvent) {
    let WinitEvent::Input(input) = event else {
        return;
    };

    match input {
        InputEvent::Keyboard { event } => {
            input::on_key(state, event.key_code(), event.state(), event.time_msec());
        }
        InputEvent::PointerMotionAbsolute { event, .. } => {
            let position = event.position();
            let location = smithay::utils::Point::from((position.x, position.y));
            input::on_pointer_motion(state, location);
        }
        InputEvent::PointerButton { event, .. } => {
            input::on_pointer_button(state, event.button_code(), event.state());
        }
        _ => {}
    }
}

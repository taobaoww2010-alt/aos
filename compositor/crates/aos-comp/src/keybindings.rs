//! 合成器内置快捷键
//!
//! 快捷键在焦点路由之前处理，命中即拦截，不再转发给客户端。
//! 后续会改为读取 `/etc/aos/keybindings.toml`，当前先内置。

use smithay::input::keyboard::{Keysym, ModifiersState};

/// 一个快捷键动作
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    SwitchWorkspace(usize),
    ToggleLauncher,
    CloseWindow,
    Lock,
    CycleFocus,
}

// X11 keysym 原始值，避免额外依赖
const KEY_SPACE: u32 = 0x20;
const KEY_1: u32 = 0x31;
const KEY_Q: u32 = 0x71;
const KEY_L: u32 = 0x6c;
const KEY_TAB: u32 = 0xff09;
// 大写形式（按住 Shift 时）
const KEY_Q_UPPER: u32 = 0x51;
const KEY_L_UPPER: u32 = 0x4c;

/// 解析 Super 组合键
pub fn resolve(modifiers: &ModifiersState, sym: Keysym) -> Option<Action> {
    resolve_raw(modifiers, sym.raw())
}

fn resolve_raw(modifiers: &ModifiersState, raw: u32) -> Option<Action> {
    if !modifiers.logo {
        return None;
    }

    // Super+1..9
    if (KEY_1..KEY_1 + 9).contains(&raw) {
        return Some(Action::SwitchWorkspace((raw - KEY_1) as usize));
    }

    match raw {
        KEY_SPACE => Some(Action::ToggleLauncher),
        KEY_Q | KEY_Q_UPPER => Some(Action::CloseWindow),
        KEY_L | KEY_L_UPPER => Some(Action::Lock),
        KEY_TAB => Some(Action::CycleFocus),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn super_mods() -> ModifiersState {
        ModifiersState {
            logo: true,
            ..ModifiersState::default()
        }
    }

    #[test]
    fn without_super_ignores_keys() {
        let mods = ModifiersState::default();
        assert_eq!(resolve_raw(&mods, KEY_Q), None);
    }

    #[test]
    fn super_digit_maps_to_workspace() {
        assert_eq!(
            resolve_raw(&super_mods(), KEY_1 + 2),
            Some(Action::SwitchWorkspace(2))
        );
    }

    #[test]
    fn super_q_closes_window() {
        assert_eq!(resolve_raw(&super_mods(), KEY_Q), Some(Action::CloseWindow));
    }
}

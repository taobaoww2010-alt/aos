//! 合成器内置快捷键
//!
//! 键位与语义对齐 Omarchy（Hyprland）：
//! - Super+Return 终端、Super+Space 命令菜单、Super+Shift+Space 启动器、Super+W 关闭
//! - Super+1..9、0 切工作区；Super+Shift+数字 移窗到工作区
//! - Super+方向 聚焦；Super+Shift+方向 交换窗口
//! - Super+T 浮动、Super+F 全屏、Super+J 切换分屏方向
//! - Super+Tab / Shift+Tab 切工作区，Alt+Tab / Shift+Tab 切窗口
//! - Super+A Agent 面板，Super+~ Quake 控制台，Super+Ctrl+L 锁屏，Super+Shift+D 切换主题，
//!   Ctrl+Alt+Delete 关闭全部窗口
//!
//! 快捷键在焦点路由之前处理，命中即拦截，不再转发给客户端。

use smithay::input::keyboard::{Keysym, ModifiersState};

/// 一个快捷键动作
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    SwitchWorkspace(usize),
    MoveWindowToWorkspace(usize),
    NextWorkspace,
    PrevWorkspace,
    /// 聚焦相邻平铺窗口，-1 左 / +1 右
    FocusNeighbor(i32),
    /// 与相邻平铺窗口交换位置
    SwapWindow(i32),
    /// 循环切换窗口，true 为向前
    CycleFocus(bool),
    CloseWindow,
    CloseAllWindows,
    ToggleFloating,
    ToggleFullscreen,
    ToggleSplit,
    ToggleLauncher,
    ToggleAgentPanel,
    /// 命令菜单（Install / Setup / Update / Trigger）
    Menu,
    SpawnTerminal,
    Lock,
    ToggleTheme,
    /// 打开截图菜单
    CaptureMenu,
    /// 直接全屏截图
    CaptureFullscreen,
    /// 剪贴板历史面板
    ClipboardPanel,
    /// 系统控制中心
    ControlCenter,
    /// Quake 下拉终端
    QuakeConsole,
    /// 触发最新通知的默认动作
    LatestNotification,
}

// X11 keysym 原始值，避免额外依赖
const KEY_SPACE: u32 = 0x20;
const KEY_RETURN: u32 = 0xff0d;
const KEY_TAB: u32 = 0xff09;
const KEY_DELETE: u32 = 0xffff;
const KEY_LEFT: u32 = 0xff51;
const KEY_RIGHT: u32 = 0xff53;
const KEY_0: u32 = 0x30;
const KEY_1: u32 = 0x31;
const KEY_9: u32 = 0x39;
const KEY_C: u32 = 0x63;
const KEY_V: u32 = 0x76;
const KEY_COMMA: u32 = 0x2c;
/// 反引号 ` 与 Shift+` 的波浪号 ~
const KEY_GRAVE: u32 = 0x60;
const KEY_ASCII_TILDE: u32 = 0x7e;

/// 把字母 keysym 归一化为小写
fn lowercase(raw: u32) -> u32 {
    if (0x41..=0x5a).contains(&raw) {
        raw + 0x20
    } else {
        raw
    }
}

/// 数字键：1..9 → 0..8，0 → 9
fn digit(raw: u32) -> Option<usize> {
    if (KEY_1..=KEY_9).contains(&raw) {
        return Some((raw - KEY_1) as usize);
    }
    if raw == KEY_0 {
        return Some(9);
    }
    // 按住 Shift 时 keysym 变成 !@#$%^&*()
    let shifted = match raw {
        0x21 => KEY_1,
        0x40 => 0x32,
        0x23 => 0x33,
        0x24 => 0x34,
        0x25 => 0x35,
        0x5e => 0x36,
        0x26 => 0x37,
        0x2a => 0x38,
        0x28 => 0x39,
        0x29 => KEY_0,
        _ => return None,
    };
    digit(shifted)
}

/// 解析快捷键
pub fn resolve(modifiers: &ModifiersState, sym: Keysym) -> Option<Action> {
    resolve_raw(modifiers, sym.raw())
}

fn resolve_raw(modifiers: &ModifiersState, raw: u32) -> Option<Action> {
    // Ctrl+Alt+Delete：关闭全部窗口
    if modifiers.ctrl && modifiers.alt && raw == KEY_DELETE {
        return Some(Action::CloseAllWindows);
    }

    if modifiers.logo {
        // Super+Ctrl+Alt+C：直接全屏截图
        if modifiers.ctrl && modifiers.alt && lowercase(raw) == KEY_C {
            return Some(Action::CaptureFullscreen);
        }
        // Super+Ctrl+C：截图菜单
        if modifiers.ctrl && lowercase(raw) == KEY_C && !modifiers.shift {
            return Some(Action::CaptureMenu);
        }

        // Super+V：剪贴板历史
        if lowercase(raw) == KEY_V && !modifiers.ctrl && !modifiers.shift && !modifiers.alt {
            return Some(Action::ClipboardPanel);
        }

        // Super+,：操作最新通知
        if raw == KEY_COMMA && !modifiers.ctrl && !modifiers.shift && !modifiers.alt {
            return Some(Action::LatestNotification);
        }

        // Super+Ctrl+L：锁屏
        if modifiers.ctrl && lowercase(raw) == 0x6c && !modifiers.shift {
            return Some(Action::Lock);
        }

        // Super+Shift+数字：移窗到工作区
        if modifiers.shift {
            if let Some(index) = digit(raw) {
                return Some(Action::MoveWindowToWorkspace(index));
            }
            return match raw {
                KEY_TAB => Some(Action::PrevWorkspace),
                KEY_SPACE => Some(Action::ToggleLauncher),
                KEY_LEFT => Some(Action::SwapWindow(-1)),
                KEY_RIGHT => Some(Action::SwapWindow(1)),
                KEY_GRAVE | KEY_ASCII_TILDE => Some(Action::QuakeConsole),
                _ => match lowercase(raw) {
                    0x64 => Some(Action::ToggleTheme), // d
                    _ => None,
                },
            };
        }

        // Super+数字：切工作区
        if let Some(index) = digit(raw) {
            return Some(Action::SwitchWorkspace(index));
        }

        return match raw {
            KEY_TAB => Some(Action::NextWorkspace),
            KEY_RETURN => Some(Action::SpawnTerminal),
            KEY_SPACE => Some(Action::Menu),
            KEY_LEFT => Some(Action::FocusNeighbor(-1)),
            KEY_RIGHT => Some(Action::FocusNeighbor(1)),
            KEY_GRAVE => Some(Action::QuakeConsole),
            _ => match lowercase(raw) {
                0x77 => Some(Action::CloseWindow),      // w
                0x74 => Some(Action::ToggleFloating),   // t
                0x66 => Some(Action::ToggleFullscreen), // f
                0x6a => Some(Action::ToggleSplit),      // j
                0x61 => Some(Action::ToggleAgentPanel), // a
                0x65 => Some(Action::ControlCenter),    // e
                _ => None,
            },
        };
    }

    // Alt+Tab：循环窗口
    if modifiers.alt && raw == KEY_TAB {
        return Some(Action::CycleFocus(!modifiers.shift));
    }

    None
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

    fn super_shift() -> ModifiersState {
        ModifiersState {
            logo: true,
            shift: true,
            ..ModifiersState::default()
        }
    }

    #[test]
    fn without_super_ignores_letters() {
        let mods = ModifiersState::default();
        assert_eq!(resolve_raw(&mods, 0x77), None);
    }

    #[test]
    fn super_digit_maps_to_workspace() {
        assert_eq!(
            resolve_raw(&super_mods(), KEY_1 + 2),
            Some(Action::SwitchWorkspace(2))
        );
        assert_eq!(
            resolve_raw(&super_mods(), KEY_0),
            Some(Action::SwitchWorkspace(9))
        );
    }

    #[test]
    fn super_shift_digit_moves_window() {
        assert_eq!(
            resolve_raw(&super_shift(), KEY_1),
            Some(Action::MoveWindowToWorkspace(0))
        );
        // Shift+1 的 keysym 是 '!'
        assert_eq!(
            resolve_raw(&super_shift(), 0x21),
            Some(Action::MoveWindowToWorkspace(0))
        );
    }

    #[test]
    fn omarchy_letters() {
        assert_eq!(resolve_raw(&super_mods(), 0x77), Some(Action::CloseWindow));
        assert_eq!(
            resolve_raw(&super_mods(), 0x54),
            Some(Action::ToggleFloating)
        );
        assert_eq!(
            resolve_raw(&super_mods(), 0x66),
            Some(Action::ToggleFullscreen)
        );
        assert_eq!(resolve_raw(&super_mods(), 0x6a), Some(Action::ToggleSplit));
        assert_eq!(
            resolve_raw(&super_mods(), 0x61),
            Some(Action::ToggleAgentPanel)
        );
        assert_eq!(
            resolve_raw(&super_mods(), 0x65),
            Some(Action::ControlCenter)
        );
    }

    #[test]
    fn super_shift_d_toggles_theme() {
        assert_eq!(resolve_raw(&super_shift(), 0x64), Some(Action::ToggleTheme));
    }

    #[test]
    fn space_opens_menu_and_shift_space_opens_launcher() {
        assert_eq!(resolve_raw(&super_mods(), KEY_SPACE), Some(Action::Menu));
        assert_eq!(
            resolve_raw(&super_shift(), KEY_SPACE),
            Some(Action::ToggleLauncher)
        );
    }

    #[test]
    fn super_grave_toggles_quake() {
        assert_eq!(
            resolve_raw(&super_mods(), KEY_GRAVE),
            Some(Action::QuakeConsole)
        );
        assert_eq!(
            resolve_raw(&super_shift(), KEY_ASCII_TILDE),
            Some(Action::QuakeConsole)
        );
    }

    #[test]
    fn alt_tab_cycles_focus() {
        let mods = ModifiersState {
            alt: true,
            ..ModifiersState::default()
        };
        assert_eq!(resolve_raw(&mods, KEY_TAB), Some(Action::CycleFocus(true)));
        let mods = ModifiersState {
            alt: true,
            shift: true,
            ..ModifiersState::default()
        };
        assert_eq!(resolve_raw(&mods, KEY_TAB), Some(Action::CycleFocus(false)));
    }
}

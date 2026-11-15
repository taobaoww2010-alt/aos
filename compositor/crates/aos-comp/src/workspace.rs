//! 工作区与窗口模型
//!
//! 合成器是工作区状态的唯一权威，Shell 进程只通过 IPC 读取。

use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, Rectangle, Size};
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::xdg::{ToplevelSurface, XdgToplevelSurfaceData};

/// 工作区数量（Super+1..9）
pub const WORKSPACE_COUNT: usize = 9;

/// 顶栏高度，与 `aos-shell-kit::theme::BAR_HEIGHT` 保持一致
pub const TOP_BAR_HEIGHT: i32 = 40;

/// 一个受管窗口
#[derive(Clone)]
pub struct Window {
    pub id: u32,
    pub surface: ToplevelSurface,
    pub workspace: usize,
}

impl Window {
    pub fn wl_surface(&self) -> &WlSurface {
        self.surface.wl_surface()
    }

    /// 客户端设置的标题
    pub fn title(&self) -> Option<String> {
        with_states(self.surface.wl_surface(), |states| {
            let attributes = states.data_map.get::<XdgToplevelSurfaceData>()?;
            let attributes = attributes.lock().ok()?;
            attributes.title.clone()
        })
    }

    /// 客户端设置的 app_id
    pub fn app_id(&self) -> Option<String> {
        with_states(self.surface.wl_surface(), |states| {
            let attributes = states.data_map.get::<XdgToplevelSurfaceData>()?;
            let attributes = attributes.lock().ok()?;
            attributes.app_id.clone()
        })
    }
}

/// 工作区集合
pub struct Workspace {
    windows: Vec<Window>,
    current: usize,
    next_id: u32,
}

impl Workspace {
    pub fn new() -> Self {
        Self {
            windows: Vec::new(),
            current: 0,
            next_id: 1,
        }
    }

    /// 新窗口归属当前工作区
    pub fn add(&mut self, surface: ToplevelSurface) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.windows.push(Window {
            id,
            surface,
            workspace: self.current,
        });
        id
    }

    /// 按 wl_surface 移除窗口
    pub fn remove(&mut self, surface: &WlSurface) -> Option<Window> {
        let index = self
            .windows
            .iter()
            .position(|window| window.wl_surface() == surface)?;
        Some(self.windows.remove(index))
    }

    pub fn current(&self) -> usize {
        self.current
    }

    /// 切换工作区，返回是否真的发生了变化
    pub fn set_current(&mut self, index: usize) -> bool {
        if index >= WORKSPACE_COUNT || index == self.current {
            return false;
        }
        self.current = index;
        true
    }

    /// 当前工作区可见的窗口
    pub fn visible(&self) -> impl Iterator<Item = &Window> {
        let current = self.current;
        self.windows
            .iter()
            .filter(move |window| window.workspace == current)
    }

    pub fn all(&self) -> impl Iterator<Item = &Window> {
        self.windows.iter()
    }

    pub fn get(&self, id: u32) -> Option<&Window> {
        self.windows.iter().find(|window| window.id == id)
    }

    pub fn focused_candidate(&self) -> Option<&Window> {
        self.visible().last()
    }

    /// 计算可见窗口的位置。
    ///
    /// C0 策略：单窗口居中，多窗口横向等分；输入区域已扣除顶栏。
    pub fn arrange(&self, area: Rectangle<i32, Logical>) -> Vec<(Window, Rectangle<i32, Logical>)> {
        let windows: Vec<Window> = self.visible().cloned().collect();
        let count = windows.len();
        if count == 0 {
            return Vec::new();
        }

        let gap = 8;
        let outer = 32;

        if count == 1 {
            let width = (area.size.w - outer * 2).clamp(320, 1100);
            let height = (area.size.h - outer * 2).max(240);
            let x = area.loc.x + (area.size.w - width) / 2;
            let y = area.loc.y + (area.size.h - height) / 2;
            return vec![(
                windows[0].clone(),
                Rectangle::new(Point::from((x, y)), Size::from((width, height))),
            )];
        }

        let usable = area.size.w - outer * 2 - gap * (count as i32 - 1);
        let width = (usable / count as i32).max(160);
        let height = (area.size.h - outer * 2).max(240);

        windows
            .into_iter()
            .enumerate()
            .map(|(index, window)| {
                let x = area.loc.x + outer + (width + gap) * index as i32;
                let y = area.loc.y + (area.size.h - height) / 2;
                (
                    window,
                    Rectangle::new(Point::from((x, y)), Size::from((width, height))),
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_switch_is_bounded() {
        let mut workspace = Workspace::new();
        assert!(workspace.set_current(3));
        assert_eq!(workspace.current(), 3);
        assert!(!workspace.set_current(3));
        assert!(!workspace.set_current(WORKSPACE_COUNT));
        assert_eq!(workspace.current(), 3);
    }

    #[test]
    fn empty_arrange_returns_nothing() {
        let workspace = Workspace::new();
        let area = Rectangle::new(Point::from((0, 40)), Size::from((1920, 1040)));
        assert!(workspace.arrange(area).is_empty());
    }
}

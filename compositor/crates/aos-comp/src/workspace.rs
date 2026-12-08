//! 工作区与窗口模型
//!
//! 交互语义参照 Omarchy（Hyprland）：10 个工作区、Super+数字切换、
//! Super+Shift+数字移窗、浮动 / 全屏、Super+Tab 切换窗口顺序。
//! 主桌面不做分屏：每个平铺窗口独占整屏，按聚焦顺序叠放，
//! 需要多窗口并看时用浮动层。合成器是工作区状态的唯一权威，Shell 进程只通过 IPC 读取。

use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, Rectangle, Size};
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::xdg::{ToplevelSurface, XdgToplevelSurfaceData};
use smithay::xwayland::xwm::X11Surface;

use crate::input::FocusTarget;

/// 工作区数量（Super+1..9 与 Super+0，对应 Omarchy 的 10 个工作区）
pub const WORKSPACE_COUNT: usize = 10;

/// 浏览器工作区：窗口全屏，其余工作区都是右侧抽屉
pub const BROWSER_WORKSPACE: usize = 1;

/// 工作区切换动画时长（毫秒）
pub const SWITCH_DURATION_MS: u128 = 220;

/// 平铺区域四周留白：按可用高度取 2.2%，10–28px
///
/// 留白让底层的知识库星图在窗口四周露出，桌面始终能看出星域层次。
fn outer_margin(area: Rectangle<i32, Logical>) -> i32 {
    ((area.size.h as f32 * 0.022).round() as i32).clamp(10, 28)
}

/// 窗口背后的客户端表面：原生 Wayland 或 XWayland
#[derive(Clone)]
pub enum WindowSurface {
    Wayland(ToplevelSurface),
    X11(X11Surface),
}

impl WindowSurface {
    pub fn send_close(&self) {
        match self {
            Self::Wayland(surface) => surface.send_close(),
            Self::X11(surface) => {
                if let Err(error) = surface.close() {
                    tracing::warn!(%error, "关闭 X11 窗口失败");
                }
            }
        }
    }
}

/// 一个受管窗口
#[derive(Clone)]
pub struct Window {
    pub id: u32,
    pub surface: WindowSurface,
    /// 对应的 Wayland surface；XWayland 窗口在 xwayland-shell 关联后取得
    wl_surface: WlSurface,
    pub workspace: usize,
    /// 所属输出名；窗口固定在其输出上平铺
    pub output: String,
    pub floating: bool,
    pub fullscreen: bool,
    /// Quake 下拉终端：浮动、置顶、铺满输出顶部
    pub quake: bool,
    /// 上一次下发的 configure 尺寸，用于避免重复 configure
    pub last_size: Option<Size<i32, Logical>>,
    /// 抽屉收起：进程保留，布局与命中测试里都视为不可见
    pub hidden: bool,
}

impl Window {
    pub fn wl_surface(&self) -> &WlSurface {
        &self.wl_surface
    }

    /// 交给键盘 / 指针焦点系统的目标
    pub fn focus_target(&self) -> FocusTarget {
        match &self.surface {
            WindowSurface::Wayland(surface) => FocusTarget::Wayland(surface.wl_surface().clone()),
            WindowSurface::X11(surface) => FocusTarget::X11(surface.clone()),
        }
    }

    /// 下发平铺尺寸与全屏状态
    pub fn configure(&self, size: Size<i32, Logical>, fullscreen: bool) {
        match &self.surface {
            WindowSurface::Wayland(surface) => {
                surface.with_pending_state(|pending| {
                    pending.states.set(State::Activated);
                    if fullscreen {
                        pending.states.set(State::Fullscreen);
                    } else {
                        pending.states.unset(State::Fullscreen);
                    }
                    pending.size = Some(size);
                });
                surface.send_configure();
            }
            WindowSurface::X11(surface) => {
                let _ = surface.set_activated(true);
                let _ = surface.set_fullscreen(fullscreen);
                let _ = surface.configure(Rectangle::new(Point::from((0, 0)), size));
            }
        }
    }

    /// 只同步激活 / 全屏状态，不改尺寸
    pub fn sync_state(&self, fullscreen: bool) {
        match &self.surface {
            WindowSurface::Wayland(surface) => {
                surface.with_pending_state(|pending| {
                    pending.states.set(State::Activated);
                    if fullscreen {
                        pending.states.set(State::Fullscreen);
                    } else {
                        pending.states.unset(State::Fullscreen);
                    }
                });
                surface.send_configure();
            }
            WindowSurface::X11(surface) => {
                let _ = surface.set_activated(true);
                let _ = surface.set_fullscreen(fullscreen);
            }
        }
    }

    /// 客户端设置的标题
    pub fn title(&self) -> Option<String> {
        match &self.surface {
            WindowSurface::Wayland(_) => with_states(&self.wl_surface, |states| {
                let attributes = states.data_map.get::<XdgToplevelSurfaceData>()?;
                let attributes = attributes.lock().ok()?;
                attributes.title.clone()
            }),
            WindowSurface::X11(surface) => {
                let title = surface.title();
                (!title.is_empty()).then_some(title)
            }
        }
    }

    /// 客户端设置的 app_id
    pub fn app_id(&self) -> Option<String> {
        match &self.surface {
            WindowSurface::Wayland(_) => with_states(&self.wl_surface, |states| {
                let attributes = states.data_map.get::<XdgToplevelSurfaceData>()?;
                let attributes = attributes.lock().ok()?;
                attributes.app_id.clone()
            }),
            WindowSurface::X11(surface) => {
                let class = surface.class();
                (!class.is_empty()).then_some(class)
            }
        }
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

    /// 新窗口归属当前工作区与创建时所在的输出
    pub fn add(&mut self, surface: ToplevelSurface, output: String) -> u32 {
        let wl_surface = surface.wl_surface().clone();
        self.push(WindowSurface::Wayland(surface), wl_surface, output)
    }

    /// 登记一个 XWayland 窗口
    pub fn add_x11(&mut self, surface: X11Surface, wl_surface: WlSurface, output: String) -> u32 {
        self.push(WindowSurface::X11(surface), wl_surface, output)
    }

    fn push(&mut self, surface: WindowSurface, wl_surface: WlSurface, output: String) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.windows.push(Window {
            id,
            surface,
            wl_surface,
            workspace: self.current,
            output,
            floating: false,
            fullscreen: false,
            quake: false,
            last_size: None,
            hidden: false,
        });
        id
    }

    /// 输出移除后把其上的窗口迁移到另一个输出
    pub fn reassign_output(&mut self, from: &str, to: &str) {
        for window in &mut self.windows {
            if window.output == from {
                window.output = to.to_string();
                // 迁移后需要重新 configure 尺寸
                window.last_size = None;
            }
        }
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

    /// 当前工作区可见的窗口，按栈顺序从下到上
    pub fn visible(&self) -> impl Iterator<Item = &Window> {
        self.workspace_windows(self.current)
    }

    /// 指定工作区的窗口，按栈顺序从下到上
    pub fn workspace_windows(&self, index: usize) -> impl Iterator<Item = &Window> {
        self.windows
            .iter()
            .filter(move |window| window.workspace == index && !window.hidden)
    }

    /// 该工作区是否有窗口（含已收起）
    pub fn has_windows(&self, index: usize) -> bool {
        self.windows.iter().any(|window| window.workspace == index)
    }

    /// 抽屉是否处于展开状态
    pub fn drawer_open(&self, index: usize) -> bool {
        self.windows
            .iter()
            .any(|window| window.workspace == index && !window.hidden)
    }

    /// 收起工作区里的窗口：保留进程，切回该工作区时自动展开
    pub fn collapse(&mut self, index: usize) -> bool {
        let mut changed = false;
        for window in &mut self.windows {
            if window.workspace == index && !window.hidden {
                window.hidden = true;
                window.last_size = None;
                changed = true;
            }
        }
        changed
    }

    /// 展开工作区里的窗口
    pub fn expand(&mut self, index: usize) -> bool {
        let mut changed = false;
        for window in &mut self.windows {
            if window.workspace == index && window.hidden {
                window.hidden = false;
                window.last_size = None;
                changed = true;
            }
        }
        changed
    }

    pub fn all(&self) -> impl Iterator<Item = &Window> {
        self.windows.iter()
    }

    pub fn get(&self, id: u32) -> Option<&Window> {
        self.windows.iter().find(|window| window.id == id)
    }

    /// 把窗口提到同工作区栈顶
    pub fn raise(&mut self, id: u32) {
        if let Some(index) = self.windows.iter().position(|window| window.id == id) {
            let window = self.windows.remove(index);
            self.windows.push(window);
        }
    }

    /// 当前应获得焦点的窗口：全屏 > 浮动 > 平铺，取栈顶
    pub fn focused_candidate(&self) -> Option<&Window> {
        let visible: Vec<&Window> = self.visible().collect();
        visible
            .iter()
            .rev()
            .find(|window| window.fullscreen)
            .or_else(|| visible.iter().rev().find(|window| window.floating))
            .or_else(|| visible.iter().rev().find(|window| !window.floating))
            .copied()
    }

    /// 标记 Quake 控制台：浮动、置顶，布局时铺满输出顶部
    pub fn mark_quake(&mut self, id: u32) {
        if let Some(window) = self.windows.iter_mut().find(|window| window.id == id) {
            window.quake = true;
            window.floating = true;
            window.last_size = None;
        }
        self.raise(id);
    }

    /// 切换浮动状态，返回切换后的值
    pub fn toggle_floating(&mut self, id: u32) -> Option<bool> {
        let window = self.windows.iter_mut().find(|window| window.id == id)?;
        window.floating = !window.floating;
        // 重新平铺时需要重新下发尺寸
        window.last_size = None;
        Some(window.floating)
    }

    /// 切换全屏状态，返回切换后的值
    pub fn toggle_fullscreen(&mut self, id: u32) -> Option<bool> {
        let window = self.windows.iter_mut().find(|window| window.id == id)?;
        window.fullscreen = !window.fullscreen;
        window.last_size = None;
        Some(window.fullscreen)
    }

    /// 把窗口移到指定工作区
    pub fn move_to_workspace(&mut self, id: u32, index: usize) -> bool {
        if index >= WORKSPACE_COUNT {
            return false;
        }
        let Some(window) = self.windows.iter_mut().find(|window| window.id == id) else {
            return false;
        };
        if window.workspace == index {
            return false;
        }
        window.workspace = index;
        true
    }

    /// 同工作区内平铺窗口的相邻窗口
    pub fn neighbor(&self, id: u32, direction: i32) -> Option<Window> {
        let visible: Vec<&Window> = self
            .visible()
            .filter(|window| !window.floating && !window.fullscreen)
            .collect();
        let index = visible.iter().position(|window| window.id == id)? as i32;
        let target = index + direction;
        if target < 0 || target >= visible.len() as i32 {
            return None;
        }
        Some(visible[target as usize].clone())
    }

    /// 与相邻平铺窗口交换位置
    pub fn swap(&mut self, id: u32, direction: i32) -> bool {
        let order: Vec<u32> = self
            .visible()
            .filter(|window| !window.floating && !window.fullscreen)
            .map(|window| window.id)
            .collect();
        let Some(index) = order.iter().position(|&value| value == id) else {
            return false;
        };
        let target = index as i32 + direction;
        if target < 0 || target >= order.len() as i32 {
            return false;
        }
        let Some(a) = self.windows.iter().position(|window| window.id == id) else {
            return false;
        };
        let Some(b) = self
            .windows
            .iter()
            .position(|window| window.id == order[target as usize])
        else {
            return false;
        };
        self.windows.swap(a, b);
        true
    }

    /// 记录已下发的 configure 尺寸
    pub fn set_configured_size(&mut self, id: u32, size: Size<i32, Logical>) {
        if let Some(window) = self.windows.iter_mut().find(|window| window.id == id) {
            window.last_size = Some(size);
        }
    }

    /// 计算指定输出上可见窗口的位置。
    ///
    /// 全屏窗口独占可用区域；浮动窗口居中叠放；其余按当前方向等分。
    /// 输入区域已扣除顶栏。
    pub fn arrange(
        &self,
        output: &str,
        area: Rectangle<i32, Logical>,
    ) -> Vec<(Window, Rectangle<i32, Logical>)> {
        self.arrange_at(self.current, output, area)
    }

    /// 计算指定工作区、指定输出上的窗口位置
    ///
    /// 切换动画期间需要同时摆放新旧两个工作区，因此按索引取布局。
    pub fn arrange_at(
        &self,
        index: usize,
        output: &str,
        area: Rectangle<i32, Logical>,
    ) -> Vec<(Window, Rectangle<i32, Logical>)> {
        let visible: Vec<Window> = self
            .workspace_windows(index)
            .filter(|window| window.output == output)
            .cloned()
            .collect();
        if visible.is_empty() {
            return Vec::new();
        }

        // 全屏窗口独占，最后渲染；Quake 控制台仍覆盖在全屏之上
        if let Some(fullscreen) = visible.iter().rev().find(|window| window.fullscreen) {
            let mut result = vec![(fullscreen.clone(), area)];
            result.extend(quake_windows(&visible, area));
            return result;
        }

        let tiled: Vec<&Window> = visible.iter().filter(|window| !window.floating).collect();
        let floating: Vec<&Window> = visible
            .iter()
            .filter(|window| window.floating && !window.quake)
            .collect();
        let mut result = Vec::new();

        // 浏览器工作区铺满可用区域（顶栏与底部键盘之间），真正全屏；
        // 其余工作区是右侧抽屉：贴右滑出，左侧留给星图。
        let inner: Rectangle<i32, Logical> = if index == BROWSER_WORKSPACE {
            area
        } else {
            let outer = outer_margin(area);
            let panel: Rectangle<i32, Logical> = Rectangle::new(
                Point::<i32, Logical>::from((area.loc.x + outer, area.loc.y + outer)),
                Size::<i32, Logical>::from((
                    (area.size.w - outer * 2).max(1),
                    (area.size.h - outer * 2).max(1),
                )),
            );
            let width = (panel.size.w as f32 * 0.40).clamp(360.0, 680.0).round() as i32;
            Rectangle::new(
                Point::<i32, Logical>::from((panel.loc.x + panel.size.w - width, panel.loc.y)),
                Size::<i32, Logical>::from((width, panel.size.h)),
            )
        };

        // 主桌面不切分：每个平铺窗口独占整屏，按聚焦顺序叠放（最近聚焦在最上）。
        // 需要并排查看时用浮动层（Super+T）或分到不同工作区。
        for window in &tiled {
            result.push(((*window).clone(), inner));
        }

        for (index, window) in floating.iter().enumerate() {
            let width = (area.size.w * 3 / 5).clamp(360, 1000);
            let height = (area.size.h * 3 / 5).max(240);
            let offset = 24 * index as i32;
            let x = area.loc.x + (area.size.w - width) / 2 + offset;
            let y = area.loc.y + (area.size.h - height) / 2 + offset;
            result.push((
                (*window).clone(),
                Rectangle::new(Point::from((x, y)), Size::from((width, height))),
            ));
        }

        // Quake 控制台最后摆放，渲染时压在所有窗口之上
        result.extend(quake_windows(&visible, area));

        result
    }
}

/// Quake 控制台几何：输出顶部、整宽、45% 高度
fn quake_windows(
    visible: &[Window],
    area: Rectangle<i32, Logical>,
) -> Vec<(Window, Rectangle<i32, Logical>)> {
    let height = (area.size.h * 45 / 100).clamp(220, 560).min(area.size.h);
    visible
        .iter()
        .filter(|window| window.quake)
        .map(|window| {
            (
                window.clone(),
                Rectangle::new(
                    Point::from((area.loc.x, area.loc.y)),
                    Size::from((area.size.w, height)),
                ),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Rectangle<i32, Logical> {
        Rectangle::new(Point::from((0, 40)), Size::from((1920, 1040)))
    }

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
        assert!(workspace.arrange("winit", area()).is_empty());
    }

    #[test]
    fn move_to_workspace_rejects_out_of_range() {
        let mut workspace = Workspace::new();
        assert!(!workspace.move_to_workspace(1, WORKSPACE_COUNT));
    }
}

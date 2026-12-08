//! The workspace's frame: toolbar, sidebar, tab bar, console, toasts and shortcuts.

use crate::ui::workspace::WorkspaceView;
use crate::ui::theme;
use gpui_kit::*;

/// What the frame keeps between frames.
#[derive(Default)]
pub struct ChromeUi {}

impl WorkspaceView {
    pub fn render_toolbar(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx);
        div().h(px(52.0)).w_full().flex_none().bg(th.toolbar_bg).border_b_1().border_color(th.grid_line).into_any_element()
    }

    pub fn render_sidebar(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx);
        div().w(px(260.0)).h_full().flex_none().bg(th.sidebar_bg).border_r_1().border_color(th.grid_line).into_any_element()
    }

    pub fn render_tab_bar(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx);
        div().h(px(40.0)).w_full().flex_none().bg(th.toolbar_bg).border_b_1().border_color(th.grid_line).into_any_element()
    }

    pub fn render_console(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> AnyElement {
        Empty.into_any_element()
    }

    pub fn render_toast(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<AnyElement> {
        None
    }

    pub fn render_empty_workspace(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> AnyElement {
        Empty.into_any_element()
    }

    /// Keyboard shortcuts of the workspace.
    pub fn wire_shortcuts(&mut self, root: Stateful<Div>, _window: &mut Window, _cx: &mut Context<Self>) -> Stateful<Div> {
        root
    }
}

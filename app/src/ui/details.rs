//! The details panel on the right: every field of the selected rows.

use crate::ui::workspace::WorkspaceView;
use crate::ui::theme;
use gpui_kit::*;

impl WorkspaceView {
    pub fn render_details(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx);
        div().w(px(330.0)).h_full().flex_none().bg(th.window_bg).border_l_1().border_color(th.grid_line).into_any_element()
    }
}

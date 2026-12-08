//! The Server activity tab.

use crate::ui::workspace::WorkspaceView;
use gpui_kit::*;

impl WorkspaceView {
    pub fn render_activity_tab(&mut self, _id: u64, _window: &mut Window, _cx: &mut Context<Self>) -> AnyElement {
        Empty.into_any_element()
    }
}

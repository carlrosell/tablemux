//! The workspace's dialogs (confirmations, previews, pickers).

use crate::ui::workspace::WorkspaceView;
use gpui_kit::*;

impl WorkspaceView {
    pub fn render_dialog(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<AnyElement> {
        None
    }
}

//! TEMPORARY (fork D): stand-ins for views other forks write. Delete this file and its
//! `mod` line when their real versions are merged.

use crate::ui::workspace::WorkspaceView;
use gpui_kit::*;

impl WorkspaceView {
    /// Written by fork C in ui/history.rs.
    pub fn render_history(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> AnyElement {
        Empty.into_any_element()
    }

    /// Written by fork B: the Column, Index and Import dialogs.
    pub fn render_table_dialog(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<AnyElement> {
        None
    }
}

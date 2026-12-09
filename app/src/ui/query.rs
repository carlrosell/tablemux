//! A query tab: the SQL editor with completion, and the results under it.

use crate::ui::grid::GridEvent;
use crate::ui::workspace::WorkspaceView;
use gpui_kit::*;

/// The right-click menu of a result row (none: the usual cell menu).
pub const ROW_MENU: &[&str] = &[];

/// What query tabs keep between frames.
#[derive(Default)]
pub struct QueryUi {}

/// Called after the workspace's state changed (a result arrived, a tab opened).
pub fn after_change(_v: &mut WorkspaceView, _window: &mut Window, _cx: &mut Context<WorkspaceView>) {}

impl WorkspaceView {
    pub fn render_query_tab(&mut self, _id: u64, _window: &mut Window, _cx: &mut Context<Self>) -> AnyElement {
        Empty.into_any_element()
    }

    /// Runs the statement under the cursor of query tab `id`, or all of them.
    pub fn run_query(&mut self, _id: u64, _all: bool, _window: &mut Window, _cx: &mut Context<Self>) {}

    /// Shows the plan of the statement under the cursor; `analyze` runs it for real timings.
    pub fn explain_query(&mut self, _id: u64, _analyze: bool, _window: &mut Window, _cx: &mut Context<Self>) {}

    pub fn query_grid_event(&mut self, _tab: u64, _ev: GridEvent, _window: &mut Window, _cx: &mut Context<Self>) {}
}

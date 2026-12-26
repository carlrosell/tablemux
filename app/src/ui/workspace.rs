//! The workspace window: toolbar, sidebar, tabs and what each tab shows. This file holds
//! the view, its wiring to the database worker and the layout; each part of the window
//! is drawn by its own module.

use crate::model::Connection;
use crate::ui::fields::Fields;
use crate::ui::grid::GridEdit;
use crate::ui::state::{Act, TabKind, Workspace};
use crate::ui::theme;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use std::time::Duration;

pub const SIDEBAR_W: f32 = 260.0;
pub const DETAILS_W: f32 = 290.0;
/// The least room a tab needs. Where both side panels would leave less, only one shows.
const MIN_CENTER: f32 = 440.0;

/// Asks the window to go back to the connection list.
pub struct Leave;

pub struct WorkspaceView {
    pub ws: Workspace,
    /// Text fields drawn in the workspace, by key.
    pub fields: Fields<WorkspaceView>,
    /// Focus for the grid on screen, so arrow keys move its selection.
    pub grid_focus: FocusHandle,
    /// Focus for the workspace itself, so its shortcuts work while nothing inside has it.
    pub focus: FocusHandle,
    /// The cell being edited in place.
    pub grid_edit: Option<GridEdit>,
    /// The cell last right-clicked, which the cell menu acts on.
    pub menu_cell: Option<(u64, usize, usize)>,
    /// What each part of the window keeps between frames.
    pub chrome: crate::ui::chrome::ChromeUi,
    pub table_ui: crate::ui::table::TableUi,
    pub query_ui: crate::ui::query::QueryUi,
    /// Testing aid: (table to open, SQL to run, view) once connected.
    pub test_open: Option<(String, String, String)>,
    _tasks: Vec<Task<()>>,
}

impl EventEmitter<Leave> for WorkspaceView {}

impl WorkspaceView {
    pub fn new(conn: Connection, window: &mut Window, cx: &mut Context<Self>) -> WorkspaceView {
        let (waker, rx) = waker_channel();
        let ws = Workspace::new(conn, waker);
        let mut tasks = Vec::new();
        // news from the database worker: read it on this thread and redraw
        tasks.push(cx.spawn_in(window, async move |this, cx| {
            while rx.recv().await.is_ok() {
                while rx.try_recv().is_ok() {}
                if this.update_in(cx, |v, window, cx| v.poll(window, cx)).is_err() {
                    break;
                }
            }
        }));
        // timers: toasts that run out, server activity refreshes
        tasks.push(cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            if this.update_in(cx, |v, window, cx| v.tick(window, cx)).is_err() {
                break;
            }
        }));
        WorkspaceView {
            ws,
            fields: Fields::default(),
            grid_focus: cx.focus_handle(),
            focus: cx.focus_handle(),
            grid_edit: None,
            menu_cell: None,
            chrome: Default::default(),
            table_ui: Default::default(),
            query_ui: Default::default(),
            test_open: None,
            _tasks: tasks,
        }
    }

    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ws.poll();
        self.after_change(window, cx);
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let had_toast = self.ws.toast.is_some();
        if self.ws.toast.as_ref().is_some_and(|t| std::time::Instant::now() >= t.2) {
            self.ws.toast = None;
            self.ws.toast_file = None;
        }
        let activity = self.ws.tabs.iter().any(|t| matches!(t.kind, TabKind::Activity(_)));
        if activity {
            // server activity refreshes itself while shown
            self.ws.poll();
        }
        if activity || had_toast != self.ws.toast.is_some() {
            self.after_change(window, cx);
        }
    }

    /// Runs the workspace's actions, then lets the window catch up.
    pub fn apply(&mut self, acts: Vec<Act>, cx: &mut Context<Self>) {
        if acts.is_empty() {
            return;
        }
        self.ws.apply(acts);
        if let Some(s) = self.ws.clipboard.take() {
            cx.write_to_clipboard(ClipboardItem::new_string(s));
        }
        if self.ws.leave {
            cx.emit(Leave);
        }
        cx.notify();
    }

    /// Same as `apply`, from a place that has the window.
    pub fn act(&mut self, acts: Vec<Act>, window: &mut Window, cx: &mut Context<Self>) {
        self.apply(acts, cx);
        self.after_change(window, cx);
    }

    /// Things to do whenever the state may have changed.
    fn after_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.ws.clipboard.take() {
            cx.write_to_clipboard(ClipboardItem::new_string(s));
        }
        self.run_test_open();
        crate::ui::query::after_change(self, window, cx);
        if self.ws.leave {
            cx.emit(Leave);
        }
        cx.notify();
    }

    /// Testing aid: opens TABLEMUX_TEST_OPEN and runs TABLEMUX_TEST_SQL once the list of
    /// tables is in.
    fn run_test_open(&mut self) {
        use crate::ui::state::{test_run, Status, TableView};
        let Some((table, sql_text, view)) = self.test_open.clone() else { return };
        if self.ws.status != Status::Ready {
            if matches!(self.ws.status, Status::Failed(_)) {
                self.test_open = None;
            }
            return;
        }
        if let Some(item) = self.ws.items.iter().find(|i| i.name == table).cloned() {
            let v = if view == "structure" { TableView::Structure } else { TableView::Data };
            self.ws.open_item(item, true, v);
            if !sql_text.is_empty() {
                let id = self.ws.new_query(sql_text.clone());
                self.ws.apply(vec![test_run(id, &sql_text)]);
            }
            self.test_open = None;
        } else if table.is_empty() {
            if !sql_text.is_empty() {
                let id = self.ws.new_query(sql_text.clone());
                self.ws.apply(vec![test_run(id, &sql_text)]);
            }
            self.test_open = None;
        } else if !self.ws.items_loading {
            // no such table
            self.test_open = None;
        }
    }

    /// Whether the window is too narrow for both side panels.
    fn one_panel(&self, window: &Window) -> bool {
        f32::from(window.viewport_size().width) < SIDEBAR_W + DETAILS_W + MIN_CENTER
    }

    /// Which side panels are on screen: (sidebar, row details).
    pub fn panels(&self, window: &Window) -> (bool, bool) {
        let (left, right) = (self.ws.show_left, self.ws.show_right);
        if left && right && self.one_panel(window) {
            (!self.ws.right_last, self.ws.right_last)
        } else {
            (left, right)
        }
    }

    /// The width of the tab area, between the side panels.
    pub fn center_width(&self, window: &Window) -> f32 {
        let (left, right) = self.panels(window);
        f32::from(window.viewport_size().width) - if left { SIDEBAR_W } else { 0.0 } - if right { DETAILS_W } else { 0.0 }
    }

    pub fn toggle_sidebar(&mut self, window: &Window) {
        self.ws.show_left = !self.panels(window).0;
        self.ws.right_last = false;
        if !self.ws.show_left && self.one_panel(window) {
            // closing it is to make room, so don't bring row details up in its place
            self.ws.show_right = false;
        }
    }

    /// In a narrow window the sidebar makes way, and comes back when row details closes.
    pub fn toggle_details(&mut self, window: &Window) {
        self.ws.show_right = !self.panels(window).1;
        self.ws.right_last = self.ws.show_right;
    }

    /// The id of the tab on screen.
    pub fn active_id(&self) -> Option<u64> {
        self.ws.active.and_then(|a| self.ws.tabs.get(a)).map(|t| t.id)
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = theme::get(cx).clone();
        // shortcuts reach the workspace only through something focused inside it
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        let content: AnyElement = match self.ws.active.and_then(|a| self.ws.tabs.get(a)).map(|t| (t.id, &t.kind)) {
            Some((id, TabKind::Table(_))) => self.render_table_tab(id, window, cx),
            Some((id, TabKind::Query(_))) => self.render_query_tab(id, window, cx),
            Some((id, TabKind::Activity(_))) => self.render_activity_tab(id, window, cx),
            None => self.render_empty_workspace(window, cx),
        };
        let center = v_flex().flex_1().min_w_0().h_full().child(self.render_tab_bar(window, cx)).child(div().flex_1().min_h_0().child(content));
        let (show_left, show_right) = self.panels(window);
        let mut body = h_flex().flex_1().min_h_0().w_full();
        if show_left {
            body = body.child(self.render_sidebar(window, cx));
        }
        body = body.child(center);
        if show_right {
            body = body.child(self.render_details(window, cx));
        }
        let mut root = v_flex()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .bg(th.window_bg)
            .text_color(th.text)
            .font_family(theme::system_font())
            .child(self.render_toolbar(window, cx))
            .child(body);
        root = self.wire_shortcuts(root, window, cx);
        if self.ws.show_console {
            root = root.child(self.render_console(window, cx));
        }
        let drop_hint = self.render_drop_hint(cx);
        root.on_drag_move::<ExternalPaths>(cx.listener(|this, _: &DragMoveEvent<ExternalPaths>, _, cx| {
            if !this.table_ui.drop_hover {
                this.table_ui.drop_hover = true;
                cx.notify();
            }
        }))
        .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, window, cx| {
            this.table_ui.drop_hover = false;
            if let Some(p) = paths.paths().first().cloned() {
                this.on_file_drop(p, window, cx);
            }
        }))
        .children(self.render_dialog(window, cx))
        .children(self.render_toast(window, cx))
        .children(drop_hint)
    }
}

/// A waker for the database worker, and the channel it wakes.
fn waker_channel() -> (crate::wake::Waker, async_channel::Receiver<()>) {
    let (tx, rx) = async_channel::bounded::<()>(1);
    let waker: crate::wake::Waker = std::sync::Arc::new(move || {
        let _ = tx.try_send(());
    });
    (waker, rx)
}

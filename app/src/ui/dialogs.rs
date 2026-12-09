//! The workspace's dialogs: confirmations, the review of pending changes, the database
//! and "open anything" pickers, clearing history and killing a session.

use crate::db::{Item, Req};
use crate::ui::chrome::item_icon;
use crate::ui::fields::FieldEvent;
use crate::ui::icons::Icon;
use crate::ui::state::{group, Act, Dialog, Tab, TabKind, TableView};
use crate::ui::theme::{self, Theme};
use crate::ui::widgets::{self, button, Kind};
use crate::ui::workspace::WorkspaceView;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// The dialog's frame: a dimmed backdrop and a card `width` points wide.
pub fn modal(id: &'static str, th: &Theme, width: f32, body: impl IntoElement) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .bg(gpui_kit::black().opacity(if th.dark { 0.59 } else { 0.27 }))
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .child(
            div()
                .id("modal-card")
                .w(px(width))
                .max_h(relative(0.9))
                .overflow_y_scroll()
                .bg(th.elevated)
                .border_1()
                .border_color(th.grid_line)
                .rounded(px(14.0))
                .p(px(24.0))
                .shadow(vec![BoxShadow {
                    color: gpui_kit::black().opacity(if th.dark { 0.63 } else { 0.24 }),
                    offset: point(px(0.0), px(24.0)),
                    blur_radius: px(60.0),
                    spread_radius: px(0.0),
                    inset: false,
                }])
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(body),
        )
}

/// The dialog's title and the line under it.
pub fn modal_title(th: &Theme, title: &str, subtitle: &str) -> Div {
    v_flex()
        .pb(px(14.0))
        .gap(px(2.0))
        .child(div().text_size(px(17.0)).font_weight(FontWeight::BOLD).text_color(th.text).child(title.to_string()))
        .when(!subtitle.is_empty(), |d| d.child(div().text_size(px(12.5)).text_color(th.muted).child(subtitle.to_string())))
}

/// SQL in a framed box, colored like the editor.
pub fn sql_box(th: &Theme, sql: &str) -> Div {
    div()
        .w_full()
        .bg(th.input_bg)
        .border_1()
        .border_color(th.grid_line)
        .rounded(px(8.0))
        .p(px(10.0))
        .font_family(theme::mono_font())
        .text_size(px(12.0))
        .text_color(th.sql.text)
        .child(highlighted(th, sql))
}

/// `sql` with TableMux's SQL colors.
pub fn highlighted(th: &Theme, sql: &str) -> StyledText {
    let runs: Vec<_> = crate::sql::tokens(sql).into_iter().map(|(r, t)| (r, HighlightStyle { color: Some(th.sql.of(t)), ..Default::default() })).collect();
    StyledText::new(sql.to_string()).with_highlights(runs)
}

/// A row of a picker: an icon, a name and a note on the right.
pub fn picker_row(id: impl Into<ElementId>, th: &Theme, icon: Icon, icon_color: Hsla, text: &str, right: &str, highlight: bool) -> Stateful<Div> {
    let soft = th.accent_soft;
    h_flex()
        .id(id)
        .h(px(34.0))
        .w_full()
        .flex_none()
        .px(px(11.0))
        .gap(px(11.0))
        .rounded(px(8.0))
        .cursor_pointer()
        .when(highlight, |d| d.bg(th.hover))
        .hover(move |s| s.bg(soft))
        .child(div().flex_none().text_color(icon_color).child(icon.kit().size(px(14.0))))
        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.5)).text_color(th.text).child(text.to_string()))
        .when(!right.is_empty(), |d| d.child(div().flex_none().text_size(px(11.5)).text_color(th.faint).child(right.to_string())))
}

/// Buttons at the bottom right of a dialog.
fn footer() -> Div {
    h_flex().w_full().justify_end().gap(px(6.0)).pt(px(18.0))
}

impl WorkspaceView {
    pub fn render_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(d) = self.render_table_dialog(window, cx) {
            return Some(d);
        }
        let th = theme::get(cx).clone();
        let Some(dialog) = &self.ws.dialog else {
            // pickers start empty next time
            self.fields.forget("dlg-");
            return None;
        };
        let close = cx.listener(|this, _: &ClickEvent, _, cx| {
            this.ws.dialog = None;
            cx.notify();
        });
        let el = match dialog {
            Dialog::Confirm { title, message, statements, .. } => {
                let mut sql = v_flex().gap(px(4.0));
                for s in statements {
                    sql = sql.child(highlighted(&th, s));
                }
                modal(
                    "dlg-confirm",
                    &th,
                    440.0,
                    v_flex()
                        .child(modal_title(&th, title, message))
                        .child(div().w_full().bg(th.input_bg).border_1().border_color(th.grid_line).rounded(px(8.0)).p(px(10.0)).font_family(theme::mono_font()).text_size(px(12.0)).text_color(th.sql.text).child(sql))
                        .child(
                            footer()
                                .child(button("dlg-cancel", &th, Kind::Ghost, None, "Cancel", None, false).on_click(close))
                                .child(button("dlg-run", &th, Kind::Danger, None, "Run it", None, false).on_click(cx.listener(|this, _, window, cx| this.run_confirmed(window, cx)))),
                        ),
                )
            }
            Dialog::Preview { sql } => {
                let copy = sql.clone();
                modal(
                    "dlg-preview",
                    &th,
                    660.0,
                    v_flex()
                        .child(modal_title(&th, "Review changes", "These statements run together in one transaction when you commit."))
                        .child(
                            div()
                                .id("preview-sql")
                                .w_full()
                                .max_h(px(360.0))
                                .overflow_y_scroll()
                                .bg(th.input_bg)
                                .border_1()
                                .border_color(th.grid_line)
                                .rounded(px(8.0))
                                .p(px(10.0))
                                .font_family(theme::mono_font())
                                .text_size(px(12.0))
                                .text_color(th.sql.text)
                                .child(highlighted(&th, sql)),
                        )
                        .child(
                            footer()
                                .child(button("dlg-copy", &th, Kind::Secondary, None, "Copy SQL", None, false).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))))
                                .child(button("dlg-done", &th, Kind::Primary, None, "Done", None, false).on_click(close)),
                        ),
                )
            }
            Dialog::Databases { .. } => self.render_databases(&th, window, cx),
            Dialog::OpenAnything { .. } => self.render_open_anything(&th, window, cx),
            Dialog::ClearHistory => {
                let n = self.ws.history.entries.len();
                let what = if n == 1 { "the 1 query".to_string() } else { format!("the {} queries", group(n as i64)) };
                modal(
                    "dlg-clear",
                    &th,
                    400.0,
                    v_flex()
                        .child(modal_title(&th, "Clear history?", &format!("This forgets {what} run on {}. It can't be undone.", self.ws.conn.display_name())))
                        .child(
                            footer()
                                .pt(px(0.0))
                                .child(button("dlg-cancel", &th, Kind::Ghost, None, "Cancel", None, false).on_click(close))
                                .child(button("dlg-clear-go", &th, Kind::Danger, None, "Clear history", None, false).on_click(cx.listener(|this, _, _, cx| {
                                    this.ws.history.clear();
                                    this.ws.history_search.clear();
                                    this.ws.dialog = None;
                                    cx.notify();
                                }))),
                        ),
                )
            }
            Dialog::Kill { tab, session } => {
                let (tab, pid) = (*tab, session.pid);
                let query: String = session.query.lines().take(8).collect::<Vec<_>>().join("\n");
                modal(
                    "dlg-kill",
                    &th,
                    460.0,
                    v_flex()
                        .child(modal_title(&th, &format!("Kill session {pid}?"), &crate::activity::kill_message(session)))
                        .when(!query.is_empty(), |d| d.child(sql_box(&th, &query)))
                        .child(
                            footer()
                                .child(button("dlg-cancel", &th, Kind::Ghost, None, "Cancel", None, false).on_click(close))
                                .child(button("dlg-kill-go", &th, Kind::Danger, None, "Kill session", None, false).on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(Tab { kind: TabKind::Activity(t), .. }) = this.ws.tabs.iter_mut().find(|t| t.id == tab) {
                                        t.signal(pid, true);
                                    }
                                    this.ws.dialog = None;
                                    cx.notify();
                                }))),
                        ),
                )
            }
            // the table tab's dialogs (column, index, import) are drawn by render_table_dialog
            Dialog::Column { .. } | Dialog::Index { .. } | Dialog::Import { .. } => return None,
        };
        Some(el.into_any_element())
    }

    /// Runs the statements of the Confirm dialog (closing the tab of a dropped table).
    fn run_confirmed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Confirm { statements, drop_item, tab, .. }) = self.ws.dialog.take() else { return };
        let mut acts = Vec::new();
        if let Some((s, n)) = drop_item {
            if let Some(i) = self.ws.tabs.iter().position(|t| matches!(&t.kind, TabKind::Table(tt) if tt.schema == s && tt.name == n)) {
                acts.push(Act::CloseTab(i));
            }
        }
        let db = self.ws.conn.database_or_default();
        statements.iter().for_each(|s| self.ws.history.add(s, &db));
        self.ws.db.send(Req::Batch { tab, statements });
        self.act(acts, window, cx);
        cx.notify();
    }

    fn render_databases(&mut self, th: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let fresh = self.fields.get("dlg-dbs").is_none();
        let start = match &self.ws.dialog {
            Some(Dialog::Databases { filter, .. }) => filter.clone(),
            _ => String::new(),
        };
        let input = self.fields.input("dlg-dbs", window, cx, |s| s.placeholder("Search databases").default_value(start), |this, ev, text, window, cx| {
            let Some(Dialog::Databases { list, filter }) = &mut this.ws.dialog else { return };
            *filter = text;
            if ev == FieldEvent::Enter {
                let f = filter.to_lowercase();
                if let Some(d) = list.as_ref().and_then(|l| l.iter().find(|d| d.to_lowercase().contains(&f))).cloned() {
                    this.ws.dialog = None;
                    this.act(vec![Act::UseDatabase(d)], window, cx);
                }
            }
            cx.notify();
        });
        if fresh {
            self.fields.focus("dlg-dbs", window, cx);
        }
        let Some(Dialog::Databases { list, filter }) = &self.ws.dialog else { unreachable!() };
        let current = self.ws.conn.database_or_default();
        let body: AnyElement = match list {
            None => div().h(px(90.0)).child(widgets::loading(th, "Loading databases…", 18.0)).into_any_element(),
            Some(l) => {
                let f = filter.to_lowercase();
                let mut rows = v_flex().gap(px(1.0));
                for (i, d) in l.iter().filter(|d| d.to_lowercase().contains(&f)).enumerate() {
                    let is_current = *d == current;
                    let name = d.clone();
                    rows = rows.child(picker_row(("db", i), th, Icon::Database, th.accent, d, if is_current { "current" } else { "" }, is_current).on_click(cx.listener(move |this, _, window, cx| {
                        this.ws.dialog = None;
                        this.act(vec![Act::UseDatabase(name.clone())], window, cx);
                    })));
                }
                div().id("dbs-list").max_h(px(320.0)).overflow_y_scroll().child(rows).into_any_element()
            }
        };
        modal(
            "dlg-dbs",
            th,
            400.0,
            v_flex().child(modal_title(th, "Switch database", "Open another database on this server.")).child(widgets::search_input(th, &input)).child(div().h(px(8.0))).child(body),
        )
    }

    fn render_open_anything(&mut self, th: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let fresh = self.fields.get("dlg-any").is_none();
        let start = match &self.ws.dialog {
            Some(Dialog::OpenAnything { filter }) => filter.clone(),
            _ => String::new(),
        };
        let input = self.fields.input("dlg-any", window, cx, |s| s.placeholder("Jump to a table, view or function…").default_value(start), |this, ev, text, window, cx| {
            let Some(Dialog::OpenAnything { filter }) = &mut this.ws.dialog else { return };
            *filter = text;
            if ev == FieldEvent::Enter {
                let first = find_items(&this.ws.items, filter).first().map(|i| (*i).clone());
                this.ws.dialog = None;
                if let Some(item) = first {
                    this.act(vec![Act::OpenItem { item, new_tab: true, view: TableView::Data }], window, cx);
                }
            }
            cx.notify();
        });
        if fresh {
            self.fields.focus("dlg-any", window, cx);
        }
        let Some(Dialog::OpenAnything { filter }) = &self.ws.dialog else { unreachable!() };
        let shown = find_items(&self.ws.items, filter);
        let mut rows = v_flex().gap(px(1.0));
        for (n, it) in shown.iter().enumerate() {
            let (icon, _) = item_icon(th, it.kind);
            let item = (*it).clone();
            rows = rows.child(picker_row(("any", n), th, icon, th.accent, &it.name, it.kind.section(), n == 0).on_click(cx.listener(move |this, _, window, cx| {
                this.ws.dialog = None;
                this.act(vec![Act::OpenItem { item: item.clone(), new_tab: true, view: TableView::Data }], window, cx);
            })));
        }
        if shown.is_empty() {
            rows = rows.child(div().text_color(th.faint).child("No matches"));
        }
        modal(
            "dlg-any",
            th,
            520.0,
            v_flex().child(widgets::search_input(th, &input)).child(div().h(px(10.0))).child(div().id("any-list").max_h(px(340.0)).overflow_y_scroll().child(rows)),
        )
    }
}

/// Items whose name contains `filter` (any case), the first 50.
fn find_items<'a>(items: &'a [Item], filter: &str) -> Vec<&'a Item> {
    let f = filter.to_lowercase();
    items.iter().filter(|i| i.name.to_lowercase().contains(&f)).take(50).collect()
}

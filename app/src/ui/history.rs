//! The History panel in the sidebar: every query run on this connection, by day.

// the sidebar (ui/chrome.rs) draws this panel; until it does, nothing calls it
#![allow(dead_code)]

use crate::history;
use crate::sql;
use crate::ui::state::{Act, Dialog};
use crate::ui::theme::{self, Theme};
use crate::ui::widgets;
use crate::ui::workspace::WorkspaceView;
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

enum Row {
    Day(String),
    Entry(usize),
}

const DAY_H: f32 = 28.0;
const ENTRY_H: f32 = 46.0;

/// The panel's list, kept while the search and the entries stay the same.
pub struct HistoryList {
    key: (String, usize, u64),
    rows: Rc<Vec<Row>>,
    state: ListState,
}

/// `text` as colored runs of SQL, flattened to one line and cut to `max` characters.
pub fn sql_preview(th: &Theme, text: &str, max: usize) -> StyledText {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect();
    let runs: Vec<(std::ops::Range<usize>, HighlightStyle)> =
        sql::tokens(&flat).into_iter().map(|(r, t)| (r, HighlightStyle { color: Some(th.sql.of(t)), ..Default::default() })).collect();
    StyledText::new(flat).with_highlights(runs)
}

impl WorkspaceView {
    /// The History panel, for the sidebar when `ws.side_mode` is `SideMode::History`.
    pub fn render_history(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let empty = self.ws.history.entries.is_empty();
        let head = h_flex()
            .w_full()
            .flex_none()
            .justify_between()
            .child(widgets::section_label(&th, "History"))
            .when(!empty, |d| {
                d.child(
                    div()
                        .id("history-clear")
                        .text_size(px(11.5))
                        .text_color(th.faint)
                        .cursor_pointer()
                        .hover(|s| s.text_color(th.text))
                        .tooltip(|window, cx| Tooltip::new("Forget every query run on this connection").build(window, cx))
                        .child("Clear…")
                        .on_click(cx.listener(|this, _, window, cx| this.act(vec![Act::Dialog(Dialog::ClearHistory)], window, cx))),
                )
            });
        let mut panel = v_flex().size_full().gap(px(6.0)).child(head);
        if empty {
            return panel
                .child(div().text_size(px(12.0)).text_color(th.faint).child("Queries you run on this connection appear here, and stay after you quit."))
                .into_any_element();
        }
        let initial = self.ws.history_search.clone();
        let search = self.fields.input(
            "history-search",
            window,
            cx,
            |s| s.placeholder("Search history").default_value(initial),
            |this, _, text, _, cx| {
                this.ws.history_search = text;
                cx.notify();
            },
        );
        panel = panel.child(widgets::search_input(&th, &search));

        let hits = self.ws.history.search(&self.ws.history_search);
        if hits.is_empty() {
            return panel.child(div().text_size(px(12.0)).text_color(th.faint).child("No queries match.")).into_any_element();
        }
        let key = (self.ws.history_search.clone(), self.ws.history.entries.len(), self.ws.history.entries.last().map(|e| e.at).unwrap_or(0));
        if self.query_ui.history.as_ref().is_none_or(|h| h.key != key) {
            let now = history::now();
            let mut rows = Vec::with_capacity(hits.len() + 8);
            let mut last_day = String::new();
            for &i in &hits {
                let day = history::day_label(self.ws.history.entries[i].at, now);
                if day != last_day {
                    rows.push(Row::Day(day.clone()));
                    last_day = day;
                }
                rows.push(Row::Entry(i));
            }
            let state = match self.query_ui.history.take() {
                Some(h) => {
                    h.state.reset(rows.len());
                    h.state
                }
                None => ListState::new(rows.len(), ListAlignment::Top, px(200.0)),
            };
            self.query_ui.history = Some(HistoryList { key, rows: Rc::new(rows), state });
        }
        let h = self.query_ui.history.as_ref().unwrap();
        let rows = h.rows.clone();
        let view = cx.entity();
        let current_db = self.ws.conn.database_or_default();
        let list = list(h.state.clone(), move |ix, _window, cx| {
            let th = theme::get(cx).clone();
            match &rows[ix] {
                Row::Day(day) => div()
                    .h(px(DAY_H))
                    .w_full()
                    .flex()
                    .items_end()
                    .pb(px(6.0))
                    .pl(px(8.0))
                    .text_size(px(11.5))
                    .text_color(th.muted)
                    .child(day.clone())
                    .into_any_element(),
                Row::Entry(i) => {
                    let i = *i;
                    let Some(e) = view.read(cx).ws.history.entries.get(i) else { return Empty.into_any_element() };
                    let sql_text = e.sql.clone();
                    let time = history::time_label(e.at);
                    let other_db = e.db != current_db && !e.db.is_empty();
                    let db = e.db.clone();
                    let at = e.at;
                    let (v_open, v_menu) = (view.clone(), view.clone());
                    let tip_sql = sql_text.clone();
                    let th_tip = th.clone();
                    div()
                        .id(("history", i))
                        .h(px(ENTRY_H))
                        .w_full()
                        .py(px(1.0))
                        .child(
                            div()
                                .size_full()
                                .rounded(px(7.0))
                                .px(px(8.0))
                                .pt(px(6.0))
                                .flex()
                                .gap(px(8.0))
                                .hover(|s| s.bg(th.hover))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h(px(32.0))
                                        .overflow_hidden()
                                        .font_family(theme::mono_font())
                                        .text_size(px(11.0))
                                        .line_height(px(15.0))
                                        .text_color(th.text)
                                        .child(sql_preview(&th, &sql_text, 200)),
                                )
                                .child(
                                    v_flex()
                                        .flex_none()
                                        .items_end()
                                        .gap(px(2.0))
                                        .max_w(px(80.0))
                                        .text_size(px(10.5))
                                        .text_color(th.faint)
                                        .child(time.clone())
                                        .when(other_db, |d| d.child(div().max_w(px(72.0)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(db.clone()))),
                                ),
                        )
                        .on_click(move |e, window, cx| {
                            if e.click_count() >= 2 {
                                let sql = sql_text.clone();
                                v_open.update(cx, |v, cx| v.act(vec![Act::NewQuery(sql)], window, cx));
                            }
                        })
                        .tooltip(move |window, cx| {
                            let th = th_tip.clone();
                            let sql = tip_sql.clone();
                            let db = db.clone();
                            let time = time.clone();
                            Tooltip::element(move |_, _| {
                                let lines: Vec<&str> = sql.lines().collect();
                                let mut shown = lines.iter().take(24).copied().collect::<Vec<_>>().join("\n");
                                if lines.len() > 24 {
                                    shown.push_str(&format!("\n… {} more lines", lines.len() - 24));
                                }
                                let day = history::day_label(at, history::now());
                                let when = if day == "Today" || day == "Yesterday" { format!("{day} at {time}") } else { format!("{day}, {time}") };
                                v_flex()
                                    .max_w(px(460.0))
                                    .gap(px(4.0))
                                    .child(div().font_family(theme::mono_font()).text_size(px(11.5)).text_color(th.text).child(shown))
                                    .child(div().text_size(px(11.5)).text_color(th.muted).child(format!("{when} on {db}")))
                                    .child(div().text_size(px(11.5)).text_color(th.faint).child("Double-click to open in a new query"))
                            })
                            .build(window, cx)
                        })
                        .context_menu(move |menu, _, _| {
                            let (a, b, c) = (v_menu.clone(), v_menu.clone(), v_menu.clone());
                            menu.item(PopupMenuItem::new("Open in new query").on_click(move |_, window, cx| {
                                a.update(cx, |v, cx| {
                                    if let Some(e) = v.ws.history.entries.get(i) {
                                        let sql = e.sql.clone();
                                        v.act(vec![Act::NewQuery(sql)], window, cx);
                                    }
                                });
                            }))
                            .item(PopupMenuItem::new("Copy SQL").on_click(move |_, _, cx| {
                                let sql = b.read(cx).ws.history.entries.get(i).map(|e| e.sql.clone());
                                if let Some(sql) = sql {
                                    cx.write_to_clipboard(ClipboardItem::new_string(sql));
                                }
                            }))
                            .separator()
                            .item(PopupMenuItem::new("Remove from history").on_click(move |_, _, cx| {
                                c.update(cx, |v, cx| {
                                    v.ws.history.remove(i);
                                    cx.notify();
                                });
                            }))
                        })
                        .into_any_element()
                }
            }
        })
        .flex_1()
        .min_h_0();
        panel.child(list).into_any_element()
    }
}

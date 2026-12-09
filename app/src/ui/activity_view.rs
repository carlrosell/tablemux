//! The Server activity tab: every session on the server, refreshed every few seconds,
//! with Cancel and Kill.

use crate::activity::{blocking_counts, duration, status, ActivityTab, Show, REFRESH_SECS};
use crate::db::Session;
use crate::ui::chrome::acts_click;
use crate::ui::fields::FieldEvent;
use crate::ui::icons::Icon;
use crate::ui::state::{Act, Dialog, TabKind};
use crate::ui::theme::{self, Theme};
use crate::ui::widgets::{self, icon_button_sized};
use crate::ui::workspace::WorkspaceView;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const PID_W: f32 = 86.0;
const USER_W: f32 = 120.0;
const DB_W: f32 = 130.0;
const DUR_W: f32 = 84.0;
const ROW_H: f32 = 34.0;

impl WorkspaceView {
    fn activity_tab(&mut self, id: u64) -> Option<&mut ActivityTab> {
        match &mut self.ws.tab_mut(id)?.kind {
            TabKind::Activity(t) => Some(t),
            _ => None,
        }
    }

    pub fn render_activity_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let search = self.fields.input(&format!("act-search-{id}"), window, cx, |s| s.placeholder("Search sessions"), move |this, ev, text, _, cx| {
            if ev == FieldEvent::Changed {
                if let Some(t) = this.activity_tab(id) {
                    t.search = text;
                }
                cx.notify();
            }
        });
        let current_db = self.ws.conn.database_or_default();
        let Some(TabKind::Activity(t)) = self.ws.tabs.iter().find(|t| t.id == id).map(|t| &t.kind) else { return Empty.into_any_element() };
        let width = f32::from(window.viewport_size().width) - if self.ws.show_left { 260.0 } else { 0.0 } - if self.ws.show_right { 330.0 } else { 0.0 } - 32.0;

        // summary, and live / paused
        let active = t.sessions.iter().filter(|s| s.state == "active").count();
        let blocked = t.sessions.iter().filter(|s| !s.blocked_by.is_empty()).count();
        let idle_tx = t.sessions.iter().filter(|s| s.state.starts_with("idle in transaction")).count();
        let n = t.sessions.len();
        let mut parts = vec![(format!("{n} session{}", if n == 1 { "" } else { "s" }), th.text)];
        if blocked > 0 {
            parts.push((format!("{blocked} blocked"), th.error));
        }
        if idle_tx > 0 {
            parts.push((format!("{idle_tx} idle in transaction"), th.warning));
        }
        parts.push((format!("{active} running"), th.muted));
        let mut summary = h_flex().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().gap(px(8.0));
        if t.loaded {
            for (i, (text, color)) in parts.into_iter().enumerate() {
                if i > 0 {
                    summary = summary.child(div().text_color(th.faint).child("·"));
                }
                summary = summary.child(div().text_size(px(13.0)).text_color(color).child(text));
            }
        }
        let paused = t.paused;
        let live = h_flex()
            .id("act-live")
            .flex_none()
            .gap(px(8.0))
            .child(div().size(px(7.0)).rounded_full().bg(if paused { th.faint } else { th.success }))
            .child(div().text_size(px(12.0)).text_color(th.muted).child(if paused { "Paused" } else { "Live" }))
            .tooltip(|window, cx| Tooltip::new(format!("Updates every {REFRESH_SECS:.0} seconds while this tab is open")).build(window, cx))
            .child(
                icon_button_sized("act-pause", &th, if paused { Icon::Play } else { Icon::Pause }, if paused { "Resume updates" } else { "Pause updates" }, false, 26.0, 12.0).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(t) = this.activity_tab(id) {
                        t.paused = !t.paused;
                        t.refresh_soon();
                    }
                    cx.notify();
                })),
            );

        // filters
        let view = cx.entity().downgrade();
        let show = widgets::segmented("act-show", &th, t.show, &[(Show::Active, "Active"), (Show::All, "All")], None, move |v, _, cx| {
            if let Some(view) = view.upgrade() {
                view.update(cx, |w, cx| {
                    if let Some(t) = w.activity_tab(id) {
                        t.show = v;
                    }
                    cx.notify();
                });
            }
        });
        let this_db = Checkbox::new(("act-this-db", id as usize))
            .label("Only this database")
            .checked(t.this_db)
            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                if let Some(t) = this.activity_tab(id) {
                    t.this_db = *checked;
                }
                cx.notify();
            }));
        let narrow = width < 520.0;
        let search_el = div().w(px((width - 360.0).clamp(120.0, 240.0))).child(widgets::search_input(&th, &search));
        let filters = h_flex()
            .gap(px(8.0))
            .child(show)
            .child(div().w(px(4.0)))
            .child(div().id("act-db-tip").child(this_db).tooltip(move |window, cx| Tooltip::new(format!("Hide sessions on other databases than {current_db}")).build(window, cx)))
            .child(div().flex_1())
            .when(!narrow, |d| d.child(search_el));

        let mut body = v_flex().size_full().px(px(16.0)).pt(px(12.0)).pb(px(8.0)).child(h_flex().w_full().child(summary).child(live)).child(div().h(px(8.0))).child(filters);
        if narrow {
            body = body.child(div().h(px(6.0))).child(widgets::search_input(&th, &search));
        }
        body = body.child(div().h(px(10.0)));
        if let Some(e) = &t.error {
            body = body.child(widgets::error_box(&th, e)).child(div().h(px(8.0)));
        }
        if !t.loaded {
            if t.error.is_none() {
                body = body.child(div().h(px(120.0)).child(widgets::loading(&th, if t.connected { "Loading sessions…" } else { "Connecting…" }, 20.0)));
            }
            return body.into_any_element();
        }

        // columns, hidden when there's no room
        let show_user = width >= 620.0;
        let show_db = width >= 900.0 && !t.this_db;
        let show_status = width >= 480.0;
        let status_w = (width * 0.2).clamp(150.0, 230.0);
        let head = |s: &str| div().text_size(px(11.0)).text_color(th.faint).whitespace_nowrap().child(s.to_uppercase());
        let header = h_flex()
            .h(px(26.0))
            .w_full()
            .flex_none()
            .px(px(10.0))
            .border_b_1()
            .border_color(th.grid_line_soft)
            .child(div().w(px(PID_W)).flex_none().pl(px(14.0)).child(head("pid")))
            .when(show_user, |d| d.child(div().w(px(USER_W)).flex_none().child(head("user"))))
            .when(show_db, |d| d.child(div().w(px(DB_W)).flex_none().child(head("database"))))
            .child(div().w(px(DUR_W)).flex_none().pr(px(14.0)).flex().justify_end().child(head("time")))
            .when(show_status, |d| d.child(div().w(px(status_w)).flex_none().child(head("status"))))
            .child(div().flex_1().pl(px(12.0)).child(head("query")));
        body = body.child(header);

        let rows: Vec<Session> = t.visible(&self.ws.conn.database_or_default()).into_iter().cloned().collect();
        if rows.is_empty() {
            let msg = if !t.search.trim().is_empty() {
                "No sessions match."
            } else if t.show == Show::Active {
                "Nothing is running. Choose All to see idle sessions too."
            } else {
                "No other sessions."
            };
            return body.child(div().pt(px(30.0)).w_full().flex().justify_center().text_color(th.muted).child(msg)).into_any_element();
        }
        let counts = blocking_counts(&t.sessions);
        let selected = t.selected;
        let cols = Cols { show_user, show_db, show_status, status_w, selected };
        let mut list = v_flex().w_full();
        for s in rows {
            let blocking = counts.get(&s.pid).copied().unwrap_or(0);
            list = list.child(self.session_row(&th, id, s, blocking, &cols, cx));
        }
        body.child(div().id(("act-rows", id as usize)).flex_1().min_h_0().overflow_y_scroll().child(list)).into_any_element()
    }

    fn session_row(&self, th: &Theme, id: u64, s: Session, blocking: usize, c: &Cols, cx: &mut Context<Self>) -> impl IntoElement {
        let (dot, status_text, status_tone) = status(&s, blocking);
        let pid = s.pid;
        let is_selected = c.selected == Some(pid);
        let group: SharedString = format!("session-{pid}").into();
        let hover = th.hover;
        let mono = theme::mono_font();
        let user = if s.user.is_empty() { s.backend.clone() } else { s.user.clone() };
        let secs = s.secs().map(duration).unwrap_or_default();
        let flat: String = s.query.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(400).collect();
        let qcolor = if s.state == "idle" { th.faint } else { th.sql.text };
        let active = s.state == "active";

        // Cancel / Kill, shown on hover
        let pill = |pid_label: &'static str, danger: bool, tip: &'static str| {
            let (fg, bg_hover) = if danger { (th.error, th.error_soft) } else { (th.text, th.elevated) };
            div()
                .id(SharedString::from(format!("{pid_label}-{pid}")))
                .flex_none()
                .h(px(22.0))
                .px(px(9.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(th.grid_line)
                .bg(th.window_bg)
                .flex()
                .items_center()
                .text_size(px(12.0))
                .text_color(fg)
                .cursor_pointer()
                .hover(move |st| st.bg(bg_hover))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .child(pid_label)
        };
        let kill_session = s.clone();
        let actions = h_flex()
            .absolute()
            .right(px(6.0))
            .top_0()
            .bottom_0()
            .gap(px(6.0))
            .invisible()
            .group_hover(group.clone(), |st| st.visible())
            .when(active, |d| {
                d.child(pill("Cancel", false, "Stop the running query; the session stays connected").on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(t) = this.activity_tab(id) {
                        t.signal(pid, false);
                    }
                    cx.notify();
                })))
            })
            .child(pill("Kill", true, "End this session: its connection closes and any open transaction rolls back").on_click(cx.listener(move |this, _, window, cx| {
                this.act(vec![Act::Dialog(Dialog::Kill { tab: id, session: kill_session.clone() })], window, cx);
            })));

        // the hover card: the whole query and where the session comes from
        let lines: Vec<&str> = s.query.lines().collect();
        let mut tip = lines.iter().take(20).copied().collect::<Vec<_>>().join("\n");
        if lines.len() > 20 {
            tip.push_str(&format!("\n… {} more lines", lines.len() - 20));
        }
        let who = [s.application.as_str(), s.client.as_str()].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join(" · ");
        for extra in [who, s.xact_secs.map(|x| format!("Transaction open for {}", duration(x))).unwrap_or_default()] {
            if !extra.is_empty() {
                tip.push_str(&format!("\n{extra}"));
            }
        }
        tip.push_str("\nDouble-click to open the query · right-click for more");
        let tip = tip.trim_start().to_string();

        let open_q = s.query.clone();
        let view = cx.entity().downgrade();
        let menu_s = s.clone();
        h_flex()
            .id(SharedString::from(format!("session-row-{pid}")))
            .group(group)
            .relative()
            .h(px(ROW_H))
            .w_full()
            .flex_none()
            .px(px(10.0))
            .rounded(px(6.0))
            .border_b_1()
            .border_color(th.grid_line_soft)
            .when(is_selected, |d| d.bg(th.selection))
            .when(!is_selected, |d| d.hover(move |st| st.bg(hover)))
            .child(
                h_flex()
                    .w(px(PID_W))
                    .flex_none()
                    .gap(px(6.0))
                    .child(div().size(px(8.0)).rounded_full().bg(th.tone(dot)))
                    .child(div().font_family(mono).text_size(px(12.0)).text_color(th.text).child(pid.to_string())),
            )
            .when(c.show_user, |d| d.child(div().w(px(USER_W)).flex_none().pr(px(10.0)).overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.5)).text_color(th.text).child(user)))
            .when(c.show_db, |d| d.child(div().w(px(DB_W)).flex_none().pr(px(10.0)).overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.5)).text_color(th.muted).child(s.database.clone())))
            .child(div().w(px(DUR_W)).flex_none().pr(px(14.0)).flex().justify_end().font_family(mono).text_size(px(12.0)).text_color(th.muted).child(secs))
            .when(c.show_status, |d| {
                d.child(div().w(px(c.status_w)).flex_none().pr(px(12.0)).overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.5)).text_color(th.tone(status_tone)).child(status_text))
            })
            .child(div().flex_1().min_w_0().pl(px(12.0)).overflow_hidden().whitespace_nowrap().text_ellipsis().font_family(mono).text_size(px(12.0)).text_color(qcolor).child(flat))
            .child(actions)
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                if e.click_count >= 2 {
                    if !open_q.is_empty() {
                        this.act(vec![Act::NewQuery(open_q.clone())], window, cx);
                    }
                    return;
                }
                if let Some(t) = this.activity_tab(id) {
                    t.selected = if t.selected == Some(pid) { None } else { Some(pid) };
                }
                cx.notify();
            }))
            .context_menu(move |menu, _, _| {
                let s = &menu_s;
                let has_query = !s.query.is_empty();
                let v2 = view.clone();
                let cancel = PopupMenuItem::new("Cancel query").disabled(s.state != "active").on_click(move |_, _, cx| {
                    if let Some(v) = v2.upgrade() {
                        v.update(cx, |v, cx| {
                            if let Some(t) = v.activity_tab(id) {
                                t.signal(pid, false);
                            }
                            cx.notify();
                        });
                    }
                });
                menu.item(PopupMenuItem::new("Open query in new tab").disabled(!has_query).on_click(acts_click(view.clone(), vec![Act::NewQuery(s.query.clone())])))
                    .item(PopupMenuItem::new("Copy query").disabled(!has_query).on_click(acts_click(view.clone(), vec![Act::Copy(s.query.clone())])))
                    .item(PopupMenuItem::new("Copy pid").on_click(acts_click(view.clone(), vec![Act::Copy(pid.to_string())])))
                    .separator()
                    .item(cancel)
                    .item(PopupMenuItem::new("Kill session…").on_click(acts_click(view.clone(), vec![Act::Dialog(Dialog::Kill { tab: id, session: s.clone() })])))
            })
    }
}

/// Which columns fit, the status column's width and the selected session.
struct Cols {
    show_user: bool,
    show_db: bool,
    show_status: bool,
    status_w: f32,
    selected: Option<i32>,
}


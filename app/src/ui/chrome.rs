//! The workspace's frame: toolbar, sidebar, tab bar, console, toasts, the empty and
//! failed states, and the keyboard shortcuts.

use crate::db::{Item, ItemKind};
use crate::model::Tag;
use crate::sql::qualified;
use crate::ui::icons::{Icon, MARK};
use crate::ui::state::{reveal_file, Act, Dialog, SideMode, Status, TabKind, TableView};
use crate::ui::theme::{self, Theme};
use crate::ui::widgets::{self, button, icon_button, icon_button_sized, Kind};
use crate::ui::workspace::WorkspaceView;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenuItem};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

actions!(
    workspace,
    [
        RunStatement,
        RunAll,
        Explain,
        ExplainAnalyze,
        Commit,
        Refresh,
        NewQuery,
        CloseTab,
        Databases,
        OpenAnything,
        ToggleConsole,
        ToggleFilters,
        DataView,
        StructureView,
        NextTab,
        Escape,
        GridUp,
        GridDown,
        GridLeft,
        GridRight,
        GridExtendUp,
        GridExtendDown,
        GridSelectAll,
        GridCopy,
        GridEdit,
        GridDelete,
    ]
);

/// The workspace's key bindings. The grid ones only work while a grid has the focus, so
/// typing in a text field keeps its arrows, Return and Backspace.
pub fn bind_keys(cx: &mut App) {
    let m = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    // bound once at start, so these few strings can live for the whole run
    let k = |keys: &str| -> &'static str { Box::leak(keys.replace("cmd", m).into_boxed_str()) };
    let ws = Some("Workspace");
    let grid = Some("Grid");
    cx.bind_keys([
        KeyBinding::new(k("cmd-enter"), RunStatement, ws),
        KeyBinding::new(k("cmd-shift-enter"), RunAll, ws),
        KeyBinding::new(k("cmd-e"), Explain, ws),
        KeyBinding::new(k("cmd-shift-e"), ExplainAnalyze, ws),
        KeyBinding::new(k("cmd-s"), Commit, ws),
        KeyBinding::new(k("cmd-r"), Refresh, ws),
        KeyBinding::new(k("cmd-t"), NewQuery, ws),
        KeyBinding::new(k("cmd-w"), CloseTab, ws),
        KeyBinding::new(k("cmd-k"), Databases, ws),
        KeyBinding::new(k("cmd-p"), OpenAnything, ws),
        KeyBinding::new(k("cmd-shift-c"), ToggleConsole, ws),
        KeyBinding::new(k("cmd-f"), ToggleFilters, ws),
        KeyBinding::new(k("cmd-ctrl-["), DataView, ws),
        KeyBinding::new(k("cmd-ctrl-]"), StructureView, ws),
        KeyBinding::new("ctrl-tab", NextTab, ws),
        KeyBinding::new(k("cmd-alt-right"), NextTab, ws),
        KeyBinding::new("escape", Escape, ws),
        KeyBinding::new("up", GridUp, grid),
        KeyBinding::new("down", GridDown, grid),
        KeyBinding::new("left", GridLeft, grid),
        KeyBinding::new("right", GridRight, grid),
        KeyBinding::new("shift-up", GridExtendUp, grid),
        KeyBinding::new("shift-down", GridExtendDown, grid),
        KeyBinding::new(k("cmd-a"), GridSelectAll, grid),
        KeyBinding::new(k("cmd-c"), GridCopy, grid),
        KeyBinding::new("enter", GridEdit, grid),
        KeyBinding::new("delete", GridDelete, grid),
        KeyBinding::new("backspace", GridDelete, grid),
    ]);
}

/// What the frame keeps between frames.
#[derive(Default)]
pub struct ChromeUi {
    /// Console lines last shown, to scroll to new ones.
    console_len: usize,
    console_scroll: ScrollHandle,
    side_scroll: ScrollHandle,
    tabs_scroll: ScrollHandle,
}

/// The icon and color of a sidebar item.
pub fn item_icon(th: &Theme, kind: ItemKind) -> (Icon, Hsla) {
    match kind {
        ItemKind::Table => (Icon::Table, th.accent),
        ItemKind::View | ItemKind::MatView => (Icon::View, theme::hex(0x3EC1C9)),
        ItemKind::Function => (Icon::Function, th.warning),
        ItemKind::Sequence => (Icon::Sequence, theme::hex(0x8B98A9)),
    }
}

impl WorkspaceView {
    // ------------------------------------------------------------- toolbar

    pub fn render_toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.test_dialog_once();
        let th = theme::get(cx).clone();
        let (show_left, show_right) = self.panels(window);
        let w = &self.ws;
        let busy = w.db.pending > 0 || w.status == Status::Connecting;

        let left = h_flex()
            .gap(px(4.0))
            .child(
                button("tb-back", &th, Kind::Ghost, Some(Icon::Back), "Connections", None, false)
                    .tooltip(|window, cx| Tooltip::new("Close this connection and go back to the list").build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.act(vec![Act::Leave], window, cx))),
            )
            .child(div().w(px(6.0)))
            .child(div().w(px(1.0)).h(px(18.0)).bg(th.grid_line))
            .child(div().w(px(6.0)))
            .child(icon_button("tb-refresh", &th, Icon::Refresh, "Refresh  ⌘R", false).on_click(cx.listener(|this, _, window, cx| {
                let mut acts = vec![Act::RefreshItems];
                if let Some(a) = this.ws.active {
                    let id = this.ws.tabs[a].id;
                    match &mut this.ws.tabs[a].kind {
                        TabKind::Table(_) => acts.push(Act::LoadData(id)),
                        TabKind::Activity(t) => t.refresh(),
                        TabKind::Query(_) => {}
                    }
                }
                this.act(acts, window, cx);
            })))
            .child(icon_button("tb-query", &th, Icon::Code, "New SQL query  ⌘T", false).on_click(cx.listener(|this, _, window, cx| this.act(vec![Act::NewQuery(String::new())], window, cx))))
            .child(icon_button("tb-dbs", &th, Icon::Database, "Switch database  ⌘K", false).on_click(cx.listener(|this, _, window, cx| this.act(vec![Act::Databases], window, cx))))
            .child(icon_button("tb-any", &th, Icon::Search, "Open anything  ⌘P", false).on_click(cx.listener(|this, _, _, cx| {
                this.ws.dialog = Some(Dialog::OpenAnything { filter: String::new() });
                cx.notify();
            })))
            .child(icon_button("tb-activity", &th, Icon::Activity, "Server activity", false).on_click(cx.listener(|this, _, window, cx| this.act(vec![Act::Activity], window, cx))))
            .when(w.db.pending > 0, |d| {
                d.child(icon_button("tb-cancel", &th, Icon::Stop, "Cancel running queries", false).on_click(cx.listener(|this, _, window, cx| this.act(vec![Act::Cancel], window, cx))))
            });

        let toggle = |id: &'static str, icon: Icon, tip: &'static str, on: bool, f: fn(&mut WorkspaceView, &Window)| {
            icon_button(id, &th, icon, tip, on).on_click(cx.listener(move |this, _, window, cx| {
                f(this, window);
                cx.notify();
            }))
        };
        let right = h_flex()
            .gap(px(2.0))
            .child(
                icon_button("tb-theme", &th, if th.dark { Icon::Sun } else { Icon::Moon }, "Switch light / dark", false)
                    .on_click(|_, window, cx| crate::ui::toggle_theme(window, cx)),
            )
            .child(div().w(px(6.0)))
            .child(toggle("tb-left", Icon::PanelLeft, "Sidebar", show_left, |v, window| v.toggle_sidebar(window)))
            .child(toggle("tb-console", Icon::PanelBottom, "Console  ⌘⇧C", w.show_console, |v, _| v.ws.show_console = !v.ws.show_console))
            .child(toggle("tb-right", Icon::PanelRight, "Row details", show_right, |v, window| v.toggle_details(window)));

        // the connection "omnibar" in the middle
        let full = f32::from(window.viewport_size().width);
        // centered in the window where that clears the buttons on both sides; in a narrow
        // window it fills the gap between them and names only what's open
        let narrow = full < 1100.0;
        let bar_w = (full - 730.0).clamp(240.0, 640.0);
        let sep = || div().px(px(7.0)).text_size(px(12.0)).text_color(th.null_text).child("/");
        let seg = |s: String, strong: bool| {
            div().flex_none().text_size(px(if strong { 13.0 } else { 12.5 })).text_color(if strong { th.text } else { th.muted }).child(s)
        };
        let open = w.active.and_then(|a| w.tabs.get(a)).map(|t| match &t.kind {
            TabKind::Table(t) => t.name.clone(),
            TabKind::Query(q) => q.title.clone(),
            TabKind::Activity(_) => "Server activity".into(),
        });
        let mut crumbs = h_flex().flex_1().min_w_0().justify_center().overflow_hidden().whitespace_nowrap().child(seg(w.conn.display_name(), true)).child(sep()).child(seg(w.conn.database_or_default(), false));
        match w.active.and_then(|a| w.tabs.get(a)).map(|t| &t.kind) {
            Some(TabKind::Table(t)) => crumbs = crumbs.child(sep()).child(seg(t.schema.clone(), false)).child(sep()).child(seg(t.name.clone(), true)),
            Some(TabKind::Query(q)) => crumbs = crumbs.child(sep()).child(seg(q.title.clone(), true)),
            Some(TabKind::Activity(_)) => crumbs = crumbs.child(sep()).child(seg("Server activity".into(), true)),
            None if !w.schema.is_empty() => crumbs = crumbs.child(sep()).child(seg(w.schema.clone(), false)),
            None => {}
        }
        if narrow {
            crumbs = div().flex_1().min_w_0().text_center().truncate().text_size(px(13.0)).child(open.unwrap_or_else(|| w.conn.display_name()));
        }
        let right_text = if busy {
            "Working…".to_string()
        } else if w.version.is_empty() {
            "PostgreSQL".to_string()
        } else {
            format!("PG {}", w.version)
        };
        let ring = if th.dark { gpui_kit::white().opacity(0.16) } else { gpui_kit::black().opacity(0.2) };
        let omnibar = h_flex()
            .map(|d| if narrow { d.flex_1().min_w_0().mx(px(12.0)) } else { d.w(px(bar_w)) })
            .h(px(30.0))
            .px(px(12.0))
            .gap(px(8.0))
            .rounded(px(8.0))
            .bg(th.input_bg)
            .border_1()
            .border_color(th.grid_line)
            .child(div().flex_none().size(px(9.0)).rounded_full().bg(theme::rgb3(w.conn.color)).border_1().border_color(ring))
            .when(w.conn.tag != Tag::None, |d| {
                let tc = theme::tag_color(w.conn.tag);
                d.child(widgets::chip(&w.conn.tag.label().to_uppercase(), tc, tc.opacity(0.14), 9.5))
            })
            .child(crumbs)
            .child(
                h_flex()
                    .flex_none()
                    .gap(px(6.0))
                    .child(if busy {
                        Spinner::new().with_size(px(11.0)).color(th.accent).into_any_element()
                    } else {
                        div().size(px(6.0)).rounded_full().bg(th.success).into_any_element()
                    })
                    .child(div().font_family(theme::mono_font()).text_size(px(11.0)).text_color(th.faint).child(right_text)),
            );

        div()
            .relative()
            .h(px(48.0))
            .w_full()
            .flex_none()
            .px(px(12.0))
            .bg(th.toolbar_bg)
            .border_b_1()
            .border_color(th.grid_line_soft)
            .flex()
            .items_center()
            .justify_between()
            .child(left.flex_none())
            .map(|d| {
                if narrow {
                    d.child(omnibar).child(right.flex_none())
                } else {
                    d.child(right).child(div().absolute().inset_0().flex().items_center().justify_center().child(omnibar))
                }
            })
            .into_any_element()
    }

    /// Testing aid: TABLEMUX_TEST_DIALOG opens a dialog once the tables are listed:
    /// "any" (Open anything, "any:text" with that search), "dbs", "confirm" or "preview".
    fn test_dialog_once(&mut self) {
        static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let Ok(v) = std::env::var("TABLEMUX_TEST_DIALOG") else { return };
        if self.ws.status != Status::Ready || self.ws.items.is_empty() || DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let (kind, text) = v.split_once(':').unwrap_or((v.as_str(), ""));
        // "console" shows the console and "toast" a toast with Show in Finder, instead of a dialog
        if kind == "console" {
            self.ws.show_console = true;
            return;
        }
        if kind == "toast" {
            self.ws.toast("Exported 10 rows to ~/Downloads/customers.csv", false);
            if let Some(t) = &mut self.ws.toast {
                t.2 += std::time::Duration::from_secs(60);
            }
            self.ws.toast_file = Some(std::path::PathBuf::from("/tmp/customers.csv"));
            return;
        }
        let d = match kind {
            "any" => Dialog::OpenAnything { filter: text.to_string() },
            "dbs" => {
                self.ws.db.send(crate::db::Req::Databases);
                Dialog::Databases { list: None, filter: text.to_string() }
            }
            "confirm" => Dialog::Confirm {
                title: "Drop orders?".into(),
                message: "It will be removed from the database. This can't be undone.".into(),
                statements: vec!["DROP TABLE \"public\".\"orders\"".into()],
                drop_item: None,
                tab: 0,
            },
            _ => Dialog::Preview { sql: "UPDATE \"public\".\"customers\" SET \"city\" = 'Paris' WHERE \"id\" = 1;\nDELETE FROM \"public\".\"customers\" WHERE \"id\" = 7;".into() },
        };
        self.ws.dialog = Some(d);
    }

    // ------------------------------------------------------------- sidebar

    pub fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let mode = self.ws.side_mode;
        let content: AnyElement = if mode == SideMode::History { self.render_history(window, cx) } else { self.render_items(window, cx) };
        let seg = widgets::segmented("side-mode", &th, mode, &[(SideMode::Items, "Items"), (SideMode::History, "History")], Some(240.0), {
            let view = cx.entity().downgrade();
            move |m, _, cx| {
                if let Some(v) = view.upgrade() {
                    v.update(cx, |v, cx| {
                        v.ws.side_mode = m;
                        cx.notify();
                    });
                }
            }
        });
        v_flex()
            .w(px(crate::ui::workspace::SIDEBAR_W))
            .h_full()
            .flex_none()
            .bg(th.sidebar_bg)
            .border_r_1()
            .border_color(th.grid_line_soft)
            .px(px(10.0))
            .pt(px(12.0))
            .child(div().flex_1().min_h_0().child(content))
            .child(h_flex().flex_none().py(px(8.0)).justify_center().child(seg))
            .into_any_element()
    }

    fn render_items(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let search = self.fields.input("side-search", window, cx, |s| s.placeholder("Filter items"), |this, ev, text, _, cx| {
            if ev == crate::ui::fields::FieldEvent::Changed {
                this.ws.search = text;
                cx.notify();
            }
        });
        let w = &self.ws;
        let schema = if w.schema.is_empty() { "schema".to_string() } else { w.schema.clone() };
        let schemas = w.schemas.clone();
        let view = cx.entity().downgrade();
        let schema_button = Button::new("schema")
            .ghost()
            .w_full()
            .h(px(30.0))
            .px(px(10.0))
            .rounded(px(7.0))
            .bg(th.elevated)
            .border_1()
            .border_color(th.grid_line)
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .child(div().text_size(px(13.0)).text_color(th.text).child(schema))
                    .child(Icon::ChevronDown.kit().size(px(14.0)).text_color(th.muted)),
            )
            .dropdown_menu(move |mut menu, _, _| {
                for s in &schemas {
                    let view = view.clone();
                    let s2 = s.clone();
                    menu = menu.item(PopupMenuItem::new(s.clone()).on_click(move |_, window, cx| {
                        if let Some(v) = view.upgrade() {
                            v.update(cx, |v, cx| v.act(vec![Act::Schema(s2.clone())], window, cx));
                        }
                    }));
                }
                menu.max_h(px(360.0))
            });

        let mut list = v_flex().w_full().gap(px(1.0));
        if let Some(e) = &w.items_error {
            list = list.child(widgets::error_box(&th, e));
        }
        if w.items_loading && w.items.is_empty() {
            list = list.child(div().h(px(90.0)).child(widgets::loading(&th, "Loading tables…", 18.0)));
        }
        let needle = w.search.to_lowercase();
        let active_item = w.active.and_then(|a| match &w.tabs[a].kind {
            TabKind::Table(t) => Some((t.schema.clone(), t.name.clone())),
            _ => None,
        });
        for kind in [ItemKind::Table, ItemKind::View, ItemKind::MatView, ItemKind::Function, ItemKind::Sequence] {
            let items: Vec<Item> = w.items.iter().filter(|i| i.kind == kind && (needle.is_empty() || i.name.to_lowercase().contains(&needle))).cloned().collect();
            if items.is_empty() {
                continue;
            }
            let section = kind.section();
            let collapsed = w.collapsed.contains(section);
            let (faint, muted) = (th.faint, th.muted);
            list = list.child(
                h_flex()
                    .id(SharedString::from(format!("sec-{section}")))
                    .group("sec")
                    .h(px(26.0))
                    .w_full()
                    .flex_none()
                    .cursor_pointer()
                    .child(div().w(px(18.0)).flex().justify_center().text_color(th.faint).child((if collapsed { Icon::ChevronRight } else { Icon::ChevronDown }).kit().size(px(11.0))))
                    .child(div().flex_1().text_size(px(10.5)).text_color(faint).hover(move |s| s.text_color(muted)).child(section.to_uppercase()))
                    .child(div().pr(px(6.0)).font_family(theme::mono_font()).text_size(px(10.5)).text_color(th.faint).child(items.len().to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.ws.collapsed.remove(section) {
                            this.ws.collapsed.insert(section);
                        }
                        cx.notify();
                    })),
            );
            if collapsed {
                list = list.child(div().h(px(4.0)));
                continue;
            }
            for (i, item) in items.into_iter().enumerate() {
                let selected = active_item.as_ref().is_some_and(|(s, n)| *s == item.schema && *n == item.name);
                list = list.child(self.item_row(&th, kind, i, item, selected, cx));
            }
            list = list.child(div().h(px(10.0)));
        }
        if !w.items_loading && w.items.is_empty() && w.items_error.is_none() {
            list = list.child(div().text_color(th.faint).child("This schema is empty"));
        }

        v_flex()
            .size_full()
            .child(
                h_flex()
                    .flex_none()
                    .gap(px(6.0))
                    .child(div().w(px(16.0)).flex().justify_center().text_color(th.faint).child(Icon::Database.kit().size(px(13.0))))
                    .child(div().flex_1().child(schema_button)),
            )
            .child(div().h(px(6.0)))
            .child(div().flex_none().child(widgets::search_input(&th, &search)))
            .child(div().h(px(8.0)))
            .child(div().id("side-list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.chrome.side_scroll).child(list))
            .into_any_element()
    }

    fn item_row(&self, th: &Theme, kind: ItemKind, i: usize, item: Item, selected: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let (icon, ic) = item_icon(th, kind);
        let ic = if selected { th.accent } else { ic.opacity(0.86) };
        let (text, hover) = (th.text, th.hover);
        let fg = if selected { th.text } else { th.muted };
        let id = SharedString::from(format!("item-{}-{i}", kind.section()));
        let open = item.clone();
        let middle = item.clone();
        let menu_item = item.clone();
        let view = cx.entity().downgrade();
        h_flex()
            .id(id)
            .h(px(28.0))
            .w_full()
            .flex_none()
            .rounded(px(7.0))
            .pl(px(9.0))
            .pr(px(8.0))
            .gap(px(9.0))
            .cursor_pointer()
            .when(selected, |d| d.bg(th.accent_soft))
            .when(!selected, |d| d.hover(move |s| s.bg(hover).text_color(text)))
            .text_color(fg)
            .child(div().flex_none().text_color(ic).child(icon.kit().size(px(14.0))))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(div().text_size(px(13.0)).child(item.name.clone()))
                    .when(kind == ItemKind::Function, |d| d.child(div().text_size(px(11.5)).text_color(th.faint).child(format!("({})", item.args)))),
            )
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                let new_tab = e.click_count >= 2 || if cfg!(target_os = "macos") { e.modifiers.platform } else { e.modifiers.control };
                this.act(vec![Act::OpenItem { item: open.clone(), new_tab, view: TableView::Data }], window, cx);
            }))
            .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| {
                this.act(vec![Act::OpenItem { item: middle.clone(), new_tab: true, view: TableView::Data }], window, cx);
            }))
            .context_menu(move |menu, _, _| {
                let item = menu_item.clone();
                let view = view.clone();
                let act = |acts: Vec<Act>| acts_click(view.clone(), acts);
                let mut menu = menu.min_w(px(200.0));
                if kind == ItemKind::Function {
                    menu = menu.item(PopupMenuItem::new("Open definition").on_click(act(vec![Act::OpenItem { item: item.clone(), new_tab: true, view: TableView::Data }])));
                } else {
                    menu = menu.item(PopupMenuItem::new("Open in new tab").on_click(act(vec![Act::OpenItem { item: item.clone(), new_tab: true, view: TableView::Data }])));
                    if kind != ItemKind::Sequence {
                        menu = menu.item(PopupMenuItem::new("Open structure").on_click(act(vec![Act::OpenItem { item: item.clone(), new_tab: true, view: TableView::Structure }])));
                    }
                }
                menu = menu.item(PopupMenuItem::new("Copy name").on_click(act(vec![Act::Copy(item.name.clone())])));
                if kind == ItemKind::Table || kind == ItemKind::View {
                    let q = format!("SELECT * FROM {} LIMIT 100;", qualified(&item.schema, &item.name));
                    menu = menu.item(PopupMenuItem::new("New query with SELECT").on_click(act(vec![Act::NewQuery(q)])));
                }
                menu = menu.separator();
                let what = qualified(&item.schema, &item.name);
                if kind == ItemKind::Table {
                    let d = Dialog::Confirm {
                        title: format!("Truncate {}?", item.name),
                        message: "Every row in this table will be deleted. This can't be undone.".into(),
                        statements: vec![format!("TRUNCATE TABLE {what}")],
                        drop_item: None,
                        tab: 0,
                    };
                    menu = menu.item(PopupMenuItem::new("Truncate…").danger().on_click(dialog_click(view.clone(), d)));
                }
                let drop_sql = match kind {
                    ItemKind::Table => format!("DROP TABLE {what}"),
                    ItemKind::View => format!("DROP VIEW {what}"),
                    ItemKind::MatView => format!("DROP MATERIALIZED VIEW {what}"),
                    ItemKind::Sequence => format!("DROP SEQUENCE {what}"),
                    ItemKind::Function => format!("DROP FUNCTION {what}({})", item.args),
                };
                let d = Dialog::Confirm {
                    title: format!("Drop {}?", item.name),
                    message: "It will be removed from the database. This can't be undone.".into(),
                    statements: vec![drop_sql],
                    drop_item: Some((item.schema.clone(), item.name.clone())),
                    tab: 0,
                };
                menu.item(PopupMenuItem::new("Drop…").danger().on_click(dialog_click(view.clone(), d)))
            })
    }

    // ------------------------------------------------------------- tab bar

    pub fn render_tab_bar(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        if self.ws.tabs.is_empty() {
            return Empty.into_any_element();
        }
        let mut row = h_flex().h_full().items_end().gap(px(2.0)).pl(px(8.0));
        for (i, tab) in self.ws.tabs.iter().enumerate() {
            let active = self.ws.active == Some(i);
            let dirty = matches!(&tab.kind, TabKind::Table(t) if t.change_count() > 0);
            let icon = match tab.kind {
                TabKind::Table(_) => Icon::Table,
                TabKind::Query(_) => Icon::Code,
                TabKind::Activity(_) => Icon::Activity,
            };
            let group: SharedString = format!("tab-{i}").into();
            let close_group: SharedString = format!("tab-close-{i}").into();
            let hover = th.hover;
            // the close button: always on the active tab, on hover elsewhere; a dot for unsaved changes
            let x_opacity = if active && !dirty { 1.0 } else { 0.0 };
            let close = div()
                .id(("tab-close", i))
                .group(close_group.clone())
                .relative()
                .flex_none()
                .size(px(18.0))
                .rounded(px(5.0))
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(hover))
                .when(dirty, |d| d.child(div().absolute().size(px(7.0)).rounded_full().bg(th.warning).group_hover(close_group.clone(), |s| s.opacity(0.0))))
                .child(
                    div()
                        .text_color(th.faint)
                        .opacity(x_opacity)
                        .hover(|s| s.text_color(th.text))
                        .when(dirty, |d| d.group_hover(close_group.clone(), |s| s.opacity(1.0)))
                        .when(!dirty, |d| d.group_hover(group.clone(), |s| s.opacity(1.0)))
                        .child(Icon::Close.kit().size(px(11.0))),
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.act(vec![Act::CloseTab(i)], window, cx);
                }));
            let mut t = h_flex()
                .id(("tab", i))
                .group(group.clone())
                .relative()
                .h(px(32.0))
                .min_w(px(120.0))
                .max_w(px(240.0))
                .pl(px(11.0))
                .pr(px(6.0))
                .gap(px(8.0))
                .flex_none()
                .child(div().flex_none().text_color(if active { th.accent } else { th.faint }).child(icon.kit().size(px(14.0))))
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.5)).text_color(if active { th.text } else { th.muted }).child(tab.title()))
                .child(close)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                    this.ws.active = Some(i);
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.act(vec![Act::CloseTab(i)], window, cx)));
            if active {
                t = t
                    .bg(th.window_bg)
                    .rounded_t(px(9.0))
                    .border_t_1()
                    .border_l_1()
                    .border_r_1()
                    .border_color(th.grid_line_soft)
                    .mb(px(-1.0))
                    .child(div().absolute().top_0().left(px(10.0)).right(px(10.0)).h(px(2.0)).bg(th.accent));
            } else {
                t = t.mb(px(2.0)).rounded(px(7.0)).hover(move |s| s.bg(hover));
            }
            row = row.child(t);
        }
        row = row.child(
            div()
                .h_full()
                .flex()
                .items_center()
                .pl(px(4.0))
                .child(icon_button_sized("tab-new", &th, Icon::Plus, "New SQL query  ⌘T", false, 26.0, 14.0).on_click(cx.listener(|this, _, window, cx| this.act(vec![Act::NewQuery(String::new())], window, cx)))),
        );
        div()
            .id("tab-bar")
            .h(px(38.0))
            .w_full()
            .flex_none()
            .bg(th.toolbar_bg)
            .border_b_1()
            .border_color(th.grid_line_soft)
            .overflow_x_scroll()
            .track_scroll(&self.chrome.tabs_scroll)
            .child(row)
            .into_any_element()
    }

    // ------------------------------------------------------------- console

    pub fn render_console(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let n = self.ws.log.len();
        if n != self.chrome.console_len {
            self.chrome.console_len = n;
            self.chrome.console_scroll.scroll_to_bottom();
        }
        let mut lines = v_flex().w_full().gap(px(2.0));
        for l in &self.ws.log {
            lines = lines.child(
                h_flex()
                    .items_start()
                    .gap(px(8.0))
                    .child(div().flex_none().mt(px(5.0)).size(px(6.0)).rounded_full().bg(if l.ok { th.success } else { th.error }))
                    .child(div().flex_none().w(px(58.0)).text_right().font_family(theme::mono_font()).text_size(px(11.0)).text_color(th.faint).child(format!("{} ms", l.ms)))
                    .child(div().flex_1().min_w_0().font_family(theme::mono_font()).text_size(px(11.5)).text_color(if l.ok { th.sql.text } else { th.error }).child(l.sql.clone())),
            );
        }
        v_flex()
            .h(px(190.0))
            .w_full()
            .flex_none()
            .bg(th.sidebar_bg)
            .border_t_1()
            .border_color(th.grid_line)
            .px(px(14.0))
            .py(px(10.0))
            .gap(px(4.0))
            .child(
                h_flex()
                    .gap(px(8.0))
                    .child(widgets::section_label(&th, "Console"))
                    .child(div().text_size(px(11.0)).text_color(th.faint).child(format!("{n} statements")))
                    .child(div().flex_1())
                    .child(button("console-clear", &th, Kind::Ghost, None, "Clear", None, false).on_click(cx.listener(|this, _, _, cx| {
                        this.ws.log.clear();
                        cx.notify();
                    }))),
            )
            .child(div().id("console-lines").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.chrome.console_scroll).child(lines))
            .into_any_element()
    }

    // ------------------------------------------------------------- toast

    pub fn render_toast(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let th = theme::get(cx).clone();
        let (msg, err, _) = self.ws.toast.as_ref()?;
        let color = if *err { th.error } else { th.success };
        let file = self.ws.toast_file.clone();
        let card = h_flex()
            .max_w(px(588.0))
            .gap(px(8.0))
            .px(px(14.0))
            .py(px(10.0))
            .rounded(px(10.0))
            .bg(th.elevated)
            .border_1()
            .border_color(if *err { th.error.opacity(0.47) } else { th.grid_line })
            .shadow(vec![BoxShadow { color: gpui_kit::black().opacity(if th.dark { 0.55 } else { 0.18 }), offset: point(px(0.0), px(8.0)), blur_radius: px(28.0), spread_radius: px(0.0), inset: false }])
            .child(div().flex_none().size(px(18.0)).rounded_full().bg(color.opacity(0.16)).flex().items_center().justify_center().text_color(color).child((if *err { Icon::Close } else { Icon::Check }).kit().size(px(10.0))))
            .child(div().text_size(px(12.5)).text_color(th.text).child(msg.clone()))
            .when_some(file, |d, path| {
                d.child(div().w(px(6.0))).child(
                    button("toast-reveal", &th, Kind::Secondary, None, if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in folder" }, None, false).on_click(cx.listener(move |this, _, _, cx| {
                        reveal_file(&path);
                        this.ws.toast = None;
                        this.ws.toast_file = None;
                        cx.notify();
                    })),
                )
            });
        Some(div().absolute().left_0().right_0().bottom(px(60.0)).flex().justify_center().child(card).into_any_element())
    }

    // ------------------------------------------------------------- empty, connecting, failed

    pub fn render_empty_workspace(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        match &self.ws.status {
            Status::Connecting => return widgets::loading(&th, &format!("Connecting to {}…", self.ws.conn.display_name()), 26.0).into_any_element(),
            Status::Failed(e) => return self.render_failed(&th, e.clone(), cx),
            Status::Ready => {}
        }
        let keys = [("⌘ P", "Open anything"), ("⌘ ↩", "Run statement"), ("⌘ S", "Commit changes"), ("⌘ F", "Filter rows"), ("⌘ K", "Switch database")];
        let cap = if cfg!(target_os = "macos") { 52.0 } else { 84.0 };
        let mut list = v_flex().gap(px(2.0)).items_start();
        for (k, d) in keys {
            list = list.child(
                h_flex()
                    .gap(px(8.0))
                    .child(div().w(px(cap)).h(px(22.0)).rounded(px(6.0)).bg(th.header_bg).border_1().border_color(th.grid_line).flex().items_center().justify_center().text_size(px(12.0)).text_color(th.muted).child(theme::keys(k)))
                    .child(div().w(px(198.0)).text_size(px(12.5)).text_color(th.muted).child(d)),
            );
        }
        v_flex()
            .size_full()
            .items_center()
            .child(div().h(relative(0.2)))
            .child(svg().path(MARK).size(px(52.0)).text_color(th.faint))
            .child(div().h(px(18.0)))
            .child(div().text_size(px(19.0)).font_weight(FontWeight::BOLD).text_color(th.text).child("Pick a table to start"))
            .child(div().h(px(6.0)))
            .child(div().text_color(th.muted).child("Choose something on the left, or write a query."))
            .child(div().h(px(18.0)))
            .child(button("empty-query", &th, Kind::Primary, Some(Icon::Code), "New SQL query", Some("⌘T"), false).on_click(cx.listener(|this, _, window, cx| this.act(vec![Act::NewQuery(String::new())], window, cx))))
            .child(div().h(px(30.0)))
            .child(list)
            .into_any_element()
    }

    fn render_failed(&mut self, th: &Theme, e: String, cx: &mut Context<Self>) -> AnyElement {
        let db = self.ws.conn.database.clone();
        v_flex()
            .size_full()
            .items_center()
            .child(div().h(relative(0.2)))
            .child(
                v_flex()
                    .w(px(540.0))
                    .items_center()
                    .child(div().size(px(64.0)).rounded_full().bg(th.error_soft).flex().items_center().justify_center().text_color(th.error).child(Icon::Database.kit().size(px(26.0))))
                    .child(div().h(px(16.0)))
                    .child(div().text_size(px(20.0)).font_weight(FontWeight::BOLD).text_color(th.text).child("Couldn't connect"))
                    .child(div().h(px(6.0)))
                    .child(div().text_color(th.muted).child(format!("{} could not be reached.", self.ws.conn.display_name())))
                    .child(div().h(px(14.0)))
                    .child(widgets::error_box(th, &e))
                    .child(div().h(px(18.0)))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .child(button("failed-back", th, Kind::Secondary, Some(Icon::Back), "Back to connections", None, false).on_click(cx.listener(|this, _, window, cx| this.act(vec![Act::Leave], window, cx))))
                            .child(button("failed-retry", th, Kind::Primary, Some(Icon::Refresh), "Try again", None, false).on_click(cx.listener(move |this, _, window, cx| this.act(vec![Act::UseDatabase(db.clone())], window, cx)))),
                    ),
            )
            .into_any_element()
    }

    // ------------------------------------------------------------- shortcuts

    /// Keyboard shortcuts of the workspace.
    pub fn wire_shortcuts(&mut self, root: Stateful<Div>, _window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &RunStatement, window, cx| {
            if let Some(id) = this.active_query() {
                this.run_query(id, false, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &RunAll, window, cx| {
            if let Some(id) = this.active_query() {
                this.run_query(id, true, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &Explain, window, cx| {
            if let Some(id) = this.active_query() {
                this.explain_query(id, false, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ExplainAnalyze, window, cx| {
            if let Some(id) = this.active_query() {
                this.explain_query(id, true, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &Commit, window, cx| {
            if let Some(id) = this.active_id() {
                this.act(vec![Act::Commit(id)], window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &Refresh, window, cx| {
            let id = this.active_id();
            let act = match this.ws.active.map(|a| &this.ws.tabs[a].kind) {
                Some(TabKind::Table(t)) => {
                    let id = id.unwrap();
                    if t.view == TableView::Data { Act::LoadData(id) } else { Act::LoadStructure(id) }
                }
                _ => Act::RefreshItems,
            };
            this.act(vec![act], window, cx);
        }))
        .on_action(cx.listener(|this, _: &NewQuery, window, cx| this.act(vec![Act::NewQuery(String::new())], window, cx)))
        .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
            if let Some(a) = this.ws.active {
                this.act(vec![Act::CloseTab(a)], window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &Databases, window, cx| this.act(vec![Act::Databases], window, cx)))
        .on_action(cx.listener(|this, _: &OpenAnything, _, cx| {
            this.ws.dialog = Some(Dialog::OpenAnything { filter: String::new() });
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &ToggleConsole, _, cx| {
            this.ws.show_console = !this.ws.show_console;
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &ToggleFilters, _, cx| {
            if let Some(id) = this.active_id() {
                this.toggle_filters(id);
            }
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &DataView, window, cx| this.switch_view(TableView::Data, window, cx)))
        .on_action(cx.listener(|this, _: &StructureView, window, cx| this.switch_view(TableView::Structure, window, cx)))
        .on_action(cx.listener(|this, _: &NextTab, _, cx| {
            if let Some(a) = this.ws.active {
                this.ws.active = Some((a + 1) % this.ws.tabs.len());
            }
            cx.notify();
        }))
        // Esc closes a dialog first, then throws away an edit in place; only without either
        // does it shrink a row selection. (This binding takes the key before `table_key`.)
        .on_action(cx.listener(|this, _: &Escape, window, cx| {
            if this.ws.dialog.is_some() {
                this.ws.dialog = None;
            } else if this.grid_edit.is_some() {
                this.finish_grid_edit(None, window, cx);
            } else if let Some(id) = this.active_id() {
                if let Some(g) = this.grid_state(id) {
                    g.collapse();
                }
            }
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &GridUp, window, cx| this.grid_key("up", false, window, cx)))
        .on_action(cx.listener(|this, _: &GridDown, window, cx| this.grid_key("down", false, window, cx)))
        .on_action(cx.listener(|this, _: &GridLeft, window, cx| this.grid_key("left", false, window, cx)))
        .on_action(cx.listener(|this, _: &GridRight, window, cx| this.grid_key("right", false, window, cx)))
        .on_action(cx.listener(|this, _: &GridExtendUp, window, cx| this.grid_key("up", true, window, cx)))
        .on_action(cx.listener(|this, _: &GridExtendDown, window, cx| this.grid_key("down", true, window, cx)))
        .on_action(cx.listener(|this, _: &GridSelectAll, window, cx| this.grid_key("select-all", false, window, cx)))
        .on_action(cx.listener(|this, _: &GridCopy, window, cx| this.grid_key("copy", false, window, cx)))
        .on_action(cx.listener(|this, _: &GridEdit, window, cx| this.grid_key("edit", false, window, cx)))
        .on_action(cx.listener(|this, _: &GridDelete, window, cx| this.grid_key("delete", false, window, cx)))
    }

    /// The query tab on screen.
    fn active_query(&self) -> Option<u64> {
        let t = self.ws.active.and_then(|a| self.ws.tabs.get(a))?;
        matches!(t.kind, TabKind::Query(_)).then_some(t.id)
    }

    fn switch_view(&mut self, v: TableView, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self.ws.active else { return };
        let id = self.ws.tabs[a].id;
        let mut acts = Vec::new();
        if let TabKind::Table(t) = &mut self.ws.tabs[a].kind {
            t.view = v;
            if v == TableView::Structure && t.structure.is_none() {
                acts.push(Act::LoadStructure(id));
            }
        }
        self.act(acts, window, cx);
        cx.notify();
    }

    /// A key for the grid on screen (it has the focus): moving, selecting, copying,
    /// editing and deleting rows, as in the egui version.
    pub fn grid_key(&mut self, key: &str, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        use crate::ui::grid::Cell;
        use crate::ui::state::{cell_text, result_rows_tsv};
        let Some(a) = self.ws.active else { return };
        let mut acts = Vec::new();
        match &mut self.ws.tabs[a].kind {
            TabKind::Table(t) if t.view == TableView::Data => {
                let n = t.row_count();
                let nc = t.result.columns.len();
                match key {
                    "select-all" => t.grid.select_all(n),
                    "copy" => {
                        if t.grid.multi() {
                            acts.push(Act::Copy(t.rows_tsv(&t.grid.selected_rows(n))));
                        } else if let (Some(r), Some(c)) = (t.grid.row, t.grid.col) {
                            acts.push(Act::Copy(cell_text(&t.cell(r, c).0)));
                        }
                    }
                    "edit" => {
                        if let (Some(r), Some(c)) = (t.grid.row, t.grid.col) {
                            if t.kind.editable() && r < n && t.grid.editing.is_none() {
                                let txt = match t.cell(r, c).0 {
                                    Cell::Text(s) => s,
                                    _ => String::new(),
                                };
                                t.grid.start_edit(r, c, txt);
                            }
                        }
                    }
                    "delete" => {
                        let rows = t.grid.selected_rows(n);
                        if t.kind.editable() && !rows.is_empty() {
                            t.toggle_delete_rows(&rows);
                        }
                    }
                    k => {
                        t.grid.nav(k, shift, n, nc);
                    }
                }
            }
            TabKind::Query(q) => {
                let Some(res) = q.results.get(q.active_result) else { return };
                let n = res.rows.len();
                match key {
                    "select-all" => q.grid.select_all(n),
                    "copy" => {
                        if q.grid.multi() {
                            acts.push(Act::Copy(result_rows_tsv(res, &q.grid.selected_rows(n))));
                        } else if let (Some(r), Some(c)) = (q.grid.row, q.grid.col) {
                            let v = res.rows.get(r).and_then(|row| row.get(c)).cloned().flatten();
                            acts.push(Act::Copy(v.unwrap_or_else(|| "NULL".into())));
                        }
                    }
                    "edit" | "delete" => {}
                    k => {
                        let nc = res.columns.len();
                        q.grid.nav(k, shift, n, nc);
                    }
                }
            }
            _ => return,
        }
        if let Some(id) = self.active_id() {
            self.on_grid_selection(id, cx);
        }
        self.act(acts, window, cx);
        cx.notify();
    }
}

/// A menu item's click that runs `acts` (once: a menu closes when clicked).
pub fn acts_click(view: WeakEntity<WorkspaceView>, acts: Vec<Act>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let acts = std::cell::RefCell::new(Some(acts));
    move |_, window, cx| {
        let Some(acts) = acts.borrow_mut().take() else { return };
        if let Some(v) = view.upgrade() {
            v.update(cx, |v, cx| v.act(acts, window, cx));
        }
    }
}

/// A menu item's click that opens `d`.
fn dialog_click(view: WeakEntity<WorkspaceView>, d: Dialog) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    acts_click(view, vec![Act::Dialog(d)])
}

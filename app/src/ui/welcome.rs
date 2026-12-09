//! The connection list shown at start: the saved servers, the update banner, and the
//! modals opened from here (the connection form, the URL import, the password prompt
//! and the delete confirmation, which live in `conn_form.rs`).

use crate::model::{Connection, Tag};
use crate::ui::icons::Icon;
use crate::ui::logo::{logo, Logo};
use crate::ui::state::{ConnForm, TestState, Welcome};
use crate::ui::theme::{self, Theme};
use crate::ui::widgets::{button, chip, error_box, icon_button, icon_button_sized, search_input, Kind};
use crate::ui::TableMux;
use crate::update::{self, State};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{h_flex, v_flex, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::Duration;

/// What the start screen keeps between frames, apart from `Welcome`.
pub struct WelcomeUi {
    /// Focus for the list, so ↑/↓ and Return work on it.
    pub focus: Option<FocusHandle>,
    /// The open dropdown or menu, by key ("tag", "pwmode", "sshkey", "conn-3", …), and
    /// where a right-click menu opened.
    pub open_menu: Option<(SharedString, Option<Point<Pixels>>)>,
    /// True while a timer redraws for the updater or a connection test.
    pub ticking: bool,
    /// The form's startup SQL editor, made when it's shown.
    pub startup: Option<(Entity<gpui_kit::component::input::TextareaState>, Subscription)>,
}

impl Default for WelcomeUi {
    fn default() -> Self {
        WelcomeUi { focus: None, open_menu: None, ticking: false, startup: None }
    }
}

/// Opens the form for a new connection.
pub fn open_new_form(w: &mut Welcome) {
    let conn = Connection::default();
    w.form = Some(ConnForm { limit_text: String::new(), conn, is_new: true, test: TestState::Idle, show_bootstrap: false, secrets_read: true });
}

/// The form's text for "Rows per page" (empty means the default).
pub fn limit_text(c: &Connection) -> String {
    if c.limit_rows == 0 { String::new() } else { c.limit_rows.to_string() }
}

#[derive(Clone, Copy)]
pub enum ConnMenu {
    Connect,
    Edit,
    Duplicate,
    Delete,
}

/// The "Pg" square in a connection's color.
pub fn badge(th: &Theme, color: [u8; 3], size: f32) -> Div {
    div()
        .flex_none()
        .size(px(size))
        .rounded(px(10.0))
        .bg(theme::rgb3(color))
        .border_1()
        .border_color(if th.dark { gpui_kit::white().opacity(0.086) } else { gpui_kit::black().opacity(0.086) })
        .flex()
        .items_center()
        .justify_center()
        .font_family(theme::mono_font())
        .text_size(px(size * 0.36))
        .text_color(theme::text_on(color))
        .child("Pg")
}

impl TableMux {
    /// Something on the start screen has a modal open (keys then go to the modal).
    pub(crate) fn welcome_modal_open(&self) -> bool {
        let w = &self.welcome;
        w.form.is_some() || w.url.is_some() || w.ask_password.is_some() || w.confirm_delete.is_some()
    }

    pub fn render_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let focus = self.welcome_ui.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        // the list takes the keys while nothing else has them
        if window.focused(cx).is_none() && !self.welcome_modal_open() {
            focus.focus(window, cx);
        }
        self.ensure_ticker(window, cx);
        self.test_welcome(window, cx);

        let n = self.store.connections.len();
        let servers = if n == 1 { "1 saved PostgreSQL server".to_string() } else { format!("{n} saved PostgreSQL servers") };
        let busy = self.updater.busy();
        let header = h_flex()
            .w_full()
            .items_center()
            .child(
                v_flex()
                    .gap(px(18.0))
                    .child(logo(Logo::Wordmark, 30.0, th.text))
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .text_size(px(12.0))
                            .text_color(th.faint)
                            .child(format!("{servers}  ·  Version {}  ·", update::current_version()))
                            .child(
                                div()
                                    .id("check-updates")
                                    .text_color(th.accent)
                                    .when(busy, |d| d.opacity(0.5))
                                    .when(!busy, |d| {
                                        d.cursor_pointer().hover(|s| s.underline()).on_click(cx.listener(|this, _, window, cx| {
                                            let w = this.waker.clone();
                                            this.updater.check(&w, true);
                                            this.ensure_ticker(window, cx);
                                            cx.notify();
                                        }))
                                    })
                                    .child("Check for updates"),
                            ),
                    ),
            )
            .child(div().flex_1())
            .child(
                h_flex()
                    .gap(px(8.0))
                    .child(icon_button("theme", &th, if th.dark { Icon::Sun } else { Icon::Moon }, "Switch light / dark", false).on_click(|_, window, cx| crate::ui::toggle_theme(window, cx)))
                    .child(button("import-url", &th, Kind::Secondary, Some(Icon::Link), "Import from URL", None, false).on_click(cx.listener(|this, _, _, cx| {
                        this.fields.forget("url.");
                        this.welcome.url = Some((String::new(), None));
                        cx.notify();
                    })))
                    .child(button("new-conn", &th, Kind::Primary, Some(Icon::Plus), "New Connection", Some("⌘N"), false).on_click(cx.listener(|this, _, _, cx| {
                        this.open_form_new(cx);
                    }))),
            );

        let mut page = v_flex().size_full().pl(px(48.0)).pr(px(48.0)).pt(px(32.0)).pb(px(24.0)).child(header).child(div().h(px(32.0)).flex_none());
        if let Some(banner) = self.render_update_banner(&th, cx) {
            page = page.child(banner).child(div().h(px(14.0)).flex_none());
        }
        if n > 0 {
            let search = self.fields.input(
                "welcome.search",
                window,
                cx,
                |s| s.placeholder("Search connections"),
                |this, ev, text, _, cx| {
                    if ev == crate::ui::fields::FieldEvent::Changed {
                        this.welcome.search = text;
                        cx.notify();
                    }
                },
            );
            page = page
                .child(
                    h_flex()
                        .gap(px(16.0))
                        .child(div().w(px(356.0)).flex_none().child(search_input(&th, &search).with_size(gpui_kit::component::Size::Medium).bg(th.input_bg)))
                        .child(div().text_size(px(12.0)).text_color(th.faint).child("Double-click a server or press Return to connect")),
                )
                .child(div().h(px(26.0)).flex_none());
        }
        if let Some(e) = self.welcome.error.clone() {
            page = page
                .child(error_box(&th, &e))
                .child(
                    div().pt(px(6.0)).child(
                        button("dismiss-error", &th, Kind::Ghost, None, "Dismiss", None, false).on_click(cx.listener(|this, _, _, cx| {
                            this.welcome.error = None;
                            cx.notify();
                        })),
                    ),
                )
                .child(div().h(px(10.0)).flex_none());
        }

        let needle = self.welcome.search.to_lowercase();
        let shown: Vec<usize> = (0..n)
            .filter(|&i| {
                let c = &self.store.connections[i];
                needle.is_empty()
                    || c.display_name().to_lowercase().contains(&needle)
                    || c.host.to_lowercase().contains(&needle)
                    || (c.ssh.enabled && c.ssh.host.to_lowercase().contains(&needle))
                    || c.database.to_lowercase().contains(&needle)
            })
            .collect();
        if n == 0 {
            page = page.child(
                v_flex()
                    .w_full()
                    .items_center()
                    .pt(px(90.0))
                    .child(div().size(px(72.0)).rounded_full().bg(th.accent_soft).flex().items_center().justify_center().child(Icon::Database.kit().size(px(30.0)).text_color(th.accent)))
                    .child(div().h(px(18.0)))
                    .child(div().text_size(px(18.0)).font_weight(FontWeight::SEMIBOLD).text_color(th.text).child("No connections yet"))
                    .child(div().h(px(6.0)))
                    .child(div().text_color(th.muted).child("Add your first PostgreSQL server to start exploring."))
                    .child(div().h(px(18.0)))
                    .child(button("new-conn-empty", &th, Kind::Primary, Some(Icon::Plus), "New Connection", None, false).on_click(cx.listener(|this, _, _, cx| this.open_form_new(cx)))),
            );
        } else if shown.is_empty() {
            page = page.child(div().w_full().pt(px(40.0)).flex().justify_center().text_color(th.muted).child("Nothing matches your search"));
        }
        let mut list = v_flex().id("conn-list").w_full().flex_1().min_h_0().overflow_y_scroll().gap(px(10.0));
        for &i in &shown {
            list = list.child(self.render_conn_row(i, &th, window, cx));
        }
        page = page.child(list);

        div()
            .id("welcome")
            .key_context("Welcome")
            .track_focus(&focus)
            .size_full()
            .relative()
            .bg(th.window_bg)
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" && this.close_top_modal(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| this.welcome_key(e, window, cx)))
            .child(page)
            .children(self.render_welcome_modals(window, cx))
            .into_any_element()
    }

    /// Testing aid: TABLEMUX_TEST_WELCOME opens something on the start screen once:
    /// "url" (with a bad address), "password", "delete", "menu" (the first row's ⋯ menu),
    /// "tag" (the form's tag list) or "error".
    fn test_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let Ok(v) = std::env::var("TABLEMUX_TEST_WELCOME") else { return };
        if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let first = self.store.connections.first().cloned();
        match v.as_str() {
            "url" => {
                self.welcome.url = Some(("mysql://nope".into(), Some("The address should start with postgres:// or postgresql://".into())));
                let _ = self.fields.input("url.text", window, cx, |s| s.default_value("mysql://nope"), |_, _, _, _, _| {});
            }
            "password" => self.welcome.ask_password = first.map(|c| (c, String::new())),
            "delete" => self.welcome.confirm_delete = first.map(|_| 0),
            "menu" => {
                self.welcome.selected = Some(0);
                self.welcome_ui.open_menu = Some(("conn-0".into(), None));
            }
            "tag" => {
                open_new_form(&mut self.welcome);
                self.welcome_ui.open_menu = Some(("tag".into(), None));
            }
            "error" => self.welcome.error = Some("Couldn't save the connection list: permission denied".into()),
            _ => {}
        }
    }

    /// ↑/↓ pick a server, Return connects to it, ⌘N opens a new form.
    fn welcome_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.welcome_modal_open() {
            return;
        }
        let k = &e.keystroke;
        let cmd = if cfg!(target_os = "macos") { k.modifiers.platform } else { k.modifiers.control };
        if cmd && k.key == "n" {
            self.open_form_new(cx);
            cx.stop_propagation();
            return;
        }
        let list_focused = self.welcome_ui.focus.as_ref().is_some_and(|f| f.is_focused(window));
        if !list_focused || k.modifiers.modified() {
            return;
        }
        let n = self.store.connections.len();
        match k.key.as_str() {
            "down" if n > 0 => self.welcome.selected = Some(self.welcome.selected.map(|s| (s + 1).min(n - 1)).unwrap_or(0)),
            "up" if n > 0 => self.welcome.selected = Some(self.welcome.selected.map(|s| s.saturating_sub(1)).unwrap_or(0)),
            "enter" => {
                if let Some(c) = self.welcome.selected.and_then(|s| self.store.connections.get(s)).cloned() {
                    self.connect(c, window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Closes the modal on top; false when none was open.
    fn close_top_modal(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        let w = &mut self.welcome;
        if self.welcome_ui.open_menu.take().is_some() {
        } else if w.confirm_delete.take().is_some() {
        } else if w.ask_password.take().is_some() {
            self.fields.forget("pw.");
        } else if w.url.take().is_some() {
            self.fields.forget("url.");
        } else if w.form.take().is_some() {
            self.close_form_fields();
        } else {
            return false;
        }
        cx.notify();
        true
    }

    pub(crate) fn open_form_new(&mut self, cx: &mut Context<Self>) {
        self.close_form_fields();
        open_new_form(&mut self.welcome);
        cx.notify();
    }

    fn open_form_edit(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(mut c) = self.store.connections.get(i).cloned() else { return };
        self.close_form_fields();
        let read = c.fill_secrets();
        self.welcome.form = Some(ConnForm {
            limit_text: limit_text(&c),
            conn: c,
            is_new: false,
            test: read.clone().err().map(TestState::Failed).unwrap_or(TestState::Idle),
            show_bootstrap: false,
            secrets_read: read.is_ok(),
        });
        cx.notify();
    }

    fn conn_menu_pick(&mut self, i: usize, m: ConnMenu, window: &mut Window, cx: &mut Context<Self>) {
        self.welcome_ui.open_menu = None;
        match m {
            ConnMenu::Connect => {
                if let Some(c) = self.store.connections.get(i).cloned() {
                    self.connect(c, window, cx);
                }
            }
            ConnMenu::Edit => self.open_form_edit(i, cx),
            ConnMenu::Duplicate => {
                if let Err(e) = self.store.duplicate(i) {
                    self.welcome.error = Some(e);
                }
            }
            ConnMenu::Delete => self.welcome.confirm_delete = Some(i),
        }
        cx.notify();
    }

    fn render_conn_row(&mut self, i: usize, th: &Theme, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = &self.store.connections[i];
        let selected = self.welcome.selected == Some(i);
        let menu_key: SharedString = format!("conn-{i}").into();
        let ctx_key: SharedString = format!("conn-ctx-{i}").into();
        let menu_open = self.welcome_ui.open_menu.as_ref().is_some_and(|(k, _)| *k == menu_key || *k == ctx_key);
        let group: SharedString = format!("conn-row-{i}").into();
        let subtitle = format!(
            "{}@{}:{}  ·  {}",
            if c.user.is_empty() { "postgres" } else { &c.user },
            c.host,
            c.port,
            c.database_or_default()
        ) + &if c.ssh.enabled { format!("  ·  via {}", c.ssh.host.trim()) } else { String::new() };

        let name_line = h_flex()
            .gap(px(10.0))
            .min_w_0()
            .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(14.5)).text_color(th.text).child(c.display_name()))
            .when(c.tag != Tag::None, |d| {
                let tc = theme::tag_color(c.tag);
                d.child(chip(&c.tag.label().to_uppercase(), tc, tc.opacity(0.133), 9.5))
            });
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(1.0))
            .child(name_line)
            .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().font_family(theme::mono_font()).text_size(px(11.5)).text_color(th.muted).child(subtitle));

        // Connect turns blue while the row is hovered or picked
        let accent = th.accent;
        let on_accent = th.on_accent;
        let connect = button(("connect", i), th, if selected || menu_open { Kind::Primary } else { Kind::Secondary }, None, "Connect", None, false)
            .group_hover(group.clone(), move |s| s.bg(accent).text_color(on_accent).border_color(gpui_kit::transparent_black()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| this.conn_menu_pick(i, ConnMenu::Connect, window, cx)));
        let mk = menu_key.clone();
        let more = div()
            .relative()
            .child(
                icon_button_sized(("conn-more", i), th, Icon::More, "More actions", menu_open, 30.0, 15.0)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let open = this.welcome_ui.open_menu.as_ref().is_some_and(|(k, _)| *k == mk);
                        this.welcome_ui.open_menu = if open { None } else { Some((mk.clone(), None)) };
                        cx.notify();
                    })),
            )
            .when(self.welcome_ui.open_menu.as_ref().is_some_and(|(k, _)| *k == menu_key), |d| d.child(self.conn_menu_popup(i, th, None, cx)));

        let hover_bg = th.hover;
        let ck = ctx_key.clone();
        let mut row = h_flex()
            .id(("conn-row", i))
            .group(group)
            .flex_none()
            .w_full()
            .h(px(66.0))
            .pl(px(14.0))
            .pr(px(12.0))
            .gap(px(14.0))
            .rounded(px(12.0))
            .when(selected, |d| d.bg(th.accent_soft).border_1().border_color(th.accent.opacity(0.43)))
            .when(!selected && menu_open, |d| d.bg(hover_bg))
            .when(!selected, |d| d.hover(move |s| s.bg(hover_bg)))
            .child(badge(th, c.color, 40.0))
            .child(text)
            .child(h_flex().flex_none().gap(px(6.0)).ml(px(20.0)).child(connect).child(more))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                if let Some(f) = &this.welcome_ui.focus {
                    f.focus(window, cx);
                }
                this.welcome.selected = Some(i);
                if e.click_count >= 2 {
                    this.conn_menu_pick(i, ConnMenu::Connect, window, cx);
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                this.welcome.selected = Some(i);
                this.welcome_ui.open_menu = Some((ck.clone(), Some(e.position)));
                cx.notify();
            }));
        if let Some((k, Some(pos))) = &self.welcome_ui.open_menu {
            if *k == ctx_key {
                row = row.child(self.conn_menu_popup(i, th, Some(*pos), cx));
            }
        }
        row.into_any_element()
    }

    /// The actions for one saved connection (right-click menu and the "⋯" button).
    fn conn_menu_popup(&self, i: usize, th: &Theme, at: Option<Point<Pixels>>, cx: &mut Context<Self>) -> AnyElement {
        let item = |id: &str, label: &str, danger: bool, m: ConnMenu, cx: &mut Context<Self>| {
            menu_item(SharedString::from(format!("{id}-{i}")), th, label, danger, false).on_click(cx.listener(move |this, _, window, cx| this.conn_menu_pick(i, m, window, cx)))
        };
        let card = menu_card(th, 170.0)
            .child(item("m-connect", "Connect", false, ConnMenu::Connect, cx))
            .child(item("m-edit", "Edit…", false, ConnMenu::Edit, cx))
            .child(item("m-dup", "Duplicate", false, ConnMenu::Duplicate, cx))
            .child(div().h(px(1.0)).my(px(4.0)).bg(th.grid_line))
            .child(item("m-delete", "Delete…", true, ConnMenu::Delete, cx))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.welcome_ui.open_menu = None;
                cx.notify();
            }));
        match at {
            Some(pos) => deferred(anchored().position(pos).snap_to_window_with_margin(px(8.0)).child(card)).with_priority(1).into_any_element(),
            None => deferred(anchored().anchor(Anchor::TopRight).offset(point(px(30.0), px(34.0))).snap_to_window_with_margin(px(8.0)).child(card)).with_priority(1).into_any_element(),
        }
    }

    /// What the updater is doing, above the connection list. Nothing while idle.
    fn render_update_banner(&mut self, th: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let up = &self.updater;
        let current = update::current_version();
        let (title, detail, failed) = match &up.state {
            State::Idle | State::Checking { manual: false } => return None,
            State::Checking { manual: true } => ("Checking for updates…".to_string(), String::new(), false),
            State::UpToDate => (format!("TableMux {current} is up to date"), String::new(), false),
            State::Available(r) if update::CAN_INSTALL => (format!("TableMux {} is available", r.version), format!("You have {current}. Installing takes a few seconds and restarts TableMux."), false),
            State::Available(r) => (format!("TableMux {} is available", r.version), format!("You have {current}. Download it and replace your copy of TableMux."), false),
            State::Downloading { release, .. } => (format!("Downloading TableMux {}…", release.version), String::new(), false),
            State::Verifying(r) => (format!("Installing TableMux {}…", r.version), "Checking the developer signature".into(), false),
            State::Installed(_) => ("Restarting…".to_string(), String::new(), false),
            State::Failed { message, .. } => ("The update didn't work".to_string(), message.clone(), true),
        };
        let edge = if failed { th.error } else { th.accent };
        let mut text = v_flex().flex_1().min_w(px(260.0)).gap(px(2.0)).child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(th.text).child(title));
        if !detail.is_empty() {
            text = text.child(div().text_size(px(12.0)).text_color(th.muted).child(detail));
        }
        if let State::Downloading { release, done } = &up.state {
            let got = done.load(std::sync::atomic::Ordering::Relaxed);
            let frac = if release.zip_size > 0 { (got as f32 / release.zip_size as f32).min(1.0) } else { 0.0 };
            text = text.child(div().pt(px(4.0)).w(px(260.0)).child(Progress::new("update-progress").value(frac * 100.0).color(th.accent)));
        }

        let page = match &up.state {
            State::Available(r) => Some(r.page.clone()),
            State::Failed { release: Some(r), .. } => Some(r.page.clone()),
            _ => None,
        }
        // without the installer, Download already opens the release page
        .filter(|_| update::CAN_INSTALL || !matches!(up.state, State::Available(_)))
        .filter(|p| !p.is_empty());
        let mut actions = h_flex().flex_none().gap(px(8.0));
        if matches!(up.state, State::UpToDate | State::Available(_) | State::Failed { .. }) {
            let auto = up.auto;
            actions = actions.child(
                Checkbox::new("update-auto")
                    .checked(auto)
                    .label("Check every day")
                    .text_size(px(12.0))
                    .text_color(th.muted)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        this.updater.set_auto(*on);
                        cx.notify();
                    })),
            );
        }
        if let Some(p) = page {
            let label = if failed { "Download from GitHub" } else { "What's new" };
            actions = actions.child(button("update-page", th, Kind::Ghost, None, label, None, false).on_click(move |_, _, cx| cx.open_url(&p)));
        }
        match &up.state {
            State::Available(_) if update::CAN_INSTALL => {
                actions = actions.child(button("update-install", th, Kind::Primary, None, "Install and restart", None, false).on_click(cx.listener(|this, _, window, cx| {
                    let w = this.waker.clone();
                    this.updater.install(&w);
                    this.ensure_ticker(window, cx);
                    cx.notify();
                })));
            }
            State::Available(r) => {
                let page = r.page.clone();
                actions = actions.child(button("update-download", th, Kind::Primary, None, "Download", None, false).on_click(move |_, _, cx| cx.open_url(&page)));
            }
            State::UpToDate | State::Failed { .. } => {
                if matches!(up.state, State::Failed { release: Some(_), .. }) {
                    actions = actions.child(button("update-retry", th, Kind::Secondary, None, "Try again", None, false).on_click(cx.listener(|this, _, window, cx| {
                        let w = this.waker.clone();
                        this.updater.install(&w);
                        this.ensure_ticker(window, cx);
                        cx.notify();
                    })));
                }
                actions = actions.child(icon_button("update-dismiss", th, Icon::Close, "Dismiss", false).on_click(cx.listener(|this, _, _, cx| {
                    this.updater.state = State::Idle;
                    cx.notify();
                })));
            }
            _ => {}
        }

        Some(
            h_flex()
                .w_full()
                .flex_none()
                .gap(px(12.0))
                .pl(px(16.0))
                .pr(px(14.0))
                .py(px(12.0))
                .rounded(px(12.0))
                .bg(edge.opacity(0.086))
                .border_1()
                .border_color(edge.opacity(0.43))
                .child(
                    div()
                        .flex_none()
                        .size(px(30.0))
                        .rounded_full()
                        .bg(edge.opacity(0.157))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child((if failed { Icon::Close } else { Icon::Refresh }).kit().size(px(14.0)).text_color(edge)),
                )
                .child(text)
                .child(actions)
                .into_any_element(),
        )
    }

    /// Redraws every 150 ms while the updater works or a connection test runs.
    pub(crate) fn ensure_ticker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let testing = matches!(self.welcome.form.as_ref().map(|f| &f.test), Some(TestState::Running(_)));
        if self.welcome_ui.ticking || !(self.updater.busy() || testing) {
            return;
        }
        self.welcome_ui.ticking = true;
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let more = this
                .update(cx, |this, cx| {
                    this.poll_updater(cx);
                    this.poll_form_test();
                    let testing = matches!(this.welcome.form.as_ref().map(|f| &f.test), Some(TestState::Running(_)));
                    let more = this.updater.busy() || testing;
                    if !more {
                        this.welcome_ui.ticking = false;
                    }
                    cx.notify();
                    more
                })
                .unwrap_or(false);
            if !more {
                break;
            }
        })
        .detach();
    }

    /// Takes in the result of the form's connection test.
    fn poll_form_test(&mut self) {
        let Some(form) = &mut self.welcome.form else { return };
        if let TestState::Running(rx) = &form.test {
            if let Ok(r) = rx.try_recv() {
                form.test = match r {
                    Ok(v) => TestState::Ok(format!("Connected — PostgreSQL {v}")),
                    Err(e) => TestState::Failed(e),
                };
            }
        }
    }
}

/// A floating menu's card.
pub fn menu_card(th: &Theme, min_w: f32) -> Div {
    v_flex()
        .min_w(px(min_w))
        .p(px(6.0))
        .rounded(px(8.0))
        .bg(th.elevated)
        .border_1()
        .border_color(th.grid_line)
        .shadow(vec![BoxShadow {
            color: gpui_kit::black().opacity(if th.dark { 0.47 } else { 0.14 }),
            offset: point(px(0.0), px(8.0)),
            blur_radius: px(24.0),
            spread_radius: px(0.0),
            inset: false,
        }])
        .occlude()
}

/// One entry of a floating menu.
pub fn menu_item(id: impl Into<ElementId>, th: &Theme, label: &str, danger: bool, checked: bool) -> Stateful<Div> {
    let hover = th.accent_soft;
    h_flex()
        .id(id)
        .h(px(28.0))
        .px(px(8.0))
        .rounded(px(5.0))
        .text_size(px(13.0))
        .whitespace_nowrap()
        .text_color(if danger { th.error } else { th.text })
        .when(checked, |d| d.bg(th.hover))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(label.to_string())
}

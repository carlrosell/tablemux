//! The modals of the start screen: the connection form (with its SSH part), the URL
//! import, the password prompt and the delete confirmation.

use crate::model::{Connection, PasswordMode, SslMode, Tag};
use crate::ui::fields::FieldEvent;
use crate::ui::icons::Icon;
use crate::ui::state::{saved_where, ConnForm, TestState};
use crate::ui::theme::{self, Theme};
use crate::ui::welcome::{badge, menu_card, menu_item};
use crate::ui::widgets::{button, section_label, segmented, Kind};
use crate::ui::TableMux;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{h_flex, v_flex, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

/// Width of the labels column of the form.
const LABEL_W: f32 = 118.0;
/// Width of the form's fields.
const FIELD_W: f32 = 400.0;

/// A dimmed backdrop with a card in the middle, `width` points wide inside its padding.
fn modal(th: &Theme, id: &str, width: f32, body: impl IntoElement) -> Stateful<Div> {
    div()
        .id(SharedString::from(id.to_string()))
        .absolute()
        .inset_0()
        .bg(gpui_kit::black().opacity(if th.dark { 0.59 } else { 0.27 }))
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .child(
            div()
                .w(px(width + 48.0))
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
                .child(body),
        )
}

fn modal_title(th: &Theme, title: &str, subtitle: &str) -> Div {
    v_flex()
        .gap(px(2.0))
        .pb(px(14.0))
        .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).text_color(th.text).child(title.to_string()))
        .when(!subtitle.is_empty(), |d| d.child(div().text_size(px(12.5)).text_color(th.muted).child(subtitle.to_string())))
}

/// A row of the form: a label on the left, right-aligned, then the controls.
fn form_row(th: &Theme, label: &str, controls: impl IntoElement) -> Div {
    h_flex()
        .min_h(px(30.0))
        .child(div().w(px(LABEL_W)).flex_none().pr(px(12.0)).flex().justify_end().text_size(px(12.5)).text_color(th.muted).child(label.to_string()))
        .child(h_flex().gap(px(8.0)).child(controls))
}

/// A note under a row of the form, lined up with the fields.
fn form_note(th: &Theme, text: &str) -> Div {
    div().pl(px(LABEL_W)).text_size(px(12.0)).text_color(th.muted).child(text.to_string())
}

fn input_box(th: &Theme, input: &Entity<InputState>, width: f32) -> Div {
    div().w(px(width)).flex_none().child(Input::new(input).bg(th.input_bg))
}

/// The button of a dropdown: the chosen value and a chevron.
fn select_button(id: impl Into<ElementId>, th: &Theme, label: &str, color: Hsla, width: f32, open: bool) -> Stateful<Div> {
    let hover = th.hover_on(th.input_bg);
    h_flex()
        .id(id)
        .w(px(width))
        .h(px(30.0))
        .flex_none()
        .px(px(10.0))
        .rounded(px(6.0))
        .bg(th.input_bg)
        .border_1()
        .border_color(if open { th.accent } else { th.grid_line })
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.0)).text_color(color).child(label.to_string()))
        .child(Icon::ChevronDown.kit().size(px(14.0)).text_color(th.muted))
}

type Pick = Rc<dyn Fn(&mut TableMux, usize)>;

impl TableMux {
    /// The modals open over the start screen.
    pub fn render_welcome_modals(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let th = theme::get(cx).clone();
        let mut out = Vec::new();
        if self.welcome.form.is_some() {
            out.push(self.render_form(&th, window, cx));
        }
        if self.welcome.url.is_some() {
            out.push(self.render_url_import(&th, window, cx));
        }
        if self.welcome.ask_password.is_some() {
            out.push(self.render_password_prompt(&th, window, cx));
        }
        if let Some(i) = self.welcome.confirm_delete {
            out.push(self.render_confirm_delete(i, &th, cx));
        }
        out
    }

    /// Forgets the form's fields, so the next form starts from its connection.
    pub(crate) fn close_form_fields(&mut self) {
        self.fields.forget("form.");
        self.welcome_ui.startup = None;
        self.welcome_ui.open_menu = None;
    }

    /// A field of the form: `set` copies its text into the form.
    #[allow(clippy::too_many_arguments)]
    fn form_field(
        &mut self,
        key: &str,
        value: String,
        placeholder: &str,
        masked: bool,
        set: fn(&mut ConnForm, &str),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let ph = placeholder.to_string();
        self.fields.input(
            key,
            window,
            cx,
            move |s| s.default_value(value).placeholder(ph).masked(masked),
            move |this, ev, text, window, cx| match ev {
                FieldEvent::Changed => {
                    if let Some(f) = &mut this.welcome.form {
                        set(f, &text);
                    }
                    cx.notify();
                }
                FieldEvent::Enter => this.finish_form(true, window, cx),
                _ => {}
            },
        )
    }

    /// A dropdown of the form, `key` naming it; `options` are (label, color, chosen).
    #[allow(clippy::too_many_arguments)]
    fn form_select(&self, key: &'static str, th: &Theme, width: f32, label: &str, color: Hsla, options: Vec<(String, Hsla, bool)>, pick: Pick, cx: &mut Context<Self>) -> AnyElement {
        let open = self.welcome_ui.open_menu.as_ref().is_some_and(|(k, _)| k == key);
        let mut wrap = div().relative().flex_none().child(select_button(key, th, label, color, width, open).on_click(cx.listener(move |this, _, _, cx| {
            let open = this.welcome_ui.open_menu.as_ref().is_some_and(|(k, _)| k == key);
            this.welcome_ui.open_menu = if open { None } else { Some((key.into(), None)) };
            cx.notify();
        })));
        if open {
            let mut card = menu_card(th, width).max_h(px(280.0)).on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.welcome_ui.open_menu = None;
                cx.notify();
            }));
            for (i, (label, color, chosen)) in options.into_iter().enumerate() {
                let pick = pick.clone();
                card = card.child(menu_item((key, i), th, &label, false, chosen).text_color(color).on_click(cx.listener(move |this, _, _, cx| {
                    pick(this, i);
                    this.welcome_ui.open_menu = None;
                    cx.notify();
                })));
            }
            wrap = wrap.child(deferred(anchored().snap_to_window_with_margin(px(8.0)).child(div().mt(px(34.0)).child(card))).with_priority(1));
        }
        wrap.into_any_element()
    }

    fn render_form(&mut self, th: &Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(form) = &self.welcome.form else { return Empty.into_any_element() };
        let c = form.conn.clone();
        let is_new = form.is_new;
        let show_bootstrap = form.show_bootstrap;
        let limit_text = form.limit_text.clone();
        let status = match &form.test {
            TestState::Idle => None,
            TestState::Running(_) => Some((th.muted, "Testing connection…".to_string(), true)),
            TestState::Ok(m) => Some((th.success, m.clone(), false)),
            TestState::Failed(e) => Some((th.error, e.clone(), false)),
        };

        // a new form starts with its first field focused, so typing goes into it
        let fresh = self.fields.get("form.name").is_none();
        let name = self.form_field("form.name", c.name.clone(), "My database", false, |f, t| f.conn.name = t.to_string(), window, cx);
        if fresh {
            self.fields.focus("form.name", window, cx);
        }
        let host = self.form_field("form.host", c.host.clone(), "127.0.0.1", false, |f, t| f.conn.host = t.to_string(), window, cx);
        let port = self.form_field("form.port", c.port.to_string(), "5432", false, |f, t| f.conn.port = t.trim().parse().unwrap_or(if t.trim().is_empty() { 5432 } else { f.conn.port }), window, cx);
        let user = self.form_field("form.user", c.user.clone(), "postgres", false, |f, t| f.conn.user = t.to_string(), window, cx);
        let password = self.form_field("form.password", c.password.clone(), "Password", true, |f, t| f.conn.password = t.to_string(), window, cx);
        let database = self.form_field("form.database", c.database.clone(), "postgres", false, |f, t| f.conn.database = t.to_string(), window, cx);
        let limit = self.form_field(
            "form.limit",
            limit_text,
            &crate::model::DEFAULT_ROW_LIMIT.to_string(),
            false,
            |f, t| {
                f.limit_text = t.to_string();
                f.conn.limit_rows = t.trim().parse().unwrap_or(0);
            },
            window,
            cx,
        );

        // ---- general
        let mut dots = h_flex().gap(px(8.0));
        for (i, col) in theme::STATUS_COLORS.into_iter().enumerate() {
            let chosen = c.color == col;
            let ring = th.accent;
            dots = dots.child(
                div()
                    .id(("color", i))
                    .size(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .when(chosen, |d| d.border_2().border_color(ring))
                    .child(div().size(px(17.0)).rounded_full().bg(theme::rgb3(col)).border_1().border_color(if th.dark { gpui_kit::white().opacity(0.12) } else { gpui_kit::black().opacity(0.12) }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(f) = &mut this.welcome.form {
                            f.conn.color = col;
                        }
                        cx.notify();
                    })),
            );
        }
        let tag_options = Tag::ALL.iter().map(|t| (t.label().to_string(), theme::tag_color(*t), *t == c.tag)).collect();
        let tag = self.form_select(
            "tag",
            th,
            120.0,
            c.tag.label(),
            theme::tag_color(c.tag),
            tag_options,
            Rc::new(|this, i| {
                if let Some(f) = &mut this.welcome.form {
                    f.conn.tag = Tag::ALL[i];
                }
            }),
            cx,
        );
        let modes = [PasswordMode::Store, PasswordMode::AskEveryTime, PasswordMode::NoPassword];
        let mode_options = modes.iter().map(|m| (m.label().to_string(), th.text, *m == c.password_mode)).collect();
        let pwmode = self.form_select(
            "pwmode",
            th,
            150.0,
            c.password_mode.label(),
            th.text,
            mode_options,
            Rc::new(move |this, i| {
                if let Some(f) = &mut this.welcome.form {
                    f.conn.password_mode = modes[i];
                }
            }),
            cx,
        );

        let mut fields = v_flex()
            .gap(px(10.0))
            .child(section_label(th, "General"))
            .child(form_row(th, "Name", input_box(th, &name, FIELD_W)))
            .child(form_row(th, "Color", h_flex().gap(px(10.0)).child(dots).child(tag)))
            .child(div().h(px(2.0)))
            .child(section_label(th, "Server"))
            .child(form_row(th, "Host / Socket", h_flex().gap(px(8.0)).child(input_box(th, &host, FIELD_W - 98.0)).child(input_box(th, &port, 90.0))))
            .child(form_row(th, "User", input_box(th, &user, FIELD_W)))
            .child(form_row(
                th,
                "Password",
                h_flex()
                    .gap(px(8.0))
                    .child(div().w(px(FIELD_W - 160.0)).flex_none().child(Input::new(&password).bg(th.input_bg).disabled(c.password_mode != PasswordMode::Store)))
                    .child(pwmode),
            ))
            .child(form_row(th, "Database", input_box(th, &database, FIELD_W)));
        if c.ssh.enabled {
            fields = fields.child(div().h(px(2.0))).children(self.render_ssh_fields(th, &c, window, cx));
        }

        // ---- options
        let ssl = segmented(
            "ssl",
            th,
            c.ssl_mode,
            &[(SslMode::Disable, "Off"), (SslMode::Prefer, "Preferred"), (SslMode::Require, "Required"), (SslMode::VerifyCa, "Verify CA"), (SslMode::VerifyFull, "Verify full")],
            None,
            {
                let this = cx.entity().downgrade();
                move |m, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(f) = &mut this.welcome.form {
                            f.conn.ssl_mode = m;
                        }
                        cx.notify();
                    });
                }
            },
        );
        fields = fields.child(div().h(px(2.0))).child(section_label(th, "Options")).child(form_row(th, "SSL", ssl));
        if c.ssl_mode.verifies() {
            let ph = if cfg!(target_os = "macos") { "The Mac's trusted certificates" } else { "The system's trusted certificates" };
            let cert = self.form_field("form.cert", c.ssl_root_cert.clone(), ph, false, |f, t| f.conn.ssl_root_cert = t.to_string(), window, cx);
            fields = fields.child(form_row(th, "Root certificate", input_box(th, &cert, FIELD_W))).child(form_note(
                th,
                if c.ssl_mode == SslMode::VerifyFull {
                    "Checks the certificate is signed by this CA and lists the host name."
                } else {
                    "Checks the certificate is signed by this CA. A path like ~/certs/ca.pem."
                },
            ));
        }
        let system = c.show_system_schemas;
        fields = fields
            .child(form_row(
                th,
                "Rows per page",
                h_flex().gap(px(16.0)).child(input_box(th, &limit, 90.0)).child(
                    Checkbox::new("system-schemas").checked(system).label("Show system schemas").text_color(th.muted).on_click(cx.listener(|this, on: &bool, _, cx| {
                        if let Some(f) = &mut this.welcome.form {
                            f.conn.show_system_schemas = *on;
                        }
                        cx.notify();
                    })),
                ),
            ))
            .child(form_row(
                th,
                "Startup SQL",
                div()
                    .id("startup-toggle")
                    .text_color(th.accent)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .child(if show_bootstrap { "Hide" } else { "Add commands to run after connecting…" })
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(f) = &mut this.welcome.form {
                            f.show_bootstrap = !f.show_bootstrap;
                        }
                        cx.notify();
                    })),
            ));
        if show_bootstrap {
            let startup = self.startup_editor(&c.startup_commands, window, cx);
            fields = fields.child(div().pl(px(LABEL_W)).child(div().w(px(FIELD_W)).child(Textarea::new(&startup).bg(th.input_bg))));
        }

        let max_h = (f32::from(window.viewport_size().height) - 230.0).max(160.0);
        let header = h_flex()
            .gap(px(14.0))
            .pb(px(18.0))
            .child(badge(th, c.color, 40.0))
            .child(
                v_flex()
                    .gap(px(2.0))
                    .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).text_color(th.text).child(if is_new { "New PostgreSQL connection" } else { "Edit connection" }))
                    .child(div().text_size(px(12.0)).text_color(th.muted).child(saved_where())),
            );

        let status_box = status.map(|(color, text, spin)| {
            h_flex()
                .w_full()
                .mt(px(10.0))
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(color.opacity(0.086))
                .border_1()
                .border_color(color.opacity(0.27))
                .child(if spin {
                    Spinner::new().with_size(px(14.0)).color(color).into_any_element()
                } else {
                    div().flex_none().size(px(8.0)).rounded_full().bg(color).into_any_element()
                })
                .child(div().flex_1().min_w_0().text_size(px(12.5)).text_color(color).child(text))
        });

        let ssh_on = c.ssh.enabled;
        let ssh_button = if ssh_on {
            button("ssh-toggle", th, Kind::Ghost, Some(Icon::Close), "Remove SSH", None, false)
        } else {
            button("ssh-toggle", th, Kind::Ghost, Some(Icon::Key), "Over SSH", None, false).tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new("Connect through an SSH server, using your ~/.ssh setup").build(window, cx)
            })
        }
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(f) = &mut this.welcome.form {
                f.conn.ssh.enabled = !ssh_on;
            }
            cx.notify();
        }));
        let footer = h_flex()
            .w_full()
            .pt(px(18.0))
            .gap(px(8.0))
            .child(ssh_button)
            .child(div().flex_1())
            .child(button("form-cancel", th, Kind::Ghost, None, "Cancel", None, false).on_click(cx.listener(|this, _, _, cx| {
                this.welcome.form = None;
                this.close_form_fields();
                cx.notify();
            })))
            .child(button("form-test", th, Kind::Secondary, Some(Icon::Check), "Test", None, false).on_click(cx.listener(|this, _, window, cx| this.test_form(window, cx))))
            .child(button("form-save", th, Kind::Secondary, None, "Save", None, false).on_click(cx.listener(|this, _, window, cx| this.finish_form(false, window, cx))))
            .child(button("form-connect", th, Kind::Primary, None, "Connect", Some("↩"), false).on_click(cx.listener(|this, _, window, cx| this.finish_form(true, window, cx))));

        let body = v_flex()
            .child(header)
            .child(div().id("form-scroll").max_h(px(max_h)).overflow_y_scroll().child(fields))
            .children(status_box)
            .child(footer);
        modal(th, "conn-form", 560.0, body).into_any_element()
    }

    /// The SSH tunnel part of the connection form.
    fn render_ssh_fields(&mut self, th: &Theme, c: &Connection, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = &c.ssh;
        let host = self.form_field("form.ssh.host", s.host.clone(), "bastion.example.com or a ~/.ssh/config name", false, |f, t| f.conn.ssh.host = t.to_string(), window, cx);
        let port = self.form_field(
            "form.ssh.port",
            if s.port == 0 { String::new() } else { s.port.to_string() },
            "22",
            false,
            |f, t| f.conn.ssh.port = t.trim().parse().unwrap_or(if t.trim().is_empty() { 0 } else { f.conn.ssh.port }),
            window,
            cx,
        );
        let me = std::env::var("USER").unwrap_or_default();
        let user = self.form_field("form.ssh.user", s.user.clone(), &me, false, |f, t| f.conn.ssh.user = t.to_string(), window, cx);
        let key = self.form_field("form.ssh.key", s.key_file.clone(), "SSH agent and default keys", false, |f, t| f.conn.ssh.key_file = t.to_string(), window, cx);
        let password = self.form_field("form.ssh.password", s.password.clone(), "Password or key passphrase (optional)", true, |f, t| f.conn.ssh.password = t.to_string(), window, cx);

        // "Choose…": the agent, or a key found in ~/.ssh
        let keys = crate::tunnel::find_keys();
        let mut options = vec![("Agent and default keys".to_string(), th.text, s.key_file.is_empty())];
        options.extend(keys.iter().map(|k| (k.clone(), th.text, *k == s.key_file)));
        let keys = Rc::new(keys);
        let choose = self.form_select(
            "sshkey",
            th,
            150.0,
            "Choose…",
            th.text,
            options,
            Rc::new(move |this, i| {
                let v = if i == 0 { String::new() } else { keys[i - 1].clone() };
                if let Some(f) = &mut this.welcome.form {
                    f.conn.ssh.key_file = v.clone();
                }
                // the field shows the choice
                this.pending_key_file = Some(v);
            }),
            cx,
        );
        if let Some(v) = self.pending_key_file.take() {
            self.fields.set("form.ssh.key", &v, window, cx);
        }

        vec![
            section_label(th, "SSH tunnel").into_any_element(),
            form_row(th, "SSH host", h_flex().gap(px(8.0)).child(input_box(th, &host, FIELD_W - 98.0)).child(input_box(th, &port, 90.0))).into_any_element(),
            form_row(th, "SSH user", input_box(th, &user, FIELD_W)).into_any_element(),
            form_row(th, "Key", h_flex().gap(px(8.0)).child(input_box(th, &key, FIELD_W - 160.0)).child(choose)).into_any_element(),
            form_row(th, "SSH password", input_box(th, &password, FIELD_W)).into_any_element(),
            form_note(th, "Host and port under Server are as seen from the SSH server.").into_any_element(),
        ]
    }

    /// The startup SQL editor, made the first time it's shown.
    fn startup_editor(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> Entity<TextareaState> {
        if let Some((e, _)) = &self.welcome_ui.startup {
            return e.clone();
        }
        let text = text.to_string();
        let font = theme::mono_font();
        let e = cx.new(|cx| TextareaState::new(window, cx).rows(3).default_value(text).placeholder("SET search_path TO public;"));
        let _ = font;
        let sub = cx.subscribe_in(&e, window, |this, e, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                let v = e.read(cx).value().to_string();
                if let Some(f) = &mut this.welcome.form {
                    f.conn.startup_commands = v;
                }
                cx.notify();
            }
        });
        self.welcome_ui.startup = Some((e.clone(), sub));
        e
    }

    /// Tests the form's connection on a background thread.
    fn test_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &mut self.welcome.form else { return };
        let (tx, rx) = std::sync::mpsc::channel();
        let c = form.conn.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::db::test(&c));
        });
        form.test = TestState::Running(rx);
        self.ensure_ticker(window, cx);
        cx.notify();
    }

    /// Saves the form's connection, and connects when `connect`.
    pub(crate) fn finish_form(&mut self, connect: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &mut self.welcome.form else { return };
        let c = form.conn.clone();
        if let Err(e) = self.store.upsert(c.clone(), form.secrets_read) {
            // keep the form open so nothing typed is lost
            form.test = TestState::Failed(e);
            cx.notify();
            return;
        }
        self.welcome.selected = self.store.connections.iter().position(|x| x.id == c.id);
        self.welcome.form = None;
        self.close_form_fields();
        if connect {
            self.connect(c, window, cx);
        }
        cx.notify();
    }

    fn render_url_import(&mut self, th: &Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let err = self.welcome.url.as_ref().and_then(|(_, e)| e.clone());
        let fresh = self.fields.get("url.text").is_none();
        let input = self.fields.input(
            "url.text",
            window,
            cx,
            |s| s.placeholder("postgres://user:password@host:5432/database"),
            |this, ev, text, window, cx| match ev {
                FieldEvent::Changed => {
                    if let Some((t, _)) = &mut this.welcome.url {
                        *t = text;
                    }
                }
                FieldEvent::Enter => this.import_url(window, cx),
                _ => {}
            },
        );
        if fresh {
            self.fields.focus("url.text", window, cx);
        }
        let body = v_flex()
            .child(modal_title(th, "Import from URL", "Paste a connection address and we'll fill in the form."))
            .child(div().font_family(theme::mono_font()).child(Input::new(&input).bg(th.input_bg)))
            .children(err.map(|e| div().pt(px(6.0)).text_size(px(12.5)).text_color(th.error).child(e)))
            .child(
                h_flex()
                    .pt(px(16.0))
                    .gap(px(8.0))
                    .child(div().flex_1())
                    .child(button("url-cancel", th, Kind::Ghost, None, "Cancel", None, false).on_click(cx.listener(|this, _, _, cx| {
                        this.welcome.url = None;
                        this.fields.forget("url.");
                        cx.notify();
                    })))
                    .child(button("url-import", th, Kind::Primary, None, "Import", Some("↩"), false).on_click(cx.listener(|this, _, window, cx| this.import_url(window, cx)))),
            );
        modal(th, "url-import", 480.0, body).into_any_element()
    }

    fn import_url(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some((text, err)) = &mut self.welcome.url else { return };
        match Connection::from_url(text) {
            Ok(c) => {
                self.welcome.url = None;
                self.fields.forget("url.");
                self.close_form_fields();
                self.welcome.form = Some(ConnForm { limit_text: String::new(), conn: c, is_new: true, test: TestState::Idle, show_bootstrap: false, secrets_read: true });
            }
            Err(e) => *err = Some(e),
        }
        cx.notify();
    }

    fn render_password_prompt(&mut self, th: &Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let name = self.welcome.ask_password.as_ref().map(|(c, _)| c.display_name()).unwrap_or_default();
        let fresh = self.fields.get("pw.text").is_none();
        let input = self.fields.input(
            "pw.text",
            window,
            cx,
            |s| s.placeholder("Password").masked(true),
            |this, ev, text, window, cx| match ev {
                FieldEvent::Changed => {
                    if let Some((_, pw)) = &mut this.welcome.ask_password {
                        *pw = text;
                    }
                }
                FieldEvent::Enter => this.password_go(window, cx),
                _ => {}
            },
        );
        if fresh {
            self.fields.focus("pw.text", window, cx);
        }
        let body = v_flex()
            .child(modal_title(th, "Password required", &format!("Enter the password for {name}")))
            .child(Input::new(&input).bg(th.input_bg))
            .child(
                h_flex()
                    .pt(px(16.0))
                    .gap(px(8.0))
                    .child(div().flex_1())
                    .child(button("pw-cancel", th, Kind::Ghost, None, "Cancel", None, false).on_click(cx.listener(|this, _, _, cx| {
                        this.welcome.ask_password = None;
                        this.fields.forget("pw.");
                        cx.notify();
                    })))
                    .child(button("pw-connect", th, Kind::Primary, None, "Connect", Some("↩"), false).on_click(cx.listener(|this, _, window, cx| this.password_go(window, cx)))),
            );
        modal(th, "ask-pw", 380.0, body).into_any_element()
    }

    fn password_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((conn, pw)) = self.welcome.ask_password.take() else { return };
        self.fields.forget("pw.");
        let mut c = conn;
        c.password = pw;
        if c.password.is_empty() {
            c.password_mode = PasswordMode::NoPassword;
        }
        self.open_workspace(c, None, window, cx);
    }

    fn render_confirm_delete(&mut self, i: usize, th: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let name = self.store.connections.get(i).map(|c| c.display_name()).unwrap_or_default();
        let body = v_flex()
            .child(modal_title(th, "Delete connection?", &format!("\"{name}\" will be removed from your list. The database itself is not touched.")))
            .child(
                h_flex()
                    .gap(px(8.0))
                    .child(div().flex_1())
                    .child(button("del-cancel", th, Kind::Secondary, None, "Cancel", None, false).on_click(cx.listener(|this, _, _, cx| {
                        this.welcome.confirm_delete = None;
                        cx.notify();
                    })))
                    .child(button("del-confirm", th, Kind::Danger, None, "Delete", None, false).on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(e) = this.store.remove(i) {
                            this.welcome.error = Some(e);
                        }
                        this.welcome.selected = None;
                        this.welcome.confirm_delete = None;
                        cx.notify();
                    }))),
            );
        modal(th, "confirm-delete", 380.0, body).into_any_element()
    }
}

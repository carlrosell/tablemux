//! The window: the connection list, the connection form and the workspace, drawn with
//! GPUI (Zed's UI framework) and the GPUI Kit components.

pub mod activity_view;
pub mod chrome;
pub mod conn_form;
pub mod details;
pub mod dialogs;
pub mod fields;
pub mod grid;
pub mod history;
pub mod icons;
pub mod import_view;
pub mod logo;
pub mod plan_view;
pub mod query;
pub mod state;
pub mod structure;
pub mod table;
pub mod theme;
pub mod welcome;
pub mod widgets;
pub mod workspace;

use crate::model::{Connection, PasswordMode, Ssh, SslMode, Store, Tag};
use crate::update::Updater;
use fields::Fields;
use gpui_kit::*;
use state::{Dialog, SideMode, Tab, TabKind, TableView, Welcome};
use std::path::PathBuf;
use std::time::Duration;
use theme::Theme;
use workspace::{Leave, WorkspaceView};

actions!(tablemux, [Quit, ToggleTheme]);

/// The root view: the connection list until a connection opens, then its workspace.
pub struct TableMux {
    pub store: Store,
    pub welcome: Welcome,
    pub ws: Option<Entity<WorkspaceView>>,
    pub updater: Updater,
    /// Wakes the window when the updater's background work has news.
    pub waker: crate::wake::Waker,
    pub fields: Fields<TableMux>,
    /// What the start screen keeps between frames.
    pub welcome_ui: welcome::WelcomeUi,
    /// A key file picked from the form's list, for its field to show.
    pub pending_key_file: Option<String>,
    _ws_sub: Option<Subscription>,
    _tasks: Vec<Task<()>>,
}

/// Starts the app: one window, closed with ⌘Q or its close button.
pub fn run(cx: &mut App, shot: Option<PathBuf>) {
    gpui_kit::init(cx);
    chrome::bind_keys(cx);
    let dark = match std::env::var("TABLEMUX_THEME").as_deref() {
        Ok("light") => false,
        Ok("dark") => true,
        _ => crate::model::load_dark_pref(),
    };
    let th = if dark { Theme::dark() } else { Theme::light() };
    th.install(None, cx);
    cx.set_global(th);
    cx.bind_keys([KeyBinding::new(if cfg!(target_os = "macos") { "cmd-q" } else { "ctrl-q" }, Quit, None)]);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.set_menus(vec![Menu { name: "TableMux".into(), items: vec![MenuItem::action("Quit TableMux", Quit)], disabled: false }]);
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();

    let size = test_size().unwrap_or((1280.0, 800.0));
    let bounds = Bounds::centered(None, gpui_kit::size(px(size.0), px(size.1)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(gpui_kit::size(px(760.0), px(480.0))),
        titlebar: Some(TitlebarOptions { title: Some("TableMux".into()), ..Default::default() }),
        app_id: Some("tablemux".into()),
        focus: shot.is_none(),
        show: true,
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        let view = cx.new(|cx| TableMux::new(window, cx));
        if let Some(path) = shot {
            take_screenshot(view.clone(), path, window, cx);
        }
        drive_bench(window, cx);
        view
    })
    .detach_and_log_err(cx);
    cx.activate(true);
}

/// Testing aid: with TABLEMUX_BENCH_DRIVE=self the benchmark draws frames itself, as fast
/// as it can, instead of waiting for the display. macOS stops a window's display frames
/// while the screen is locked, so this is how it runs then. It lays out and paints each
/// frame but doesn't hand it to the GPU.
fn drive_bench(window: &mut Window, cx: &mut App) {
    if !crate::bench::active() || std::env::var("TABLEMUX_BENCH_DRIVE").as_deref() != Ok("self") {
        return;
    }
    window
        .spawn(cx, async move |cx| {
            while crate::bench::wants_frames() {
                let _ = cx.update(|window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                });
                cx.background_executor().timer(Duration::from_micros(200)).await;
            }
        })
        .detach();
}

/// Testing aid: TABLEMUX_TEST_SIZE=900x600 opens the window at that size.
fn test_size() -> Option<(f32, f32)> {
    let v = std::env::var("TABLEMUX_TEST_SIZE").ok()?;
    let (w, h) = v.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

impl TableMux {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> TableMux {
        // the updater's thread wakes this task, which redraws
        let (tx, rx) = async_channel::bounded::<()>(1);
        let waker: crate::wake::Waker = std::sync::Arc::new(move || {
            let _ = tx.try_send(());
        });
        let mut tasks = Vec::new();
        tasks.push(cx.spawn_in(window, async move |this, cx| {
            while rx.recv().await.is_ok() {
                if this.update(cx, |v, cx| v.poll_updater(cx)).is_err() {
                    break;
                }
            }
        }));
        let mut app = TableMux {
            store: Store::load(),
            welcome: Welcome::default(),
            ws: None,
            updater: Updater::new(&waker),
            waker,
            fields: Fields::default(),
            welcome_ui: Default::default(),
            pending_key_file: None,
            _ws_sub: None,
            _tasks: tasks,
        };
        app.test_hooks(window, cx);
        app
    }

    pub fn poll_updater(&mut self, cx: &mut Context<Self>) {
        let w = self.waker.clone();
        self.updater.poll(&w);
        if self.updater.relaunch() {
            cx.quit();
        }
        cx.notify();
    }

    /// Opens the workspace for `conn`, asking for its password first when it's never saved.
    pub fn connect(&mut self, mut conn: Connection, window: &mut Window, cx: &mut Context<Self>) {
        // A failed read shows up as a login error, which says what to fix.
        let _ = conn.fill_secrets();
        if conn.password_mode == PasswordMode::AskEveryTime && conn.password.is_empty() {
            self.welcome.ask_password = Some((conn, String::new()));
            cx.notify();
            return;
        }
        self.open_workspace(conn, None, window, cx);
    }

    fn open_workspace(&mut self, conn: Connection, test_open: Option<(String, String, String)>, window: &mut Window, cx: &mut Context<Self>) {
        let ws = cx.new(|cx| {
            let mut v = WorkspaceView::new(conn, window, cx);
            v.test_open = test_open;
            v
        });
        self._ws_sub = Some(cx.subscribe_in(&ws, window, |this, _, _: &Leave, _, cx| {
            this.ws = None;
            this._ws_sub = None;
            cx.notify();
        }));
        self.ws = Some(ws);
        cx.notify();
    }

    /// Testing aids, read once at start.
    fn test_hooks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // TABLEMUX_TEST_URL connects straight away (used to check the workspace)
        if let Ok(url) = std::env::var("TABLEMUX_TEST_URL") {
            if let Ok(mut c) = Connection::from_url(&url) {
                c.tag = Tag::Local;
                c.color = [0xDA, 0xEB, 0xC2];
                c.name = "Shop (local)".into();
                // a fixed id keeps query history between test runs, only in a test settings folder
                c.id = if std::env::var_os("TABLEMUX_CONFIG_DIR").is_some() { "test-url".into() } else { String::new() };
                // TABLEMUX_TEST_SSH='{"host":"127.0.0.1","port":2222,...}' goes through an SSH tunnel
                if let Some(ssh) = std::env::var("TABLEMUX_TEST_SSH").ok().and_then(|j| serde_json::from_str::<Ssh>(&j).ok()) {
                    c.ssh = Ssh { enabled: true, ..ssh };
                }
                if crate::bench::active() {
                    c.limit_rows = crate::bench::ROWS;
                }
                let open = Some((
                    std::env::var("TABLEMUX_TEST_OPEN").unwrap_or_default(),
                    std::env::var("TABLEMUX_TEST_SQL").unwrap_or_default(),
                    std::env::var("TABLEMUX_TEST_VIEW").unwrap_or_default(),
                ));
                self.open_workspace(c, open, window, cx);
                if let Some(ws) = &self.ws {
                    ws.update(cx, |v, _| {
                        let w = &mut v.ws;
                        // TABLEMUX_TEST_ACTIVITY=1 opens Server activity; "all" also lists idle
                        // sessions, "kill" asks to kill a blocking one
                        if let Ok(a) = std::env::var("TABLEMUX_TEST_ACTIVITY") {
                            let mut t = crate::activity::ActivityTab::new(w.conn.clone(), &w.waker);
                            if a == "all" || a == "kill" {
                                t.show = crate::activity::Show::All;
                            }
                            w.tabs.push(Tab { id: w.next_id, kind: TabKind::Activity(Box::new(t)) });
                            w.next_id += 1;
                            w.active = Some(w.tabs.len() - 1);
                        }
                        // TABLEMUX_TEST_HISTORY=1 shows the History panel; other text searches it,
                        // and "clear" opens the Clear history dialog
                        if let Ok(h) = std::env::var("TABLEMUX_TEST_HISTORY") {
                            w.side_mode = SideMode::History;
                            match h.as_str() {
                                "1" => {}
                                "clear" => w.dialog = Some(Dialog::ClearHistory),
                                _ => w.history_search = h,
                            }
                        }
                    });
                }
            }
        }
        if let Ok(v) = std::env::var("TABLEMUX_TEST_FORM") {
            welcome::open_new_form(&mut self.welcome);
            // TABLEMUX_TEST_FORM=ssh opens the form with the SSH section filled in
            if let (Some(f), "ssh") = (&mut self.welcome.form, v.as_str()) {
                f.conn.ssh = Ssh { enabled: true, host: "bastion.example.com".into(), user: "deploy".into(), key_file: "~/.ssh/id_ed25519".into(), ..Default::default() };
            }
            if let (Some(f), "ssl") = (&mut self.welcome.form, v.as_str()) {
                f.conn.ssl_mode = SslMode::VerifyFull;
                f.conn.ssl_root_cert = "~/certs/global-bundle.pem".into();
            }
        }
    }

    /// True while something is still loading, so a screenshot waits for it.
    #[cfg(feature = "shots")]
    fn busy(&self, cx: &App) -> bool {
        if self.updater.busy() {
            return true;
        }
        match &self.ws {
            Some(ws) => {
                let v = ws.read(cx);
                v.ws.status == state::Status::Connecting || v.ws.db.pending > 0 || v.test_open.is_some()
            }
            None => false,
        }
    }

    /// For the benchmark: the table's rows are on screen.
    fn table_ready(&self, cx: &App) -> bool {
        let Some(ws) = &self.ws else { return false };
        let w = &ws.read(cx).ws;
        w.active.and_then(|i| w.tabs.get(i)).is_some_and(|t| matches!(&t.kind, TabKind::Table(tt) if !tt.loading && !tt.result.rows.is_empty() && tt.view == TableView::Data))
    }
}

impl Render for TableMux {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if crate::bench::active() {
            match crate::bench::frame(self.table_ready(cx)) {
                crate::bench::Step::Scroll(y) => {
                    grid::BENCH_SCROLL.with(|c| c.set(Some(y)));
                    window.request_animation_frame();
                }
                crate::bench::Step::Again => window.request_animation_frame(),
                crate::bench::Step::None => {}
            }
        }
        let th = theme::get(cx).clone();
        let body: AnyElement = match &self.ws {
            Some(ws) => ws.clone().into_any_element(),
            None => self.render_welcome(window, cx),
        };
        div()
            .id("tablemux")
            .size_full()
            .bg(th.window_bg)
            .text_color(th.text)
            .font_family(theme::system_font())
            .text_size(px(theme::UI_FONT))
            .on_action(cx.listener(|_, _: &ToggleTheme, window, cx| toggle_theme(window, cx)))
            .child(body)
    }
}

/// Switches between the light and dark palettes and remembers the choice.
pub fn toggle_theme(window: &mut Window, cx: &mut App) {
    let dark = !theme::get(cx).dark;
    let th = if dark { Theme::dark() } else { Theme::light() };
    th.install(Some(window), cx);
    cx.set_global(th);
    crate::model::save_dark_pref(dark);
    window.refresh();
}

/// Testing aid: `--screenshot <file>` waits until the window is done loading, saves it
/// as a PNG and quits. It draws frames itself, so it works with the screen locked.
#[cfg(feature = "shots")]
fn take_screenshot(view: Entity<TableMux>, path: PathBuf, window: &mut Window, cx: &mut App) {
    // TABLEMUX_TEST_INPUT plays mouse and keyboard input once the window is ready, then waits
    // for it to settle; see `test_input`.
    let mut steps: std::collections::VecDeque<String> =
        std::env::var("TABLEMUX_TEST_INPUT").map(|v| v.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
    window
        .spawn(cx, async move |cx| {
            let start = std::time::Instant::now();
            let mut quiet = 0;
            let mut limit = Duration::from_secs(20);
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let busy = cx
                    .update(|window, cx| {
                        window.refresh();
                        window.draw(cx).clear(cx);
                        view.read(cx).busy(cx)
                    })
                    .unwrap_or(false);
                quiet = if busy { 0 } else { quiet + 1 };
                // input goes in once loading is done, one step every 300 ms
                if !steps.is_empty() && quiet >= 3 && start.elapsed() > Duration::from_millis(1500) {
                    let step = steps.pop_front().unwrap();
                    let _ = cx.update(|window, cx| test_input(&step, window, cx));
                    quiet = 0;
                    limit = start.elapsed() + Duration::from_secs(20);
                    continue;
                }
                if (steps.is_empty() && quiet >= 12 && start.elapsed() > Duration::from_millis(1500)) || start.elapsed() > limit {
                    break;
                }
            }
            let _ = cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                match window.render_to_image() {
                    Ok(img) => {
                        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                            let _ = std::fs::create_dir_all(dir);
                        }
                        if let Err(e) = img.save(&path) {
                            eprintln!("could not save screenshot: {e}");
                        }
                    }
                    Err(e) => eprintln!("could not render the screenshot: {e}"),
                }
                cx.quit();
            });
        })
        .detach();
}

/// Testing aid: one step of TABLEMUX_TEST_INPUT, in window points: `click:x,y`,
/// `dblclick:x,y`, `rclick:x,y`, `cmdclick:x,y`, `shiftclick:x,y`, `move:x,y`,
/// `scroll:x,y,dy`, `key:cmd-s` (GPUI keystroke syntax), `type:some text`, `wait`.
#[cfg(feature = "shots")]
fn test_input(step: &str, window: &mut Window, cx: &mut App) {
    let (kind, arg) = step.split_once(':').unwrap_or((step, ""));
    let nums: Vec<f32> = arg.split(',').filter_map(|v| v.trim().parse().ok()).collect();
    let pos = point(px(nums.first().copied().unwrap_or(0.0)), px(nums.get(1).copied().unwrap_or(0.0)));
    let click = |window: &mut Window, cx: &mut App, button: MouseButton, modifiers: Modifiers, count: usize| {
        window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: pos, pressed_button: None, modifiers }), cx);
        for n in 1..=count {
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position: pos, modifiers, click_count: n, first_mouse: false }), cx);
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position: pos, modifiers, click_count: n }), cx);
        }
    };
    let cmd = if cfg!(target_os = "macos") { Modifiers { platform: true, ..Default::default() } } else { Modifiers { control: true, ..Default::default() } };
    match kind {
        "click" => click(window, cx, MouseButton::Left, Modifiers::default(), 1),
        "dblclick" => click(window, cx, MouseButton::Left, Modifiers::default(), 2),
        "rclick" => click(window, cx, MouseButton::Right, Modifiers::default(), 1),
        "cmdclick" => click(window, cx, MouseButton::Left, cmd, 1),
        "shiftclick" => click(window, cx, MouseButton::Left, Modifiers { shift: true, ..Default::default() }, 1),
        "move" => {
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: pos, pressed_button: None, modifiers: Modifiers::default() }), cx);
        }
        "scroll" => {
            let dy = nums.get(2).copied().unwrap_or(0.0);
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent { position: pos, delta: ScrollDelta::Pixels(point(px(0.0), px(-dy))), modifiers: Modifiers::default(), touch_phase: TouchPhase::Moved, source: Default::default() }),
                cx,
            );
        }
        "key" => match Keystroke::parse_with_os(arg, cx.platform_info().os).ok() {
            Some(k) => {
                window.dispatch_keystroke(k, cx);
            }
            None => eprintln!("bad key {arg}"),
        },
        "type" => {
            for ch in arg.chars() {
                let key = match ch {
                    ' ' => "space".to_string(),
                    c => c.to_string(),
                };
                if let Some(mut k) = Keystroke::parse_with_os(&key, cx.platform_info().os).ok() {
                    k.key_char = Some(ch.to_string());
                    window.dispatch_keystroke(k, cx);
                }
            }
        }
        _ => {}
    }
    window.refresh();
}

#[cfg(not(feature = "shots"))]
fn take_screenshot(_: Entity<TableMux>, _: PathBuf, _: &mut Window, cx: &mut App) {
    eprintln!("--screenshot needs a build with `--features shots`");
    cx.quit();
}

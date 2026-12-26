//! A query tab: the SQL editor with completion, and the results under it.

use crate::complete;
use crate::ui::grid::{GridCol, GridEvent, GridSpec};
use crate::ui::icons::Icon;
use crate::ui::state::{group, result_rows_tsv, Act, QueryTab, TabKind};
use crate::ui::theme::{self, Theme};
use crate::ui::widgets::{self, Kind};
use crate::ui::workspace::WorkspaceView;
use gpui_kit::component::input::{CompletionProvider, Editor, EditorState, InputEvent, Rope, RopeExt};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::theme::Theme as KitTheme;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use lsp_types::{CompletionContext, CompletionItem, CompletionResponse, CompletionTextEdit, CompletionTriggerKind, TextEdit};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;


/// Height of the results panel when nobody has dragged its edge yet: half the tab.
const MIN_RESULTS: f32 = 160.0;
const MIN_EDITOR: f32 = 80.0;

actions!(query_editor, [RunStatement, RunAll, Explain, Analyze]);

/// What query tabs keep between frames.
#[derive(Default)]
pub struct QueryUi {
    editors: HashMap<u64, QueryEditor>,
    /// Height of each tab's results panel, once its edge was dragged.
    results_h: HashMap<u64, f32>,
    /// The palette the SQL colors were last made for.
    colors_for: Option<bool>,
    /// The History panel's list.
    pub history: Option<crate::ui::history::HistoryList>,
}

struct QueryEditor {
    state: Entity<EditorState>,
    /// The text last copied between the editor and `QueryTab::sql`.
    synced: String,
    _sub: Subscription,
}

/// Dragging the edge between the editor and the results.
#[derive(Clone)]
struct ResultsResize(u64);

impl Render for ResultsResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// Binds the run keys inside the SQL editor, where the editor would otherwise take them.
fn bind_keys(cx: &mut App) {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let ctx = Some("SqlEditor");
    let mac = cfg!(target_os = "macos");
    let k = |m: &'static str, o: &'static str| if mac { m } else { o };
    cx.bind_keys([
        KeyBinding::new(k("cmd-enter", "ctrl-enter"), RunStatement, ctx),
        KeyBinding::new(k("cmd-shift-enter", "ctrl-shift-enter"), RunAll, ctx),
        KeyBinding::new(k("cmd-e", "ctrl-e"), Explain, ctx),
        KeyBinding::new(k("cmd-shift-e", "ctrl-shift-e"), Analyze, ctx),
        KeyBinding::new("ctrl-space", gpui_kit::component::input::ShowCompletions, ctx),
    ]);
}

/// Called after the workspace's state changed (a result arrived, a tab opened).
pub fn after_change(v: &mut WorkspaceView, window: &mut Window, cx: &mut Context<WorkspaceView>) {
    // editors of closed tabs go
    let ids: Vec<u64> = v.ws.tabs.iter().filter(|t| matches!(t.kind, TabKind::Query(_))).map(|t| t.id).collect();
    v.query_ui.editors.retain(|id, _| ids.contains(id));
    v.query_ui.results_h.retain(|id, _| ids.contains(id));
    for id in ids {
        v.ensure_editor(id, window, cx);
        // text set from outside (a function's definition, Clear): show it
        let Some(TabKind::Query(q)) = v.ws.tab_mut(id).map(|t| &mut t.kind) else { continue };
        let sql = q.sql.clone();
        let force = std::mem::take(&mut q.test_force);
        let cursor = q.byte_index(q.cursor.0);
        let Some(ed) = v.query_ui.editors.get_mut(&id) else { continue };
        if ed.synced != sql {
            ed.synced = sql.clone();
            ed.state.update(cx, |s, cx| s.set_value(sql, window, cx));
        }
        if force {
            // testing aid (TABLEMUX_TEST_COMPLETE): the cursor at "|" and the list open
            ed.state.update(cx, |s, cx| {
                s.set_selections(vec![(cursor..cursor, false)], cx);
                s.focus(window, cx);
            });
            // after this update: the completion provider reads the workspace
            let state = ed.state.clone();
            window.defer(cx, move |window, cx| state.update(cx, |s, cx| s.show_completions(window, cx)));
        }
    }
}

/// What the last completion list offered: where it starts, and each insert with the
/// characters the cursor steps back after it.
type Offered = Rc<RefCell<Option<(usize, Vec<(String, usize)>)>>>;

/// SQL completion from TableMux's catalog, in the form GPUI Kit's editor asks for.
struct SqlCompletion {
    view: WeakEntity<WorkspaceView>,
    pending: Offered,
}

impl CompletionProvider for SqlCompletion {
    fn completions(&self, text: &Rope, offset: usize, trigger: CompletionContext, _window: &mut Window, cx: &mut App) -> Task<gpui_kit::Result<CompletionResponse>> {
        let Some(view) = self.view.upgrade() else { return Task::ready(Ok(CompletionResponse::Array(Vec::new()))) };
        let sql = text.to_string();
        let forced = trigger.trigger_kind == CompletionTriggerKind::INVOKED;
        let comp = complete::complete(&sql, offset.min(sql.len()), &view.read(cx).ws.catalog, forced);
        let Some(comp) = comp else {
            *self.pending.borrow_mut() = None;
            return Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        };
        let range = lsp_types::Range { start: text.offset_to_position(comp.start), end: text.offset_to_position(comp.end) };
        *self.pending.borrow_mut() = Some((comp.start, comp.items.iter().map(|it| (it.insert.clone(), it.back)).collect()));
        let items = comp
            .items
            .iter()
            .map(|it| {
                let tag = match it.kind {
                    complete::Kind::Column => "col",
                    complete::Kind::Relation => "tbl",
                    complete::Kind::Schema => "sch",
                    complete::Kind::Function => "fn",
                    complete::Kind::Keyword => "kw",
                };
                let detail = if it.detail.is_empty() { tag.to_string() } else { it.detail.clone() };
                CompletionItem {
                    label: it.label.clone(),
                    detail: Some(detail),
                    filter_text: Some(sql.get(comp.start..comp.end).unwrap_or("").to_string()),
                    text_edit: Some(CompletionTextEdit::Edit(TextEdit { range, new_text: it.insert.clone() })),
                    ..Default::default()
                }
            })
            .collect();
        Task::ready(Ok(CompletionResponse::Array(items)))
    }

    /// Typing a name character or "." opens (or refreshes) the list.
    fn is_completion_trigger(&self, _offset: usize, new_text: &str, _cx: &mut App) -> bool {
        !new_text.is_empty() && new_text.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$' || c == '.')
    }
}

/// The SQL colors for GPUI Kit's highlighter, from TableMux's palette.
fn sql_highlight(th: &Theme, cx: &App) -> Option<Arc<gpui_kit::component::highlighter::HighlightTheme>> {
    let base = KitTheme::global(cx).highlight_theme.clone();
    let mut v = serde_json::to_value(&*base).ok()?;
    let hex = |c: Hsla| {
        let c: Rgba = c.into();
        format!("#{:02x}{:02x}{:02x}", (c.r * 255.0).round() as u8, (c.g * 255.0).round() as u8, (c.b * 255.0).round() as u8)
    };
    let s = &th.sql;
    let syntax = v.get_mut("style")?.get_mut("syntax")?.as_object_mut()?;
    let set = |syntax: &mut serde_json::Map<String, serde_json::Value>, key: &str, c: Hsla| {
        syntax.insert(key.into(), serde_json::json!({ "color": hex(c) }));
    };
    for k in ["keyword", "keyword.operator", "conditional", "storageclass", "type.builtin", "type.qualifier", "boolean", "constant.builtin"] {
        set(syntax, k, s.keyword);
    }
    for k in ["function", "function.call", "function.builtin", "function.method"] {
        set(syntax, k, s.function);
    }
    for k in ["string", "string.special", "string.escape"] {
        set(syntax, k, s.string);
    }
    for k in ["number", "float", "constant"] {
        set(syntax, k, s.number);
    }
    for k in ["comment", "comment.doc"] {
        set(syntax, k, s.comment);
    }
    for k in ["type", "parameter", "variable", "variable.member", "property", "field", "attribute", "label", "operator", "punctuation", "punctuation.bracket", "punctuation.delimiter", "embedded", "variable.special"] {
        set(syntax, k, s.text);
    }
    let style = v.get_mut("style")?.as_object_mut()?;
    style.insert("editor.foreground".into(), serde_json::json!(hex(s.text)));
    style.insert("editor.background".into(), serde_json::json!(hex(th.window_bg)));
    style.insert("editor.active_line.background".into(), serde_json::json!(hex(th.window_bg)));
    style.insert("editor.line_number".into(), serde_json::json!(hex(th.null_text)));
    style.insert("editor.active_line_number".into(), serde_json::json!(hex(th.muted)));
    v["name"] = serde_json::json!(if th.dark { "TableMux Dark" } else { "TableMux Light" });
    serde_json::from_value(v).ok().map(Arc::new)
}

impl WorkspaceView {
    /// Makes the editor of query tab `id` the first time it's needed.
    fn ensure_editor(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.query_ui.editors.contains_key(&id) {
            return;
        }
        let Some(TabKind::Query(q)) = self.ws.tabs.iter().find(|t| t.id == id).map(|t| &t.kind) else { return };
        bind_keys(cx);
        let sql = q.sql.clone();
        // what the last completion list offered: where it starts, and each insert with the
        // characters the cursor steps back after it (so "count()" lands inside the brackets)
        let pending: Offered = Rc::default();
        let provider = Rc::new(SqlCompletion { view: cx.entity().downgrade(), pending: pending.clone() });
        let state = cx.new(|cx| {
            let mut s = EditorState::new(window, cx)
                .language("sql")
                .line_number(true)
                .folding(false)
                .soft_wrap(false)
                .placeholder(theme::keys("-- Write SQL here. ⌘↩ runs the statement under the cursor."))
                .default_value(sql.clone());
            s.lsp_mut().completion_provider = Some(provider);
            s.lsp_mut().completion_menu.max_width = px(420.0);
            s
        });
        let pending2 = pending;
        let sub = cx.subscribe_in(&state, window, move |this, state, ev: &InputEvent, window, cx| {
            match ev {
                InputEvent::Change => {}
                // ⌘↩ in the editor (it takes that key itself): run the statement
                InputEvent::PressEnter { secondary: true, shift } => {
                    this.run_query(id, *shift, window, cx);
                    return;
                }
                _ => return,
            }
            let text = state.read(cx).value().to_string();
            // a chosen suggestion that ends inside brackets puts the cursor there
            let cursor = state.read(cx).cursor();
            let step_back = pending2.borrow().as_ref().and_then(|(start, items)| {
                let typed = text.get(*start..cursor)?;
                items.iter().find(|(ins, back)| *back > 0 && ins == typed).map(|(_, back)| *back)
            });
            if let Some(back) = step_back {
                *pending2.borrow_mut() = None;
                let c = cursor.saturating_sub(back);
                state.update(cx, |s, cx| s.set_selections(vec![(c..c, false)], cx));
            }
            if let Some(ed) = this.query_ui.editors.get_mut(&id) {
                ed.synced = text.clone();
            }
            if let Some(TabKind::Query(q)) = this.ws.tab_mut(id).map(|t| &mut t.kind) {
                q.sql = text;
            }
            cx.notify();
        });
        // a new query tab on screen takes the typing straight away
        if self.active_id() == Some(id) {
            state.update(cx, |s, cx| s.focus(window, cx));
        }
        self.query_ui.editors.insert(id, QueryEditor { state, synced: sql, _sub: sub });
    }

    /// Copies the editor's text and cursor into the tab, so the statement under the cursor is known.
    fn sync_from_editor(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(ed) = self.query_ui.editors.get(&id) else { return };
        let s = ed.state.read(cx);
        let text = s.value().to_string();
        let sel = s.selected_range();
        let cursor = s.cursor();
        let anchor = if sel.start == cursor { sel.end } else { sel.start };
        let ci = |b: usize| text.get(..b.min(text.len())).map(|t| t.chars().count()).unwrap_or(0);
        let (c0, c1) = (ci(cursor), ci(anchor));
        if let Some(TabKind::Query(q)) = self.ws.tab_mut(id).map(|t| &mut t.kind) {
            q.sql = text;
            q.cursor = (c0, c1);
        }
    }

    /// Runs the statement under the cursor of query tab `id`, or all of them.
    pub fn run_query(&mut self, id: u64, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_from_editor(id, cx);
        let Some(TabKind::Query(q)) = self.ws.tabs.iter().find(|t| t.id == id).map(|t| &t.kind) else { return };
        if q.running {
            return;
        }
        let statements = if all { crate::sql::all_statements(&q.sql) } else { q.current_statements() };
        self.act(vec![Act::Run { tab: id, statements }], window, cx);
    }

    /// Shows the plan of the statement under the cursor; `analyze` runs it for real timings.
    pub fn explain_query(&mut self, id: u64, analyze: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_from_editor(id, cx);
        if matches!(self.ws.tabs.iter().find(|t| t.id == id).map(|t| &t.kind), Some(TabKind::Query(q)) if q.running) {
            return;
        }
        self.act(vec![Act::Explain { tab: id, analyze }], window, cx);
    }

    pub fn query_grid_event(&mut self, tab: u64, ev: GridEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(TabKind::Query(q)) = self.ws.tabs.iter().find(|t| t.id == tab).map(|t| &t.kind) else { return };
        let Some(res) = q.results.get(q.active_result) else { return };
        let act = match ev {
            GridEvent::CopyCell(r, c) => Act::Copy(res.rows.get(r).and_then(|row| row.get(c)).cloned().flatten().unwrap_or_else(|| "NULL".into())),
            GridEvent::CopyRow(r) | GridEvent::CopyRowInsert(r) => Act::Copy(result_rows_tsv(res, &q.grid.targets(r, res.rows.len()))),
            _ => return,
        };
        self.act(vec![act], window, cx);
    }

    pub fn render_query_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        if self.query_ui.colors_for != Some(th.dark) || KitTheme::global(cx).highlight_theme.name != if th.dark { "TableMux Dark" } else { "TableMux Light" } {
            if let Some(h) = sql_highlight(&th, cx) {
                KitTheme::global_mut(cx).highlight_theme = h;
            }
            self.query_ui.colors_for = Some(th.dark);
        }
        self.ensure_editor(id, window, cx);
        let Some(TabKind::Query(q)) = self.ws.tabs.iter().find(|t| t.id == id).map(|t| &t.kind) else { return Empty.into_any_element() };
        let Some(editor) = self.query_ui.editors.get(&id).map(|e| e.state.clone()) else { return Empty.into_any_element() };

        let toolbar = self.query_toolbar(id, q, &th, window, cx);
        let loading_def = q.loading_def;
        let editor_el = div()
            .id(("sql-editor", id as usize))
            .key_context("SqlEditor")
            .flex_1()
            .min_h(px(MIN_EDITOR))
            .relative()
            .font_family(theme::mono_font())
            .text_size(px(theme::SQL_FONT))
            .on_action(cx.listener(move |this, _: &RunStatement, window, cx| this.run_query(id, false, window, cx)))
            .on_action(cx.listener(move |this, _: &RunAll, window, cx| this.run_query(id, true, window, cx)))
            .on_action(cx.listener(move |this, _: &Explain, window, cx| this.explain_query(id, false, window, cx)))
            .on_action(cx.listener(move |this, _: &Analyze, window, cx| this.explain_query(id, true, window, cx)))
            .child(div().size_full().pt(px(6.0)).pl(px(10.0)).child(Editor::new(&editor)
                    .gutter_style(
                        gpui_kit::component::input::GutterStyle::default()
                            .with_gap(px(14.0))
                            .with_line_number_color(th.null_text)
                            .with_active_line_number_color(th.muted)
                            .with_line_number_font_size(px(theme::SQL_FONT)),
                    )
                    .h(relative(1.0))
                    .bordered(false).text_size(px(theme::SQL_FONT)).line_height(px(15.0))))
            .when(loading_def, |d| d.child(div().absolute().inset_0().child(widgets::loading(&th, "Loading definition…", 22.0))));

        let results = self.query_results(id, &th, window, cx);
        let results_h = self.query_ui.results_h.get(&id).copied();
        let handle = div()
            .id(("results-edge", id as usize))
            .h(px(5.0))
            .w_full()
            .flex_none()
            .mt(px(-2.0))
            .mb(px(-3.0))
            .relative()
            .cursor_row_resize()
            .on_drag(ResultsResize(id), |d, _, _, cx| cx.new(|_| d.clone()))
            .child(div().absolute().left_0().right_0().top(px(2.0)).h(px(1.0)).bg(th.grid_line));
        let panel = v_flex()
            .w_full()
            .flex_none()
            .map(|d| match results_h {
                Some(h) => d.h(px(h)),
                None => d.h(relative(0.5)).min_h(px(240.0)),
            })
            .min_h(px(MIN_RESULTS))
            .bg(th.window_bg)
            .child(results);
        v_flex()
            .size_full()
            .bg(th.window_bg)
            .on_drag_move(cx.listener(move |this, e: &DragMoveEvent<ResultsResize>, _, cx| {
                if e.drag(cx).0 != id {
                    return;
                }
                let total = f32::from(e.bounds.size.height);
                let h = f32::from(e.bounds.bottom() - e.event.position.y);
                let max = (total - 44.0 - MIN_EDITOR).max(MIN_RESULTS);
                this.query_ui.results_h.insert(id, h.clamp(MIN_RESULTS, max));
                cx.notify();
            }))
            .child(toolbar)
            .child(editor_el)
            .child(handle)
            .child(panel)
            .into_any_element()
    }

    fn query_toolbar(&self, id: u64, q: &QueryTab, th: &Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let w = self.center_width(window);
        // shortcut hints only where every button fits with them; "Ctrl+Shift+" is longer than "⌘⇧"
        let wide = w >= if cfg!(target_os = "macos") { 640.0 } else { 790.0 };
        let running = q.running;
        // too narrow for every button: Run all stays on ⌘⇧↩, and Clear makes way for Stop
        let run_all = w >= if running { 610.0 } else { 500.0 };
        let clear = !running || w >= 900.0;
        let hint = |h: &'static str| if wide { Some(h) } else { None };
        let tip = |text: &'static str| move |window: &mut Window, cx: &mut App| Tooltip::new(text).build(window, cx);
        let mut left = h_flex().gap(px(6.0)).child(
            widgets::button("q-run", th, Kind::Primary, Some(Icon::Play), "Run", hint("⌘↩"), running)
                .tooltip(tip("Run the statement under the cursor, or the selection"))
                .when(!running, |b| b.on_click(cx.listener(move |this, _, window, cx| this.run_query(id, false, window, cx)))),
        );
        if run_all {
            left = left.child(
                widgets::button("q-run-all", th, Kind::Secondary, None, "Run all", hint("⌘⇧↩"), running)
                    .when(!running, |b| b.on_click(cx.listener(move |this, _, window, cx| this.run_query(id, true, window, cx)))),
            );
        }
        left = left
            .child(widgets::vsep(th))
            .child(
                widgets::button("q-explain", th, Kind::Secondary, None, "Explain", hint("⌘E"), running)
                    .tooltip(tip("Show how Postgres would run the statement, without running it"))
                    .when(!running, |b| b.on_click(cx.listener(move |this, _, window, cx| this.explain_query(id, false, window, cx)))),
            )
            .child(
                widgets::button("q-analyze", th, Kind::Secondary, None, "Analyze", hint("⌘⇧E"), running)
                    .tooltip(tip("Run the statement and show where the time went. Its changes are rolled back."))
                    .when(!running, |b| b.on_click(cx.listener(move |this, _, window, cx| this.explain_query(id, true, window, cx)))),
            );
        if running {
            left = left
                .child(widgets::button("q-stop", th, Kind::Danger, Some(Icon::Stop), "Stop", None, false).on_click(cx.listener(|this, _, window, cx| this.act(vec![Act::Cancel], window, cx))))
                .child(Spinner::new().with_size(px(14.0)).color(th.accent));
        }
        let right = h_flex()
            .gap(px(6.0))
            .when(clear, |d| d.child(widgets::button("q-clear", th, Kind::Ghost, None, "Clear", None, false).on_click(cx.listener(move |this, _, window, cx| {
                if let Some(TabKind::Query(q)) = this.ws.tab_mut(id).map(|t| &mut t.kind) {
                    q.sql.clear();
                }
                after_change(this, window, cx);
                cx.notify();
            }))))
            .child(
                widgets::icon_button("q-export", th, Icon::Export, "Export the result as CSV to Downloads", false)
                    .on_click(cx.listener(move |this, _, window, cx| this.act(vec![Act::ExportCsv(id)], window, cx))),
            );
        h_flex()
            .h(px(44.0))
            .w_full()
            .flex_none()
            .px(px(12.0))
            .justify_between()
            .bg(th.window_bg)
            .border_b_1()
            .border_color(th.grid_line)
            .child(left)
            .child(right)
            .into_any_element()
    }

    fn query_results(&mut self, id: u64, th: &Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(TabKind::Query(q)) = self.ws.tabs.iter().find(|t| t.id == id).map(|t| &t.kind) else { return Empty.into_any_element() };
        // ---- header
        let mut head_left = h_flex().gap(px(8.0)).min_w_0();
        if q.plan.is_some() {
            let view = cx.entity().downgrade();
            head_left = head_left.child(widgets::segmented(&format!("q-view-{id}"), th, q.show_plan, &[(false, "Results"), (true, "Plan")], None, move |v, _, cx| {
                if let Some(view) = view.upgrade() {
                    view.update(cx, |this, cx| {
                        if let Some(TabKind::Query(q)) = this.ws.tab_mut(id).map(|t| &mut t.kind) {
                            q.show_plan = v;
                        }
                        cx.notify();
                    });
                }
            }));
        } else {
            head_left = head_left.child(widgets::section_label(th, "Results"));
        }
        let mut head_right = h_flex().gap(px(6.0)).flex_none().font_family(theme::mono_font()).text_size(px(11.0)).text_color(th.muted);
        if let (true, Some(plan)) = (q.show_plan, &q.plan) {
            let warn = plan.warning_count();
            if warn > 0 {
                head_right = head_right.child(div().text_color(th.warning).child(format!("{warn} warning{}  ·", if warn == 1 { "" } else { "s" })));
            }
            let mut parts = Vec::new();
            if let Some(t) = plan.execution_ms {
                parts.push(format!("ran in {}", crate::plan::ms(t)));
            } else {
                parts.push(format!("cost {}", crate::plan::compact(plan.total().round())));
            }
            if let Some(t) = plan.planning_ms {
                parts.push(format!("planned in {}", crate::plan::ms(t)));
            }
            head_right = head_right.child(parts.join("  ·  "));
        } else {
            if q.results.len() > 1 {
                let labels: Vec<String> =
                    q.results.iter().enumerate().map(|(i, r)| if r.has_rows() { format!("Result {}", i + 1) } else { format!("Message {}", i + 1) }).collect();
                let opts: Vec<(usize, &str)> = labels.iter().enumerate().map(|(i, l)| (i, l.as_str())).collect();
                let view = cx.entity().downgrade();
                head_left = head_left.child(widgets::segmented(&format!("q-res-{id}"), th, q.active_result, &opts, None, move |v, _, cx| {
                    if let Some(view) = view.upgrade() {
                        view.update(cx, |this, cx| {
                            if let Some(TabKind::Query(q)) = this.ws.tab_mut(id).map(|t| &mut t.kind) {
                                q.active_result = v;
                                q.grid.reset();
                            }
                            cx.notify();
                        });
                    }
                }));
            }
            if let Some(res) = q.results.get(q.active_result.min(q.results.len().saturating_sub(1))) {
                let msg = if res.has_rows() {
                    format!("{} row{}  ·  {} ms", group(res.rows.len() as i64), if res.rows.len() == 1 { "" } else { "s" }, res.elapsed_ms)
                } else {
                    format!("OK{}  ·  {} ms", res.affected.map(|n| format!(", {n} affected")).unwrap_or_default(), res.elapsed_ms)
                };
                head_right = head_right.child(div().size(px(7.0)).rounded_full().bg(if q.error.is_some() { th.error } else { th.success })).child(msg);
            }
        }
        let header = h_flex()
            .h(px(36.0))
            .w_full()
            .flex_none()
            .px(px(12.0))
            .justify_between()
            .bg(th.header_bg)
            .border_b_1()
            .border_color(th.grid_line)
            .child(head_left)
            .child(head_right);

        let error = q.error.clone().map(|e| div().w_full().flex_none().px(px(12.0)).pt(px(10.0)).child(widgets::error_box(th, &e)));

        // ---- body
        let mut grid_spec = None;
        let body: Option<AnyElement> = if let (true, Some(plan)) = (q.show_plan, &q.plan) {
            Some(crate::ui::plan_view::render(plan, id, th, self.center_width(window)))
        } else if q.results.is_empty() {
            q.error.is_none().then(|| {
                div()
                    .w_full()
                    .pt(px(30.0))
                    .flex()
                    .justify_center()
                    .text_color(th.faint)
                    .child(if q.running { "Running…" } else { "Run a query to see results here" })
                    .into_any_element()
            })
        } else {
            let idx = q.active_result.min(q.results.len() - 1);
            let res = &q.results[idx];
            if res.has_rows() {
                let columns: Vec<GridCol> = res.columns.iter().map(|c| GridCol { name: c.clone(), type_name: String::new(), sort: None, numeric: false, link: None }).collect();
                grid_spec = Some(GridSpec { tab: id, columns, n_rows: res.rows.len(), editable: false, row_numbers: true, first_row_number: 0 });
                None
            } else {
                Some(
                    h_flex()
                        .gap(px(8.0))
                        .px(px(14.0))
                        .pt(px(14.0))
                        .items_start()
                        .child(
                            div()
                                .flex_none()
                                .size(px(20.0))
                                .rounded_full()
                                .bg(th.success.opacity(0.16))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::Check.kit().size(px(11.0)).text_color(th.success)),
                        )
                        .child(div().pt(px(1.0)).font_family(theme::mono_font()).text_size(px(12.0)).text_color(th.sql.text).child(res.statement.clone()))
                        .into_any_element(),
                )
            }
        };
        let body = match grid_spec {
            Some(spec) => self.render_grid(spec, window, cx),
            None => body.unwrap_or_else(|| Empty.into_any_element()),
        };
        v_flex().size_full().child(header).children(error).child(div().flex_1().min_h_0().child(body)).into_any_element()
    }
}

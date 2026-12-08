//! Spreadsheet-like grid for rows: selection, inline editing, sorting, resizable columns
//! and a cell menu. Only the rows in view are built, so a page of thousands scrolls freely.

use crate::ui::icons::Icon;
use crate::ui::state::{cell_text, TabKind};
use crate::ui::theme::{self, Theme};
use crate::ui::workspace::WorkspaceView;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

#[derive(Clone, PartialEq, Debug)]
pub enum Cell {
    Null,
    Default,
    Text(String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mark {
    Normal,
    Modified,
    Deleted,
    New,
}

#[derive(Clone)]
pub struct GridCol {
    pub name: String,
    pub type_name: String,
    /// Some(true) ascending, Some(false) descending.
    pub sort: Option<bool>,
    pub numeric: bool,
    /// The table this column's foreign key points to: its values get a link arrow.
    pub link: Option<String>,
}

/// Keyboard modifiers of a click, as the selection cares about them.
#[derive(Clone, Copy, Default)]
pub struct Mods {
    pub shift: bool,
    pub command: bool,
}

impl From<&Modifiers> for Mods {
    fn from(m: &Modifiers) -> Mods {
        Mods { shift: m.shift, command: if cfg!(target_os = "macos") { m.platform } else { m.control } }
    }
}

/// Selection: `row` is the focused row (the cursor) and `sel` the selected rows. `sel`
/// only counts while it contains `row`; code that just moves `row` elsewhere therefore
/// falls back to a single-row selection without having to clear `sel`.
pub struct GridState {
    pub row: Option<usize>,
    pub col: Option<usize>,
    pub sel: BTreeSet<usize>,
    anchor: Option<usize>,
    pub editing: Option<(usize, usize, String)>,
    /// Text the edit started with, and the rows it will be written to.
    edit_orig: String,
    edit_rows: Vec<usize>,
    pub scroll_to: Option<usize>,
    /// Column widths by name; they outlast reloads and paging.
    pub widths: HashMap<String, f32>,
    pub scroll: UniformListScrollHandle,
}

impl Default for GridState {
    fn default() -> Self {
        GridState {
            row: None,
            col: None,
            sel: BTreeSet::new(),
            anchor: None,
            editing: None,
            edit_orig: String::new(),
            edit_rows: Vec::new(),
            scroll_to: None,
            widths: HashMap::new(),
            scroll: UniformListScrollHandle::new(),
        }
    }
}

impl GridState {
    /// Forgets the selection and any edit, keeping column widths and the scroll handle.
    pub fn reset(&mut self) {
        let widths = std::mem::take(&mut self.widths);
        let scroll = self.scroll.clone();
        *self = GridState { widths, scroll, ..GridState::default() };
    }

    /// Starts editing a cell. With several rows selected (and `row` among them) the
    /// committed value goes to this column in every selected row.
    pub fn start_edit(&mut self, row: usize, col: usize, text: String) {
        self.edit_rows = if self.multi() && self.sel.contains(&row) { self.sel.iter().copied().collect() } else { vec![row] };
        self.edit_orig = text.clone();
        self.editing = Some((row, col, text));
    }

    /// Plain click or arrow key: just this row.
    pub fn select_one(&mut self, r: usize) {
        self.row = Some(r);
        self.anchor = Some(r);
        self.sel.clear();
        self.sel.insert(r);
    }

    /// ⌘-click: add the row to the selection, or take it out.
    pub fn toggle_row(&mut self, r: usize) {
        if let Some(cur) = self.row {
            if !self.sel.contains(&cur) {
                self.sel.clear();
                self.sel.insert(cur);
            }
        }
        if self.sel.insert(r) {
            self.row = Some(r);
        } else {
            self.sel.remove(&r);
            self.row = self.sel.range(..r).next_back().or_else(|| self.sel.iter().next()).copied();
        }
        self.anchor = self.row;
    }

    /// ⇧-click or ⇧-arrow: every row from the anchor to this one.
    pub fn extend_to(&mut self, r: usize) {
        let a = self.anchor.filter(|_| self.row.is_some_and(|cur| self.sel.contains(&cur))).or(self.row).unwrap_or(r);
        self.sel = (a.min(r)..=a.max(r)).collect();
        self.anchor = Some(a);
        self.row = Some(r);
    }

    pub fn select_all(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        let cur = self.row.unwrap_or(0).min(n - 1);
        self.sel = (0..n).collect();
        self.row = Some(cur);
        self.anchor = Some(0);
    }

    /// Back to just the focused row.
    pub fn collapse(&mut self) {
        if let Some(r) = self.row {
            self.select_one(r);
        }
    }

    fn sel_active(&self) -> bool {
        self.row.is_some_and(|r| self.sel.contains(&r))
    }

    pub fn is_selected(&self, r: usize) -> bool {
        if self.sel_active() {
            self.sel.contains(&r)
        } else {
            self.row == Some(r)
        }
    }

    /// More than one row selected.
    pub fn multi(&self) -> bool {
        self.sel_active() && self.sel.len() > 1
    }

    /// Selected rows below `n`, in order.
    pub fn selected_rows(&self, n: usize) -> Vec<usize> {
        if self.sel_active() {
            self.sel.iter().copied().filter(|r| *r < n).collect()
        } else {
            self.row.filter(|r| *r < n).into_iter().collect()
        }
    }

    /// The rows an action on row `r` applies to: the whole selection when `r` is part of
    /// a multi-row selection, otherwise just `r`.
    pub fn targets(&self, r: usize, n: usize) -> Vec<usize> {
        if self.multi() && self.sel.contains(&r) {
            self.selected_rows(n)
        } else {
            vec![r]
        }
    }

    pub fn click(&mut self, r: usize, m: Mods) {
        if m.shift {
            self.extend_to(r);
        } else if m.command {
            self.toggle_row(r);
        } else {
            self.select_one(r);
        }
    }

    /// Arrow keys: ↑/↓ move the cursor (⇧ grows the selection), ←/→ the cell.
    pub fn nav(&mut self, key: &str, shift: bool, rows: usize, cols: usize) -> bool {
        if rows == 0 || self.editing.is_some() {
            return false;
        }
        let go = |g: &mut GridState, r: usize| {
            if shift {
                g.extend_to(r);
            } else {
                g.select_one(r);
            }
            g.scroll_to = Some(r);
        };
        match key {
            "down" => go(self, self.row.map(|r| (r + 1).min(rows - 1)).unwrap_or(0)),
            "up" => go(self, self.row.map(|r| r.saturating_sub(1)).unwrap_or(0)),
            "right" if cols > 0 => {
                self.col = Some(self.col.map(|c| (c + 1).min(cols - 1)).unwrap_or(0));
                if self.row.is_none() {
                    self.select_one(0);
                }
            }
            "left" if cols > 0 => {
                self.col = Some(self.col.map(|c| c.saturating_sub(1)).unwrap_or(0));
                if self.row.is_none() {
                    self.select_one(0);
                }
            }
            _ => return false,
        }
        true
    }
}

pub enum GridEvent {
    SortBy(usize),
    /// An edited value, for column `col` in each of `rows`.
    Commit { rows: Vec<usize>, col: usize, value: String },
    SetNull { row: usize, col: usize },
    SetEmpty { row: usize, col: usize },
    DeleteRow(usize),
    DuplicateRow(usize),
    CopyCell(usize, usize),
    CopyRow(usize),
    CopyRowInsert(usize),
    QuickFilter { col: usize, value: Cell },
    /// Double-click on a row of a read-only grid.
    Activate(usize),
    /// The link arrow of a foreign-key cell was clicked.
    Follow { row: usize, col: usize },
    /// Entry `item` of `GridSpec::row_menu`, chosen for `row`.
    RowMenu { row: usize, item: usize },
}

/// What a grid shows; the rows themselves are read from the tab while drawing.
pub struct GridSpec {
    pub tab: u64,
    pub columns: Vec<GridCol>,
    pub n_rows: usize,
    pub editable: bool,
    pub row_numbers: bool,
    pub first_row_number: u64,
    /// Replaces the usual right-click menu (after "Copy cell value"). Entries starting
    /// with "!" are destructive and shown in red, without the "!".
    pub row_menu: &'static [&'static str],
}

/// The cell being edited in place.
pub struct GridEdit {
    pub tab: u64,
    pub row: usize,
    pub col: usize,
    pub input: Entity<InputState>,
    _sub: Subscription,
}

/// Dragging a column's right edge.
#[derive(Clone)]
struct ColumnResize {
    tab: u64,
    name: String,
    start_w: f32,
}

impl Render for ColumnResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

const MIN_WIDTH: f32 = 44.0;
const MAX_WIDTH: f32 = 900.0;
/// Room at the right of a foreign-key cell for its link arrow.
const LINK_W: f32 = 22.0;
const ROW_NUM_W: f32 = 52.0;
/// How much of a cell's text is shown (its first line, cut here).
const CELL_CHARS: usize = 300;

fn default_width(c: &GridCol) -> f32 {
    let chars = c.name.chars().count() as f32 + c.type_name.chars().count().min(14) as f32 * 0.75;
    (chars * 7.2 + 44.0).clamp(90.0, 260.0)
}

/// What a cell shows: its first line, cut to a length any column can hold.
fn shown(s: &str) -> SharedString {
    let first = s.lines().next().unwrap_or("");
    let mut t: String = first.chars().take(CELL_CHARS).collect();
    if t.len() < s.len() {
        t.push('…');
    }
    t.into()
}

/// Short form of a Postgres type for column headers.
pub fn short_type(t: &str) -> String {
    let t = t.trim();
    let map = [
        ("timestamp with time zone", "timestamptz"),
        ("timestamp without time zone", "timestamp"),
        ("time with time zone", "timetz"),
        ("character varying", "varchar"),
        ("double precision", "float8"),
        ("integer", "int4"),
        ("bigint", "int8"),
        ("smallint", "int2"),
        ("boolean", "bool"),
        ("character", "char"),
    ];
    for (long, short) in map {
        if let Some(rest) = t.strip_prefix(long) {
            return format!("{short}{rest}");
        }
    }
    t.to_string()
}

thread_local! {
    /// Set by the benchmark: scroll the rows of the grid drawn next to this offset.
    pub static BENCH_SCROLL: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

impl WorkspaceView {
    pub fn grid_state(&mut self, tab: u64) -> Option<&mut GridState> {
        match &mut self.ws.tab_mut(tab)?.kind {
            TabKind::Table(t) => Some(&mut t.grid),
            TabKind::Query(q) => Some(&mut q.grid),
            TabKind::Activity(_) => None,
        }
    }

    fn grid_state_ref(&self, tab: u64) -> Option<&GridState> {
        match &self.ws.tabs.iter().find(|t| t.id == tab)?.kind {
            TabKind::Table(t) => Some(&t.grid),
            TabKind::Query(q) => Some(&q.grid),
            TabKind::Activity(_) => None,
        }
    }

    /// The value and mark of a cell of the grid in tab `tab`.
    pub fn grid_cell(&self, tab: u64, r: usize, c: usize) -> (Cell, Mark) {
        match self.ws.tabs.iter().find(|t| t.id == tab).map(|t| &t.kind) {
            Some(TabKind::Table(t)) => t.cell(r, c),
            Some(TabKind::Query(q)) => {
                let v = q.results.get(q.active_result).and_then(|res| res.rows.get(r)).and_then(|row| row.get(c)).cloned().flatten();
                (v.map(Cell::Text).unwrap_or(Cell::Null), Mark::Normal)
            }
            _ => (Cell::Null, Mark::Normal),
        }
    }

    /// Draws a grid. `spec.tab` names the tab whose rows and `GridState` it shows.
    pub fn render_grid(&mut self, spec: GridSpec, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let tab = spec.tab;
        let row_h = theme::ROW_HEIGHT;
        let header_h = row_h + 8.0;
        let spec = Rc::new(spec);

        // widths, by column, from the grid's memory
        let widths: Vec<f32> = {
            let Some(g) = self.grid_state(tab) else { return Empty.into_any_element() };
            spec.columns.iter().map(|c| *g.widths.entry(c.name.clone()).or_insert_with(|| default_width(c))).collect()
        };
        let lead = if spec.row_numbers { ROW_NUM_W } else { 0.0 };
        let total_w = lead + widths.iter().sum::<f32>();

        // keep the inline editor in step with the grid's edit
        self.sync_grid_editor(tab, window, cx);

        let (scroll, scroll_x) = {
            let g = self.grid_state(tab).unwrap();
            if let Some(r) = g.scroll_to.take() {
                g.scroll.scroll_to_item(r, ScrollStrategy::Nearest);
            }
            if let Some(y) = BENCH_SCROLL.with(|c| c.take()) {
                let h = &g.scroll.0.borrow().base_handle;
                let x = h.offset().x;
                h.set_offset(point(x, px(-y)));
            }
            let x = g.scroll.0.borrow().base_handle.offset().x;
            (g.scroll.clone(), x)
        };

        // ---- header
        let mut header = h_flex().h(px(header_h)).w(px(total_w)).flex_none().relative().left(scroll_x).bg(th.header_bg).border_b_1().border_color(th.grid_line);
        if spec.row_numbers {
            header = header.child(div().w(px(ROW_NUM_W)).h_full().flex_none().border_r_1().border_color(th.grid_line_soft));
        }
        for (i, c) in spec.columns.iter().enumerate() {
            let w = widths[i];
            let name: SharedString = c.name.clone().into();
            let tip = format!("{}  ·  {}\nClick to sort", c.name, if c.type_name.is_empty() { "—" } else { &c.type_name });
            let sort = c.sort;
            let drag = ColumnResize { tab, name: c.name.clone(), start_w: w };
            header = header.child(
                div()
                    .id(("grid-head", i))
                    .w(px(w))
                    .h_full()
                    .flex_none()
                    .relative()
                    .flex()
                    .items_center()
                    .px(px(10.0))
                    .gap(px(6.0))
                    .overflow_hidden()
                    .hover(|s| s.bg(th.hover))
                    .cursor_pointer()
                    .child(div().text_size(px(theme::DATA_FONT)).text_color(th.text).whitespace_nowrap().flex_none().child(name))
                    .when(!c.type_name.is_empty(), |d| {
                        d.child(
                            div()
                                .font_family(theme::mono_font())
                                .text_size(px(10.0))
                                .text_color(th.faint)
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .child(short_type(&c.type_name)),
                        )
                    })
                    .when_some(sort, |d, asc| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(5.0))
                                .size(px(18.0))
                                .rounded(px(5.0))
                                .bg(th.accent_soft)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::ChevronDown.kit().size(px(12.0)).text_color(th.accent).when(asc, |i| i.rotate(radians(std::f32::consts::PI)))),
                        )
                    })
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.handle_grid_event(tab, GridEvent::SortBy(i), window, cx);
                    }))
                    // the divider on the right edge: drag to resize, double-click to fit
                    .child(
                        div()
                            .id(("grid-resize", i))
                            .absolute()
                            .right(px(-3.0))
                            .top_0()
                            .bottom_0()
                            .w(px(7.0))
                            .cursor_col_resize()
                            .child(div().absolute().right(px(3.0)).top(px(8.0)).bottom(px(8.0)).w(px(1.0)).bg(th.grid_line))
                            .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
                            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                if e.click_count() >= 2 {
                                    this.autofit_column(tab, i, cx);
                                }
                            })),
                    ),
            );
        }

        // ---- rows
        let view = cx.entity();
        let spec2 = spec.clone();
        let th2 = th.clone();
        let widths2: Rc<Vec<f32>> = Rc::new(widths);
        let w2 = widths2.clone();
        let editor = self.grid_edit.as_ref().filter(|e| e.tab == tab).map(|e| (e.row, e.col, e.input.clone()));
        let list = uniform_list(("grid-rows", tab as usize), spec.n_rows, move |range, _window, cx| {
            let v = view.read(cx);
            let Some(g) = v.grid_state_ref(tab) else { return Vec::new() };
            range
                .map(|r| {
                    let sel = g.is_selected(r);
                    let editing_col = g.editing.as_ref().filter(|(er, _, _)| *er == r).map(|(_, c, _)| *c);
                    let bulk = g.editing.as_ref().filter(|(er, _, _)| *er != r && g.edit_rows.len() > 1 && g.edit_rows.contains(&r)).map(|(_, c, _)| *c);
                    let focus_col = if g.row == Some(r) && g.editing.is_none() { g.col } else { None };
                    let bg = if sel {
                        th2.selection
                    } else if r % 2 == 1 {
                        th2.stripe
                    } else {
                        th2.window_bg
                    };
                    let mut row = h_flex().id(("grid-row", r)).h(px(row_h)).w(px(total_w)).bg(bg);
                    if spec2.row_numbers {
                        let view = view.clone();
                        row = row.child(
                            div()
                                .w(px(ROW_NUM_W))
                                .h_full()
                                .flex_none()
                                .relative()
                                .flex()
                                .items_center()
                                .justify_end()
                                .pr(px(10.0))
                                .border_r_1()
                                .border_color(th2.grid_line_soft)
                                .font_family(theme::mono_font())
                                .text_size(px(10.5))
                                .text_color(if sel { th2.accent } else { th2.faint })
                                .when(sel, |d| d.child(div().absolute().left_0().top_0().bottom_0().w(px(2.5)).bg(th2.accent)))
                                .child((spec2.first_row_number + r as u64 + 1).to_string())
                                .on_mouse_down(MouseButton::Left, move |e, window, cx| {
                                    let mods = Mods::from(&e.modifiers);
                                    view.update(cx, |v, cx| {
                                        v.focus_grid(window, cx);
                                        if let Some(g) = v.grid_state(tab) {
                                            g.click(r, mods);
                                            g.col = None;
                                        }
                                        v.on_grid_selection(tab, cx);
                                        cx.notify();
                                    });
                                }),
                        );
                    }
                    for (c, col) in spec2.columns.iter().enumerate() {
                        let (value, mark) = v.grid_cell(tab, r, c);
                        let w = w2[c];
                        let mut cell = div().w(px(w)).h_full().flex_none().relative().flex().items_center().overflow_hidden().border_r_1().border_color(th2.grid_line_soft);
                        cell = match mark {
                            Mark::Normal => cell,
                            Mark::Modified => cell.bg(th2.modified).child(div().absolute().left_0().top_0().bottom_0().w(px(2.0)).bg(th2.warning)),
                            Mark::Deleted => cell.bg(th2.deleted),
                            Mark::New => cell.bg(th2.added),
                        };
                        if editing_col == Some(c) {
                            if let Some((_, _, input)) = editor.as_ref().filter(|(er, ec, _)| *er == r && *ec == c) {
                                row = row.child(
                                    cell.bg(th2.input_bg).border_1().border_color(th2.accent).rounded(px(3.0)).child(
                                        div().w_full().px(px(2.0)).child(Input::new(input).appearance(false).small()),
                                    ),
                                );
                                continue;
                            }
                        }
                        if focus_col == Some(c) {
                            cell = cell.child(div().absolute().inset_0().m(px(1.0)).border(px(1.5)).border_color(th2.accent).rounded(px(3.0)));
                        }
                        if bulk == Some(c) {
                            cell = cell.child(div().absolute().inset_0().m(px(1.0)).border_1().border_color(th2.accent).rounded(px(3.0)));
                        }
                        let deleted = mark == Mark::Deleted;
                        cell = match &value {
                            Cell::Null | Cell::Default => cell
                                .when(col.numeric, |d| d.justify_end())
                                .px(px(10.0))
                                .child(
                                    div()
                                        .font_family(theme::mono_font())
                                        .text_size(px(10.0))
                                        .text_color(th2.null_text)
                                        .child(if value == Cell::Null { "NULL" } else { "DEFAULT" }),
                                ),
                            Cell::Text(s) => {
                                let link = col.link.clone().filter(|_| !deleted);
                                let text = div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .when(col.numeric, |d| d.font_family(theme::mono_font()).text_size(px(theme::MONO_DATA_FONT)).text_right())
                                    .when(!col.numeric, |d| d.text_size(px(theme::DATA_FONT)))
                                    .text_color(if deleted { th2.faint } else { th2.text })
                                    .when(deleted, |d| d.line_through())
                                    .child(shown(s));
                                let cell = cell.pl(px(10.0)).pr(px(if link.is_some() { 2.0 } else { 10.0 })).child(text);
                                match link {
                                    Some(target) => {
                                        let view = view.clone();
                                        let tip = format!("Open the row in {target}");
                                        cell.child(
                                            div()
                                                .id(("grid-link", r * 10_000 + c))
                                                .flex_none()
                                                .size(px(18.0))
                                                .mr(px(2.0))
                                                .rounded(px(4.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .text_color(if sel { th2.accent } else { th2.faint })
                                                .hover(|s| s.bg(th2.accent_soft).text_color(th2.accent))
                                                .child(Icon::ArrowRight.kit().size(px(12.0)))
                                                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                .on_click(move |_, window, cx| {
                                                    view.update(cx, |v, cx| v.handle_grid_event(tab, GridEvent::Follow { row: r, col: c }, window, cx));
                                                }),
                                        )
                                    }
                                    None => cell,
                                }
                            }
                        };
                        let view_l = view.clone();
                        let view_r = view.clone();
                        let editable = spec2.editable;
                        row = row.child(
                            cell.on_mouse_down(MouseButton::Left, move |e, window, cx| {
                                let mods = Mods::from(&e.modifiers);
                                let double = e.click_count >= 2;
                                view_l.update(cx, |v, cx| {
                                    v.focus_grid(window, cx);
                                    if double {
                                        if !editable {
                                            v.handle_grid_event(tab, GridEvent::Activate(r), window, cx);
                                        } else if mark != Mark::Deleted {
                                            let t = match v.grid_cell(tab, r, c).0 {
                                                Cell::Text(s) => s,
                                                _ => String::new(),
                                            };
                                            if let Some(g) = v.grid_state(tab) {
                                                g.start_edit(r, c, t);
                                            }
                                        }
                                    } else {
                                        v.commit_grid_edit(window, cx);
                                        if let Some(g) = v.grid_state(tab) {
                                            g.click(r, mods);
                                            g.col = Some(c);
                                        }
                                        v.on_grid_selection(tab, cx);
                                    }
                                    cx.notify();
                                });
                            })
                            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                                view_r.update(cx, |v, cx| {
                                    if let Some(g) = v.grid_state(tab) {
                                        // right-clicking inside the selection keeps it, so the menu acts on all of it
                                        if g.multi() && g.is_selected(r) {
                                            g.row = Some(r);
                                        } else {
                                            g.select_one(r);
                                        }
                                        g.col = Some(c);
                                    }
                                    v.menu_cell = Some((tab, r, c));
                                    v.on_grid_selection(tab, cx);
                                    cx.notify();
                                });
                            }),
                        );
                    }
                    row
                })
                .collect()
        })
        .track_scroll(&scroll)
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .flex_1()
        .min_h_0();

        let view = cx.entity().downgrade();
        let menu_spec = spec.clone();
        div()
            .id(("grid", tab as usize))
            .key_context("Grid")
            .track_focus(&self.grid_focus)
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(th.window_bg)
            .on_drag_move(cx.listener(move |this, e: &DragMoveEvent<ColumnResize>, _, cx| {
                let d = e.drag(cx).clone();
                let left = e.bounds.left();
                // the column's left edge: the sum of the widths before it
                let Some(g) = this.grid_state(d.tab) else { return };
                let x0 = g.scroll.0.borrow().base_handle.offset().x;
                let mut before = if menu_spec.row_numbers { ROW_NUM_W } else { 0.0 };
                for c in &menu_spec.columns {
                    if c.name == d.name {
                        break;
                    }
                    before += g.widths.get(&c.name).copied().unwrap_or(d.start_w);
                }
                let w = (f32::from(e.event.position.x - left - x0) - before).clamp(MIN_WIDTH, MAX_WIDTH);
                g.widths.insert(d.name.clone(), w);
                cx.notify();
            }))
            .child(div().w_full().flex_none().overflow_hidden().child(header))
            .child(list)
            .context_menu(move |menu, _window, cx| match view.upgrade() {
                Some(v) => v.read(cx).cell_menu(menu, v.downgrade(), cx),
                None => menu,
            })
            .into_any_element()
    }

    /// The right-click menu of the cell last right-clicked.
    fn cell_menu(&self, menu: PopupMenu, view: WeakEntity<WorkspaceView>, cx: &App) -> PopupMenu {
        let Some((tab, r, c)) = self.menu_cell else { return menu };
        let Some(g) = self.grid_state_ref(tab) else { return menu };
        let th = theme::get(cx);
        let (value, _) = self.grid_cell(tab, r, c);
        let (editable, row_menu, link, n_rows) = match self.ws.tabs.iter().find(|t| t.id == tab).map(|t| &t.kind) {
            Some(TabKind::Table(t)) => {
                let name = t.result.columns.get(c).cloned().unwrap_or_default();
                let link = t.meta.references.iter().find(|f| f.columns.contains(&name)).map(|f| f.table.clone());
                (t.kind.editable(), &[][..], link, t.row_count())
            }
            Some(TabKind::Query(q)) => (false, crate::ui::query::ROW_MENU, None, q.results.get(q.active_result).map(|r| r.rows.len()).unwrap_or(0)),
            _ => return menu,
        };
        let _ = n_rows;
        let n_sel = if g.multi() && g.is_selected(r) { g.sel.len() } else { 1 };
        let rows_label = |one: &str, many: &str| if n_sel > 1 { many.replace('#', &n_sel.to_string()) } else { one.to_string() };
        let item = |label: String, ev: fn(usize, usize, &Cell) -> GridEvent| {
            let view = view.clone();
            let value = value.clone();
            PopupMenuItem::new(label).on_click(move |_, window, cx| {
                let ev = ev(r, c, &value);
                if let Some(v) = view.upgrade() {
                    v.update(cx, |v, cx| v.handle_grid_event(tab, ev, window, cx));
                }
            })
        };
        let mut menu = menu.min_w(px(210.0)).item(item("Copy cell value".into(), |r, c, _| GridEvent::CopyCell(r, c)));
        if !row_menu.is_empty() {
            menu = menu.separator();
            for (i, entry) in row_menu.iter().enumerate() {
                let (label, danger) = match entry.strip_prefix('!') {
                    Some(t) => (t, true),
                    None => (*entry, false),
                };
                let view = view.clone();
                let mut it = PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| {
                    if let Some(v) = view.upgrade() {
                        v.update(cx, |v, cx| v.handle_grid_event(tab, GridEvent::RowMenu { row: r, item: i }, window, cx));
                    }
                });
                if danger {
                    it = it.danger();
                }
                menu = menu.item(it);
            }
            return menu;
        }
        menu = menu
            .item(item(rows_label("Copy row", "Copy # rows"), |r, _, _| GridEvent::CopyRow(r)))
            .item(item(rows_label("Copy row as INSERT", "Copy # rows as INSERT"), |r, _, _| GridEvent::CopyRowInsert(r)))
            .item(item("Filter by this value".into(), |_, c, v| GridEvent::QuickFilter { col: c, value: v.clone() }));
        if let (Some(target), Cell::Text(_)) = (link, &value) {
            menu = menu.item(item(format!("Open the row in {target}"), |r, c, _| GridEvent::Follow { row: r, col: c }));
        }
        if editable {
            let edit_label = if n_sel > 1 { format!("Edit cell in {n_sel} rows") } else { "Edit cell".to_string() };
            let view_e = view.clone();
            let start = PopupMenuItem::new(edit_label).on_click(move |_, _, cx| {
                if let Some(v) = view_e.upgrade() {
                    v.update(cx, |v, cx| {
                        let t = match v.grid_cell(tab, r, c).0 {
                            Cell::Text(s) => s,
                            _ => String::new(),
                        };
                        if let Some(g) = v.grid_state(tab) {
                            g.start_edit(r, c, t);
                        }
                        cx.notify();
                    });
                }
            });
            menu = menu
                .separator()
                .item(start)
                .item(item(rows_label("Set NULL", "Set NULL in # rows"), |r, c, _| GridEvent::SetNull { row: r, col: c }))
                .item(item(rows_label("Set empty", "Set empty in # rows"), |r, c, _| GridEvent::SetEmpty { row: r, col: c }))
                .separator()
                .item(item(rows_label("Duplicate row", "Duplicate # rows"), |r, _, _| GridEvent::DuplicateRow(r)))
                .item(item(rows_label("Delete row", "Delete # rows"), |r, _, _| GridEvent::DeleteRow(r)).danger());
        }
        let _ = th;
        menu
    }

    pub fn focus_grid(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.grid_focus.focus(window, cx);
    }

    /// Creates, keeps or drops the inline editor so it matches the grid's edit.
    fn sync_grid_editor(&mut self, tab: u64, window: &mut Window, cx: &mut Context<Self>) {
        let want = self.grid_state(tab).and_then(|g| g.editing.as_ref().map(|(r, c, text)| (*r, *c, text.clone())));
        match (want, &self.grid_edit) {
            (Some((r, c, _)), Some(e)) if e.tab == tab && e.row == r && e.col == c => {}
            (Some((r, c, text)), _) => {
                let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
                let sub = cx.subscribe_in(&input, window, move |this, input, ev: &InputEvent, window, cx| match ev {
                    InputEvent::PressEnter { .. } => {
                        let v = input.read(cx).value().to_string();
                        this.finish_grid_edit(Some(v), window, cx);
                    }
                    InputEvent::Blur => {
                        let v = input.read(cx).value().to_string();
                        this.finish_grid_edit(Some(v), window, cx);
                    }
                    _ => {}
                });
                input.update(cx, |i, cx| {
                    i.focus(window, cx);
                    i.select_all(window, cx);
                });
                self.grid_edit = Some(GridEdit { tab, row: r, col: c, input, _sub: sub });
            }
            (None, Some(e)) if e.tab == tab => self.grid_edit = None,
            _ => {}
        }
    }

    /// Ends the edit in place: `Some(text)` keeps it, `None` (Escape) throws it away.
    pub fn finish_grid_edit(&mut self, value: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.grid_edit.take() else { return };
        let tab = e.tab;
        let mut ev = None;
        if let Some(g) = self.grid_state(tab) {
            let Some((_, col, _)) = g.editing.take() else { return };
            // leaving a cell unchanged is not an edit (and keeps NULLs as NULL)
            if let Some(v) = value.filter(|v| *v != g.edit_orig) {
                ev = Some(GridEvent::Commit { rows: std::mem::take(&mut g.edit_rows), col, value: v });
            }
        }
        if let Some(ev) = ev {
            self.handle_grid_event(tab, ev, window, cx);
        }
        self.focus_grid(window, cx);
        cx.notify();
    }

    pub fn commit_grid_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = &self.grid_edit {
            let v = e.input.read(cx).value().to_string();
            self.finish_grid_edit(Some(v), window, cx);
        }
    }

    /// Fits column `i` to its header and the first line of every cell.
    fn autofit_column(&mut self, tab: u64, i: usize, cx: &mut Context<Self>) {
        let (name, numeric, type_name, link, n) = match self.ws.tabs.iter().find(|t| t.id == tab).map(|t| &t.kind) {
            Some(TabKind::Table(t)) => {
                let Some(name) = t.result.columns.get(i).cloned() else { return };
                let ty = t.meta.type_of(&name).to_string();
                let link = t.meta.references.iter().any(|f| f.columns.contains(&name));
                (name, crate::ui::state::is_numeric_type(&ty), ty, link, t.row_count())
            }
            Some(TabKind::Query(q)) => {
                let Some(res) = q.results.get(q.active_result) else { return };
                let Some(name) = res.columns.get(i).cloned() else { return };
                (name, false, String::new(), false, res.rows.len())
            }
            _ => return,
        };
        // an estimate from character counts: close enough to fit, and cheap for thousands of rows
        let char_w = |s: &str, mono: bool| s.chars().count() as f32 * if mono { 7.3 } else { 7.0 };
        let mut w = char_w(&name, false) + 20.0;
        if !type_name.is_empty() {
            w += 6.0 + short_type(&type_name).chars().count() as f32 * 6.1;
        }
        for r in 0..n.min(5000) {
            let cw = match self.grid_cell(tab, r, i).0 {
                Cell::Null => 26.0,
                Cell::Default => 44.0,
                Cell::Text(s) => char_w(&shown(&s), numeric),
            } + 22.0
                + if link { LINK_W - 8.0 } else { 0.0 };
            w = w.max(cw);
        }
        if let Some(g) = self.grid_state(tab) {
            g.widths.insert(name, w.clamp(MIN_WIDTH, MAX_WIDTH).ceil());
        }
        cx.notify();
    }

    /// Sends a grid's event to the code of its tab.
    pub fn handle_grid_event(&mut self, tab: u64, ev: GridEvent, window: &mut Window, cx: &mut Context<Self>) {
        match self.ws.tabs.iter().find(|t| t.id == tab).map(|t| &t.kind) {
            Some(TabKind::Table(_)) => self.table_grid_event(tab, ev, window, cx),
            Some(TabKind::Query(_)) => self.query_grid_event(tab, ev, window, cx),
            _ => {}
        }
        cx.notify();
    }

    /// The selection changed: the details panel shows the new rows.
    pub fn on_grid_selection(&mut self, _tab: u64, _cx: &mut Context<Self>) {}

    /// What a table tab's grid does.
    fn table_grid_event(&mut self, id: u64, ev: GridEvent, _window: &mut Window, cx: &mut Context<Self>) {
        use crate::sql::{Filter, FilterOp};
        use crate::ui::state::{Act, TabKind};
        let mut acts = Vec::new();
        {
            let Some(TabKind::Table(t)) = self.ws.tab_mut(id).map(|t| &mut t.kind) else { return };
            match ev {
                GridEvent::SortBy(c) => {
                    let name = t.result.columns[c].clone();
                    t.sort = match &t.sort {
                        Some((s, true)) if *s == name => Some((name, false)),
                        Some((s, false)) if *s == name => None,
                        _ => Some((name, true)),
                    };
                    t.offset = 0;
                    acts.push(Act::LoadData(id));
                }
                GridEvent::Commit { rows, col, value } => {
                    let rows: Vec<usize> = rows.into_iter().filter(|&r| t.cell(r, col).0 != Cell::Text(value.clone())).collect();
                    t.set_values(&rows, col, Some(value));
                }
                GridEvent::SetNull { row, col } => {
                    let rows = t.grid.targets(row, t.row_count());
                    t.set_values(&rows, col, None);
                }
                GridEvent::SetEmpty { row, col } => {
                    let rows = t.grid.targets(row, t.row_count());
                    t.set_values(&rows, col, Some(String::new()));
                }
                GridEvent::DeleteRow(r) => {
                    let rows = t.grid.targets(r, t.row_count());
                    t.toggle_delete_rows(&rows);
                }
                GridEvent::DuplicateRow(r) => {
                    let rows = t.grid.targets(r, t.row_count());
                    t.duplicate_rows(&rows);
                }
                GridEvent::CopyCell(r, c) => acts.push(Act::Copy(cell_text(&t.cell(r, c).0))),
                GridEvent::CopyRow(r) => acts.push(Act::Copy(t.rows_tsv(&t.grid.targets(r, t.row_count())))),
                GridEvent::CopyRowInsert(r) => {
                    let rows = t.grid.targets(r, t.row_count());
                    acts.push(Act::Copy(rows.iter().map(|&r| t.row_as_insert(r)).collect::<Vec<_>>().join("\n")));
                }
                GridEvent::QuickFilter { col, value } => {
                    let name = t.result.columns[col].clone();
                    t.filters = vec![match value {
                        Cell::Null | Cell::Default => Filter { column: name, op: FilterOp::IsNull, ..Default::default() },
                        Cell::Text(v) => Filter { column: name, op: FilterOp::Eq, value: v, ..Default::default() },
                    }];
                    t.show_filters = true;
                    t.offset = 0;
                    acts.push(Act::LoadData(id));
                }
                GridEvent::Follow { row, col } => {
                    let name = &t.result.columns[col];
                    if let Some(fk) = t.meta.references.iter().find(|f| f.columns.contains(name)) {
                        match t.link_filters(row, fk) {
                            Some(filters) => acts.push(Act::Follow { from: id, schema: fk.schema.clone(), table: fk.table.clone(), filters }),
                            None => acts.push(Act::Toast(format!("Part of the key to {} is NULL, so it points to no row", fk.table), true)),
                        }
                    }
                }
                GridEvent::Activate(_) | GridEvent::RowMenu { .. } => {}
            }
        }
        self.apply(acts, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd() -> Mods {
        Mods { command: true, shift: false }
    }
    fn shift() -> Mods {
        Mods { command: false, shift: true }
    }

    #[core::prelude::v1::test]
    fn click_modifiers_build_the_selection() {
        let mut g = GridState::default();
        g.click(2, Mods::default());
        g.click(5, shift());
        assert_eq!(g.selected_rows(100), vec![2, 3, 4, 5]);
        g.click(9, cmd());
        assert_eq!(g.selected_rows(100), vec![2, 3, 4, 5, 9]);
        // ⇧ after ⌘ ranges from the ⌘-clicked row
        g.click(7, shift());
        assert_eq!(g.selected_rows(100), vec![7, 8, 9]);
        // ⌘-clicking the focused row takes it out and moves focus to a neighbor
        g.click(7, cmd());
        assert_eq!(g.selected_rows(100), vec![8, 9]);
        assert!(g.multi());
        g.collapse();
        assert_eq!(g.selected_rows(100), vec![g.row.unwrap()]);
    }

    #[core::prelude::v1::test]
    fn moving_the_cursor_directly_falls_back_to_one_row() {
        let mut g = GridState::default();
        g.select_all(4);
        assert!(g.multi());
        g.row = None;
        assert!(g.selected_rows(4).is_empty());
        g.row = Some(10);
        assert_eq!(g.selected_rows(20), vec![10]);
        assert!(!g.multi());
    }

    #[core::prelude::v1::test]
    fn an_edit_started_in_a_selection_targets_every_selected_row() {
        let mut g = GridState::default();
        g.select_all(3);
        g.start_edit(1, 0, "a".into());
        assert_eq!(g.edit_rows, vec![0, 1, 2]);
        g.select_one(1);
        g.start_edit(1, 0, "a".into());
        assert_eq!(g.edit_rows, vec![1]);
    }

    #[core::prelude::v1::test]
    fn reset_keeps_widths() {
        let mut g = GridState::default();
        g.widths.insert("a".into(), 120.0);
        g.select_one(3);
        g.reset();
        assert_eq!(g.row, None);
        assert_eq!(g.widths.get("a"), Some(&120.0));
    }
}

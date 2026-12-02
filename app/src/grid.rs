//! Spreadsheet-like grid for rows: selection, inline editing, sorting and a cell menu.

use crate::theme::{paint_icon, Icon, Theme};
use eframe::egui::{self, Align, Align2, CornerRadius, FontId, Key, Layout, Rect, RichText, Sense, Stroke, StrokeKind, TextEdit};
use egui_extras::{Column, TableBuilder};
use std::collections::BTreeSet;

#[derive(Clone, PartialEq)]
pub enum Cell {
    Null,
    Default,
    Text(String),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mark {
    Normal,
    Modified,
    Deleted,
    New,
}

pub struct GridCol {
    pub name: String,
    pub type_name: String,
    /// Some(true) ascending, Some(false) descending.
    pub sort: Option<bool>,
    pub numeric: bool,
    /// The table this column's foreign key points to: its values get a link arrow.
    pub link: Option<String>,
}

/// Selection: `row` is the focused row (the cursor) and `sel` the selected rows. `sel`
/// only counts while it contains `row`; code that just moves `row` elsewhere therefore
/// falls back to a single-row selection without having to clear `sel`.
#[derive(Default)]
pub struct GridState {
    pub row: Option<usize>,
    pub col: Option<usize>,
    pub sel: BTreeSet<usize>,
    anchor: Option<usize>,
    pub editing: Option<(usize, usize, String)>,
    /// Text the edit started with, and the rows it will be written to.
    edit_orig: String,
    edit_rows: Vec<usize>,
    edit_focus_set: bool,
    pub scroll_to: Option<usize>,
}

impl GridState {
    pub fn reset(&mut self) {
        *self = GridState::default();
    }
    /// Starts editing a cell. With several rows selected (and `row` among them) the
    /// committed value goes to this column in every selected row.
    pub fn start_edit(&mut self, row: usize, col: usize, text: String) {
        self.edit_rows = if self.multi() && self.sel.contains(&row) { self.sel.iter().copied().collect() } else { vec![row] };
        self.edit_orig = text.clone();
        self.editing = Some((row, col, text));
        self.edit_focus_set = false;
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

    fn click(&mut self, r: usize, m: egui::Modifiers) {
        if m.shift {
            self.extend_to(r);
        } else if m.command {
            self.toggle_row(r);
        } else {
            self.select_one(r);
        }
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
    /// Entry `item` of `Grid::row_menu`, chosen for `row`.
    RowMenu { row: usize, item: usize },
}

pub struct Grid<'a> {
    pub id: &'a str,
    pub columns: &'a [GridCol],
    pub n_rows: usize,
    pub editable: bool,
    pub row_numbers: bool,
    pub first_row_number: u64,
    /// Replaces the usual right-click menu (after "Copy cell value"). Entries starting
    /// with "!" are destructive and shown in red, without the "!".
    pub row_menu: &'a [&'a str],
}

impl<'a> Grid<'a> {
    pub fn show(
        self,
        ui: &mut egui::Ui,
        theme: &Theme,
        state: &mut GridState,
        cell: &dyn Fn(usize, usize) -> (Cell, Mark),
    ) -> Vec<GridEvent> {
        let mut events = Vec::new();
        let row_h = theme.row_height;
        let font = FontId::proportional(theme.data_font);
        let mono = FontId::monospace(theme.data_font - 0.5);
        let editable = self.editable;

        // Column widths live in memory per grid, keyed by column name, so they survive
        // reloads and paging. Each header has its own drag handle on its right edge;
        // double-clicking the handle fits the column to its content, like a spreadsheet.
        let widths_id = egui::Id::new(("grid-widths", self.id));
        let mut widths: std::collections::HashMap<String, f32> =
            ui.data(|d| d.get_temp(widths_id)).unwrap_or_default();
        let current: Vec<f32> = self
            .columns
            .iter()
            .map(|c| *widths.entry(c.name.clone()).or_insert_with(|| default_width(c)))
            .collect();
        let mut resize: Option<(usize, f32)> = None;
        let mut autofit: Option<usize> = None;

        ui.push_id(self.id, |ui| {
            // No drawing outside a cell or the scrolled body: otherwise rows peek a few
            // pixels over the header while scrolling.
            ui.visuals_mut().clip_rect_margin = 0.0;
            egui::ScrollArea::horizontal().id_salt((self.id, "h")).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                let mut tb = TableBuilder::new(ui)
                    .id_salt(self.id)
                    .striped(theme.striped)
                    .resizable(false)
                    .sense(Sense::click())
                    .cell_layout(Layout::left_to_right(Align::Center))
                    .min_scrolled_height(0.0)
                    .max_scroll_height(f32::INFINITY)
                    .auto_shrink([false, false]);
                if let Some(r) = state.scroll_to.take() {
                    tb = tb.scroll_to_row(r, None);
                }
                // Testing aid: TABLEMUX_TEST_SCROLL=<points> starts the rows scrolled that far.
                if let Some(off) = std::env::var("TABLEMUX_TEST_SCROLL").ok().and_then(|v| v.parse::<f32>().ok()) {
                    tb = tb.vertical_scroll_offset(off);
                }
                if self.row_numbers {
                    tb = tb.column(Column::exact(52.0));
                }
                for w in &current {
                    tb = tb.column(Column::exact(*w).clip(true));
                }
                tb = tb.column(Column::remainder().at_least(10.0));

                let header_h = row_h + 8.0;
                tb.header(header_h, |mut h| {
                    let paint_head = |ui: &mut egui::Ui| {
                        let rect = ui.max_rect().expand2(egui::vec2(0.0, 0.0));
                        ui.painter().rect_filled(rect, 0.0, theme.header_bg);
                        ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0_f32, theme.grid_line));
                        rect
                    };
                    if self.row_numbers {
                        h.col(|ui| {
                            let r = paint_head(ui);
                            ui.painter().vline(r.right() - 0.5, r.y_range(), Stroke::new(1.0_f32, theme.grid_line_soft));
                        });
                    }
                    for (i, c) in self.columns.iter().enumerate() {
                        h.col(|ui| {
                            let rect = paint_head(ui);
                            ui.painter().vline(rect.right() - 0.5, rect.shrink2(egui::vec2(0.0, 8.0)).y_range(), Stroke::new(1.0_f32, theme.grid_line));
                            let resp = ui.interact(rect, ui.id().with(("head", i)), Sense::click());
                            if resp.hovered() {
                                ui.painter().rect_filled(rect, 0.0, theme.hover);
                            }
                            let name_g = ui.painter().layout_no_wrap(c.name.clone(), FontId::proportional(theme.data_font), theme.text);
                            let mut x = rect.left() + 10.0;
                            let y = rect.center().y;
                            let clip = ui.painter().with_clip_rect(rect.shrink2(egui::vec2(4.0, 0.0)));
                            clip.galley(egui::pos2(x, y - name_g.size().y / 2.0), name_g.clone(), theme.text);
                            x += name_g.size().x + 6.0;
                            if !c.type_name.is_empty() {
                                let short: String = short_type(&c.type_name);
                                clip.text(egui::pos2(x, y + 0.5), Align2::LEFT_CENTER, short, FontId::monospace(10.0), theme.faint);
                            }
                            if let Some(asc) = c.sort {
                                let ic = egui::pos2(rect.right() - 14.0, y);
                                ui.painter().rect_filled(Rect::from_center_size(ic, egui::vec2(18.0, 18.0)), CornerRadius::same(5), theme.accent_soft);
                                let st = Stroke::new(1.5_f32, theme.accent);
                                let d = if asc { -1.0 } else { 1.0 };
                                ui.painter().line_segment([ic + egui::vec2(-3.5, -1.8 * d), ic + egui::vec2(0.0, 1.8 * d)], st);
                                ui.painter().line_segment([ic + egui::vec2(0.0, 1.8 * d), ic + egui::vec2(3.5, -1.8 * d)], st);
                            }
                            let resp = resp.on_hover_text(format!("{}  ·  {}\nClick to sort", c.name, if c.type_name.is_empty() { "—" } else { &c.type_name }));
                            if resp.clicked() {
                                events.push(GridEvent::SortBy(i));
                            }
                            // the divider on the right edge: drag to resize, double-click to fit
                            let handle = Rect::from_min_max(egui::pos2(rect.right() - 6.0, rect.top()), egui::pos2(rect.right() + 1.0, rect.bottom()));
                            let h_resp = ui.interact(handle, ui.id().with(("col-resize", i)), Sense::click_and_drag());
                            if h_resp.hovered() || h_resp.dragged() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                                ui.painter().vline(rect.right() - 1.0, rect.y_range(), Stroke::new(2.0_f32, theme.accent));
                            }
                            if h_resp.dragged() {
                                let dx = h_resp.drag_delta().x;
                                if dx != 0.0 {
                                    resize = Some((i, (current[i] + dx).clamp(MIN_WIDTH, MAX_WIDTH)));
                                }
                            }
                            if h_resp.double_clicked() {
                                autofit = Some(i);
                            }
                        });
                    }
                    h.col(|ui| {
                        paint_head(ui);
                    });
                })
                .body(|body| {
                    body.rows(row_h, self.n_rows, |mut row| {
                        let r = row.index();
                        let selected_row = state.is_selected(r);
                        row.set_selected(selected_row);
                        if self.row_numbers {
                            let (_, resp) = row.col(|ui| {
                                let rect = ui.max_rect();
                                ui.painter().vline(rect.right() - 0.5, rect.y_range(), Stroke::new(1.0_f32, theme.grid_line_soft));
                                if selected_row {
                                    ui.painter().rect_filled(
                                        Rect::from_min_size(rect.min, egui::vec2(2.5, rect.height())),
                                        0.0,
                                        theme.accent,
                                    );
                                }
                                ui.painter().text(
                                    egui::pos2(rect.right() - 10.0, rect.center().y),
                                    Align2::RIGHT_CENTER,
                                    format!("{}", self.first_row_number + r as u64 + 1),
                                    FontId::monospace(10.5),
                                    if selected_row { theme.accent } else { theme.faint },
                                );
                            });
                            if resp.clicked() {
                                state.click(r, resp.ctx.input(|i| i.modifiers));
                                state.col = None;
                            }
                        }
                        for c in 0..self.columns.len() {
                            let (value, mark) = cell(r, c);
                            let mut commit: Option<String> = None;
                            let mut cancel = false;
                            let (_, resp) = row.col(|ui| {
                                let rect = ui.max_rect();
                                let bg = match mark {
                                    Mark::Normal => None,
                                    Mark::Modified => Some(theme.modified),
                                    Mark::Deleted => Some(theme.deleted),
                                    Mark::New => Some(theme.added),
                                };
                                if let Some(bg) = bg {
                                    ui.painter().rect_filled(rect, 0.0, bg);
                                }
                                if mark == Mark::Modified {
                                    ui.painter().rect_filled(Rect::from_min_size(rect.min, egui::vec2(2.0, rect.height())), 0.0, theme.warning);
                                }
                                ui.painter().vline(rect.right() - 0.5, rect.y_range(), Stroke::new(1.0_f32, theme.grid_line_soft));
                                if state.row == Some(r) && state.col == Some(c) && state.editing.is_none() {
                                    ui.painter().rect_stroke(
                                        rect.shrink(1.0),
                                        CornerRadius::same(3),
                                        Stroke::new(1.5_f32, theme.accent),
                                        StrokeKind::Inside,
                                    );
                                }
                                let is_editing = matches!(&state.editing, Some((er, ec, _)) if *er == r && *ec == c);
                                // Editing with several rows selected changes this column in all of them.
                                let bulk_target = !is_editing
                                    && matches!(&state.editing, Some((_, ec, _)) if *ec == c)
                                    && state.edit_rows.len() > 1
                                    && state.edit_rows.contains(&r);
                                if bulk_target {
                                    ui.painter().rect_stroke(rect.shrink(1.0), CornerRadius::same(3), Stroke::new(1.0_f32, theme.accent), StrokeKind::Inside);
                                }
                                if is_editing {
                                    if let Some((_, _, buf)) = &mut state.editing {
                                        ui.painter().rect_filled(rect, 0.0, theme.input_bg);
                                        ui.painter().rect_stroke(rect.shrink(1.0), CornerRadius::same(3), Stroke::new(1.5_f32, theme.accent), StrokeKind::Inside);
                                        let te = ui.add(
                                            TextEdit::singleline(buf)
                                                .font(font.clone())
                                                .frame(false)
                                                .desired_width(f32::INFINITY)
                                                .margin(egui::vec2(10.0, 2.0)),
                                        );
                                        if !state.edit_focus_set {
                                            te.request_focus();
                                            state.edit_focus_set = true;
                                        }
                                        if te.lost_focus() {
                                            if ui.input(|i| i.key_pressed(Key::Escape)) {
                                                cancel = true;
                                            } else {
                                                commit = Some(buf.clone());
                                            }
                                        }
                                    }
                                } else {
                                    let numeric = self.columns[c].numeric;
                                    let deleted = mark == Mark::Deleted;
                                    match &value {
                                        Cell::Null | Cell::Default => {
                                            let label = if value == Cell::Null { "NULL" } else { "DEFAULT" };
                                            let pos = if numeric {
                                                egui::pos2(rect.right() - 10.0, rect.center().y)
                                            } else {
                                                egui::pos2(rect.left() + 10.0, rect.center().y)
                                            };
                                            ui.painter().text(
                                                pos,
                                                if numeric { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER },
                                                label,
                                                FontId::monospace(10.0),
                                                theme.null_text,
                                            );
                                        }
                                        Cell::Text(s) => {
                                            let first = s.lines().next().unwrap_or("");
                                            let mut t: String = first.chars().take(300).collect();
                                            if t.len() < s.len() {
                                                t.push('…');
                                            }
                                            let color = if deleted { theme.faint } else { theme.text };
                                            let mut rt = RichText::new(t).font(if numeric { mono.clone() } else { font.clone() }).color(color);
                                            if deleted {
                                                rt = rt.strikethrough();
                                            }
                                            // Foreign-key values end in an arrow that opens the row they point to.
                                            let link = self.columns[c].link.as_deref().filter(|_| !deleted);
                                            let text_rect = if link.is_some() { rect.with_max_x(rect.right() - LINK_W) } else { rect };
                                            ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect).layout(Layout::left_to_right(Align::Center)), |ui| {
                                                if numeric {
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        ui.add_space(if link.is_some() { 2.0 } else { 10.0 });
                                                        ui.add(egui::Label::new(rt).truncate().selectable(false));
                                                    });
                                                } else {
                                                    ui.add_space(10.0);
                                                    ui.add(egui::Label::new(rt).truncate().selectable(false));
                                                }
                                            });
                                            if let Some(target) = link {
                                                let ar = Rect::from_center_size(egui::pos2(rect.right() - LINK_W / 2.0 - 1.0, rect.center().y), egui::vec2(18.0, 18.0));
                                                let a = ui.interact(ar, ui.id().with("link"), Sense::click());
                                                if a.hovered() {
                                                    ui.painter().rect_filled(ar, CornerRadius::same(4), theme.accent_soft);
                                                }
                                                let color = if a.hovered() || selected_row { theme.accent } else { theme.faint };
                                                paint_icon(ui.painter(), ar.shrink(3.0), Icon::ArrowRight, color);
                                                let a = a.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("Open the row in {target}"));
                                                if a.clicked() {
                                                    events.push(GridEvent::Follow { row: r, col: c });
                                                }
                                            }
                                        }
                                    }
                                }
                            });
                            if let Some(v) = commit {
                                state.editing = None;
                                // Leaving a cell unchanged is not an edit (and keeps NULLs as NULL).
                                if v != state.edit_orig {
                                    events.push(GridEvent::Commit { rows: std::mem::take(&mut state.edit_rows), col: c, value: v });
                                }
                            }
                            if cancel {
                                state.editing = None;
                            }
                            if resp.clicked() {
                                state.click(r, resp.ctx.input(|i| i.modifiers));
                                state.col = Some(c);
                            } else if resp.secondary_clicked() {
                                // Right-clicking inside the selection keeps it, so the menu acts on all of it.
                                if state.multi() && state.is_selected(r) {
                                    state.row = Some(r);
                                } else {
                                    state.select_one(r);
                                }
                                state.col = Some(c);
                            }
                            if resp.double_clicked() && !editable {
                                events.push(GridEvent::Activate(r));
                            }
                            if resp.double_clicked() && editable && mark != Mark::Deleted {
                                let t = match &value {
                                    Cell::Text(s) => s.clone(),
                                    _ => String::new(),
                                };
                                state.start_edit(r, c, t);
                            }
                            let n_sel = if state.multi() && state.is_selected(r) { state.sel.len() } else { 1 };
                            let rows_label = |one: &str, many: &str| if n_sel > 1 { many.replace('#', &n_sel.to_string()) } else { one.to_string() };
                            resp.context_menu(|ui| {
                                ui.set_min_width(210.0);
                                if ui.button("Copy cell value").clicked() {
                                    events.push(GridEvent::CopyCell(r, c));
                                    ui.close_menu();
                                }
                                if !self.row_menu.is_empty() {
                                    ui.separator();
                                    for (i, item) in self.row_menu.iter().enumerate() {
                                        let text = match item.strip_prefix('!') {
                                            Some(t) => RichText::new(t).color(theme.error),
                                            None => RichText::new(*item),
                                        };
                                        if ui.button(text).clicked() {
                                            events.push(GridEvent::RowMenu { row: r, item: i });
                                            ui.close_menu();
                                        }
                                    }
                                    return;
                                }
                                if ui.button(rows_label("Copy row", "Copy # rows")).clicked() {
                                    events.push(GridEvent::CopyRow(r));
                                    ui.close_menu();
                                }
                                if ui.button(rows_label("Copy row as INSERT", "Copy # rows as INSERT")).clicked() {
                                    events.push(GridEvent::CopyRowInsert(r));
                                    ui.close_menu();
                                }
                                if ui.button("Filter by this value").clicked() {
                                    events.push(GridEvent::QuickFilter { col: c, value: value.clone() });
                                    ui.close_menu();
                                }
                                if let (Some(target), Cell::Text(_)) = (&self.columns[c].link, &value) {
                                    if ui.button(format!("Open the row in {target}")).clicked() {
                                        events.push(GridEvent::Follow { row: r, col: c });
                                        ui.close_menu();
                                    }
                                }
                                if editable {
                                    ui.separator();
                                    let edit_label = if n_sel > 1 { format!("Edit cell in {n_sel} rows") } else { "Edit cell".to_string() };
                                    if ui.button(edit_label).clicked() {
                                        let t = match &value {
                                            Cell::Text(s) => s.clone(),
                                            _ => String::new(),
                                        };
                                        state.start_edit(r, c, t);
                                        ui.close_menu();
                                    }
                                    if ui.button(rows_label("Set NULL", "Set NULL in # rows")).clicked() {
                                        events.push(GridEvent::SetNull { row: r, col: c });
                                        ui.close_menu();
                                    }
                                    if ui.button(rows_label("Set empty", "Set empty in # rows")).clicked() {
                                        events.push(GridEvent::SetEmpty { row: r, col: c });
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if ui.button(rows_label("Duplicate row", "Duplicate # rows")).clicked() {
                                        events.push(GridEvent::DuplicateRow(r));
                                        ui.close_menu();
                                    }
                                    if ui.button(RichText::new(rows_label("Delete row", "Delete # rows")).color(theme.error)).clicked() {
                                        events.push(GridEvent::DeleteRow(r));
                                        ui.close_menu();
                                    }
                                }
                            });
                        }
                        row.col(|_| {});
                    });
                });
            });
        });

        if let Some((i, w)) = resize {
            widths.insert(self.columns[i].name.clone(), w);
        }
        // Testing aid: TABLEMUX_TEST_AUTOFIT fits every column, as if each divider was double-clicked.
        if std::env::var_os("TABLEMUX_TEST_AUTOFIT").is_some() {
            for i in 0..self.columns.len() {
                let w = self.fit_width(ui, theme, i, cell);
                widths.insert(self.columns[i].name.clone(), w);
            }
        }
        if let Some(i) = autofit {
            let w = self.fit_width(ui, theme, i, cell);
            widths.insert(self.columns[i].name.clone(), w);
        }
        ui.data_mut(|d| d.insert_temp(widths_id, widths));
        events
    }

    /// The width that shows column `c`'s header and every cell (first line, up to the
    /// same 300 characters the grid shows) without cutting them off.
    fn fit_width(&self, ui: &egui::Ui, theme: &Theme, c: usize, cell: &dyn Fn(usize, usize) -> (Cell, Mark)) -> f32 {
        let col = &self.columns[c];
        let font = FontId::proportional(theme.data_font);
        let mono = FontId::monospace(theme.data_font - 0.5);
        let measure = |text: &str, f: &FontId| ui.painter().layout_no_wrap(text.to_string(), f.clone(), theme.text).size().x;
        let mut w = measure(&col.name, &font) + 20.0;
        if !col.type_name.is_empty() {
            w += 6.0 + measure(&short_type(&col.type_name), &FontId::monospace(10.0));
        }
        if col.sort.is_some() {
            w += 24.0;
        }
        for r in 0..self.n_rows.min(5000) {
            let cw = match cell(r, c).0 {
                Cell::Null => measure("NULL", &FontId::monospace(10.0)),
                Cell::Default => measure("DEFAULT", &FontId::monospace(10.0)),
                Cell::Text(s) => {
                    let first: String = s.lines().next().unwrap_or("").chars().take(300).collect();
                    measure(&first, if col.numeric { &mono } else { &font })
                }
            } + 22.0
                + if col.link.is_some() { LINK_W - 8.0 } else { 0.0 };
            w = w.max(cw);
        }
        w.clamp(MIN_WIDTH, MAX_WIDTH).ceil()
    }
}

const MIN_WIDTH: f32 = 44.0;
/// Room at the right of a foreign-key cell for its link arrow.
const LINK_W: f32 = 22.0;
const MAX_WIDTH: f32 = 900.0;

fn default_width(c: &GridCol) -> f32 {
    let chars = c.name.chars().count() as f32 + c.type_name.chars().count().min(14) as f32 * 0.75;
    (chars * 7.2 + 44.0).clamp(90.0, 260.0)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd() -> egui::Modifiers {
        egui::Modifiers { command: true, mac_cmd: true, ..Default::default() }
    }

    #[test]
    fn click_modifiers_build_the_selection() {
        let mut g = GridState::default();
        g.click(2, egui::Modifiers::NONE);
        g.click(5, egui::Modifiers::SHIFT);
        assert_eq!(g.selected_rows(100), vec![2, 3, 4, 5]);
        g.click(9, cmd());
        assert_eq!(g.selected_rows(100), vec![2, 3, 4, 5, 9]);
        // ⇧ after ⌘ ranges from the ⌘-clicked row
        g.click(7, egui::Modifiers::SHIFT);
        assert_eq!(g.selected_rows(100), vec![7, 8, 9]);
        // ⌘-clicking the focused row takes it out and moves focus to a neighbour
        g.click(7, cmd());
        assert_eq!(g.selected_rows(100), vec![8, 9]);
        assert!(g.multi());
        g.collapse();
        assert_eq!(g.selected_rows(100), vec![g.row.unwrap()]);
    }

    #[test]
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

    #[test]
    fn an_edit_started_in_a_selection_targets_every_selected_row() {
        let mut g = GridState::default();
        g.select_all(3);
        g.start_edit(1, 0, "a".into());
        assert_eq!(g.edit_rows, vec![0, 1, 2]);
        g.select_one(1);
        g.start_edit(1, 0, "a".into());
        assert_eq!(g.edit_rows, vec![1]);
    }
}

//! Spreadsheet-like grid for rows: selection, inline editing, sorting and a cell menu.

use crate::theme::Theme;
use eframe::egui::{self, Align, Key, Layout, RichText, Sense, TextEdit};
use egui_extras::{Column, TableBuilder};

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
}

#[derive(Default)]
pub struct GridState {
    pub row: Option<usize>,
    pub col: Option<usize>,
    pub editing: Option<(usize, usize, String)>,
    edit_focus_set: bool,
    pub scroll_to: Option<usize>,
}

impl GridState {
    pub fn reset(&mut self) {
        *self = GridState::default();
    }
    pub fn start_edit(&mut self, row: usize, col: usize, text: String) {
        self.editing = Some((row, col, text));
        self.edit_focus_set = false;
    }
}

pub enum GridEvent {
    SortBy(usize),
    Commit { row: usize, col: usize, value: String },
    SetNull { row: usize, col: usize },
    SetEmpty { row: usize, col: usize },
    DeleteRow(usize),
    DuplicateRow(usize),
    CopyCell(usize, usize),
    CopyRow(usize),
    CopyRowInsert(usize),
    QuickFilter { col: usize, value: Cell },
}

pub struct Grid<'a> {
    pub id: &'a str,
    pub columns: &'a [GridCol],
    pub n_rows: usize,
    pub editable: bool,
    pub row_numbers: bool,
    pub first_row_number: u64,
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
        let font = egui::FontId::proportional(theme.data_font);
        let editable = self.editable;

        ui.push_id(self.id, |ui| {
        egui::ScrollArea::horizontal()
            .id_salt((self.id, "h"))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                let mut tb = TableBuilder::new(ui)
                    .id_salt(self.id)
                    .striped(theme.striped)
                    .resizable(true)
                    .sense(Sense::click())
                    .cell_layout(Layout::left_to_right(Align::Center))
                    .min_scrolled_height(0.0)
                    .max_scroll_height(f32::INFINITY)
                    .auto_shrink([false, false]);
                if let Some(r) = state.scroll_to.take() {
                    tb = tb.scroll_to_row(r, None);
                }
                if self.row_numbers {
                    tb = tb.column(Column::exact(46.0));
                }
                for c in self.columns {
                    let w = (c.name.len() as f32 * 7.5 + 40.0).clamp(80.0, 220.0);
                    tb = tb.column(Column::initial(w).at_least(36.0).clip(true));
                }
                tb = tb.column(Column::remainder().at_least(10.0));

                tb.header(theme.row_height + 2.0, |mut h| {
                    if self.row_numbers {
                        h.col(|ui| {
                            ui.painter().rect_filled(ui.max_rect(), 0.0, theme.header_bg);
                        });
                    }
                    for (i, c) in self.columns.iter().enumerate() {
                        h.col(|ui| {
                            let rect = ui.max_rect();
                            ui.painter().rect_filled(rect, 0.0, theme.header_bg);
                            ui.painter().vline(rect.right(), rect.y_range(), egui::Stroke::new(1.0_f32, theme.grid_line));
                            ui.add_space(6.0);
                            let arrow = match c.sort {
                                Some(true) => " ▲",
                                Some(false) => " ▼",
                                None => "",
                            };
                            let resp = ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(format!("{}{}", c.name, arrow))
                                            .font(font.clone())
                                            .strong()
                                            .color(theme.text),
                                    )
                                    .sense(Sense::click())
                                    .truncate(),
                                )
                                .on_hover_text(format!("{}\n{}\nClick to sort", c.name, c.type_name));
                            if resp.clicked() {
                                events.push(GridEvent::SortBy(i));
                            }
                        });
                    }
                    h.col(|ui| {
                        ui.painter().rect_filled(ui.max_rect(), 0.0, theme.header_bg);
                    });
                })
                .body(|body| {
                    body.rows(row_h, self.n_rows, |mut row| {
                        let r = row.index();
                        row.set_selected(state.row == Some(r));
                        if self.row_numbers {
                            let (_, resp) = row.col(|ui| {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(format!("{}", self.first_row_number + r as u64 + 1))
                                            .font(font.clone())
                                            .color(theme.muted),
                                    );
                                });
                            });
                            if resp.clicked() {
                                state.row = Some(r);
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
                                if state.row == Some(r) && state.col == Some(c) && state.editing.is_none() {
                                    ui.painter().rect_stroke(
                                        rect.shrink(1.0),
                                        0.0,
                                        egui::Stroke::new(1.5_f32, theme.accent),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                                ui.painter().vline(
                                    rect.right(),
                                    rect.y_range(),
                                    egui::Stroke::new(1.0_f32, theme.grid_line_soft),
                                );
                                let is_editing = matches!(&state.editing, Some((er, ec, _)) if *er == r && *ec == c);
                                if is_editing {
                                    if let Some((_, _, buf)) = &mut state.editing {
                                        let te = ui.add(
                                            TextEdit::singleline(buf)
                                                .font(font.clone())
                                                .desired_width(f32::INFINITY)
                                                .margin(egui::vec2(4.0, 2.0)),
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
                                    ui.add_space(6.0);
                                    let numeric = self.columns[c].numeric;
                                    let (text, color, italic) = match &value {
                                        Cell::Null => ("NULL".to_string(), theme.null_text, false),
                                        Cell::Default => ("DEFAULT".to_string(), theme.null_text, true),
                                        Cell::Text(s) => {
                                            let first = s.lines().next().unwrap_or("");
                                            let mut t: String = first.chars().take(300).collect();
                                            if t.len() < s.len() {
                                                t.push('…');
                                            }
                                            let selected = state.row == Some(r);
                                            let _ = selected;
                                            let color = if mark == Mark::Deleted { theme.muted } else { theme.text };
                                            (t, color, false)
                                        }
                                    };
                                    let mut rt = RichText::new(text).font(font.clone()).color(color);
                                    if italic {
                                        rt = rt.italics();
                                    }
                                    if mark == Mark::Deleted {
                                        rt = rt.strikethrough();
                                    }
                                    if numeric {
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            ui.add_space(6.0);
                                            ui.add(egui::Label::new(rt).truncate().selectable(false));
                                        });
                                    } else {
                                        ui.add(egui::Label::new(rt).truncate().selectable(false));
                                    }
                                }
                            });
                            if let Some(v) = commit {
                                state.editing = None;
                                events.push(GridEvent::Commit { row: r, col: c, value: v });
                            }
                            if cancel {
                                state.editing = None;
                            }
                            if resp.clicked() {
                                state.row = Some(r);
                                state.col = Some(c);
                            }
                            if resp.double_clicked() && editable && mark != Mark::Deleted {
                                let t = match &value {
                                    Cell::Text(s) => s.clone(),
                                    _ => String::new(),
                                };
                                state.start_edit(r, c, t);
                            }
                            if resp.secondary_clicked() {
                                state.row = Some(r);
                                state.col = Some(c);
                            }
                            resp.context_menu(|ui| {
                                ui.set_min_width(190.0);
                                if ui.button("Copy cell value").clicked() {
                                    events.push(GridEvent::CopyCell(r, c));
                                    ui.close_menu();
                                }
                                if ui.button("Copy row").clicked() {
                                    events.push(GridEvent::CopyRow(r));
                                    ui.close_menu();
                                }
                                if ui.button("Copy row as INSERT").clicked() {
                                    events.push(GridEvent::CopyRowInsert(r));
                                    ui.close_menu();
                                }
                                if ui.button("Quick filter with this value").clicked() {
                                    events.push(GridEvent::QuickFilter { col: c, value: value.clone() });
                                    ui.close_menu();
                                }
                                if editable {
                                    ui.separator();
                                    if ui.button("Edit cell").clicked() {
                                        let t = match &value {
                                            Cell::Text(s) => s.clone(),
                                            _ => String::new(),
                                        };
                                        state.start_edit(r, c, t);
                                        ui.close_menu();
                                    }
                                    if ui.button("Set NULL").clicked() {
                                        events.push(GridEvent::SetNull { row: r, col: c });
                                        ui.close_menu();
                                    }
                                    if ui.button("Set empty").clicked() {
                                        events.push(GridEvent::SetEmpty { row: r, col: c });
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if ui.button("Duplicate row").clicked() {
                                        events.push(GridEvent::DuplicateRow(r));
                                        ui.close_menu();
                                    }
                                    if ui.button("Delete row").clicked() {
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
        events
    }
}

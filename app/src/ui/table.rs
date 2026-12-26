//! A table tab: its rows in the grid, filters, paging, pending changes and the bars
//! around them.

use crate::db::ItemKind;
use crate::sql::{Filter, FilterOp};
use crate::ui::grid::{Cell, GridCol, GridSpec};
use crate::ui::icons::Icon;
use crate::ui::state::{cell_text, group, is_numeric_type, Act, Dialog, TabKind, TableTab, TableView};
use crate::ui::theme::{self, Theme};
use crate::ui::widgets::{button, chip, error_box, icon_button, loading, section_label, segmented, vsep, Kind};
use crate::ui::workspace::WorkspaceView;
use gpui_kit::component::button::Button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

/// What table tabs keep between frames.
#[derive(Default)]
pub struct TableUi {
    /// A file is being dragged over the window.
    pub drop_hover: bool,
    /// The table tab whose first filter value takes the focus when next drawn.
    pub focus_filter: Option<u64>,
}

/// Runs `f` on the view, from a handler that only has `&mut App`.
pub(crate) fn with_view(view: &WeakEntity<WorkspaceView>, window: &mut Window, cx: &mut App, f: impl FnOnce(&mut WorkspaceView, &mut Window, &mut Context<WorkspaceView>)) {
    if let Some(v) = view.upgrade() {
        v.update(cx, |v, cx| {
            f(v, window, cx);
            cx.notify();
        });
    }
}

/// A drop-down: a button showing `label` that opens a menu of `items` (text, checked).
pub(crate) fn combo(
    id: impl Into<ElementId>,
    label: &str,
    width: f32,
    items: Vec<(String, bool)>,
    on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on_pick = Rc::new(on_pick);
    let items = Rc::new(items);
    Button::new(id)
        .label(label.to_string())
        .outline()
        .small()
        .dropdown_caret(true)
        .w(px(width))
        .dropdown_menu(move |mut menu, _, _| {
            menu = menu.max_h(px(320.0)).scrollable(true).min_w(px(width));
            for (i, (text, checked)) in items.iter().enumerate() {
                let on_pick = on_pick.clone();
                menu = menu.item(PopupMenuItem::new(text.clone()).checked(*checked).on_click(move |_, window, cx| on_pick(i, window, cx)));
            }
            menu
        })
}

/// The bar look: header color with a soft line on top.
fn bar(th: &Theme) -> Div {
    h_flex().w_full().flex_none().px(px(10.0)).bg(th.header_bg).border_t_1().border_color(th.grid_line_soft)
}

/// A labelled tooltip for any element with an id.
fn tip(text: &str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = theme::keys(text);
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

impl WorkspaceView {
    pub fn table_mut(&mut self, id: u64) -> Option<&mut TableTab> {
        match &mut self.ws.tab_mut(id)?.kind {
            TabKind::Table(t) => Some(t),
            _ => None,
        }
    }

    pub fn table_ref(&self, id: u64) -> Option<&TableTab> {
        match &self.ws.tabs.iter().find(|t| t.id == id)?.kind {
            TabKind::Table(t) => Some(t),
            _ => None,
        }
    }

    pub fn render_table_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let Some(t) = self.table_ref(id) else { return Empty.into_any_element() };
        let view = t.view;
        let show_filters = t.show_filters;
        let n_changes = t.change_count();

        let body: AnyElement = if view == TableView::Structure {
            self.render_structure(id, window, cx)
        } else {
            self.render_table_body(id, window, cx)
        };
        let mut col = v_flex().size_full().bg(th.window_bg);
        if view == TableView::Data && show_filters {
            col = col.child(self.render_filters(id, window, cx));
        }
        col = col.child(div().flex_1().min_h_0().relative().child(body));
        if view == TableView::Data && n_changes > 0 {
            col = col.child(self.render_changes_bar(id, n_changes, window, cx));
        }
        col = col.child(self.render_table_bar(id, window, cx));
        div()
            .id(("table-tab", id as usize))
            .size_full()
            .relative()
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                if this.table_key(id, &e.keystroke, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(col)
            .into_any_element()
    }

    /// The rows: the grid, or a loading, error or empty state.
    fn render_table_body(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let t = self.table_ref(id).unwrap();
        if t.result.columns.is_empty() && t.loading {
            return loading(&th, &format!("Loading {}…", t.name), 22.0).into_any_element();
        }
        let error = t.error.clone();
        let empty = if t.result.rows.is_empty() && t.new_rows.is_empty() && !t.loading && t.error.is_none() {
            Some(if t.offset > 0 {
                ("No more rows", "This page is past the last row. Go back with ‹.")
            } else if !t.applied_where.is_empty() {
                ("No rows match these filters", "Change the filters, or Clear them to see every row.")
            } else if t.kind.editable() {
                ("This table is empty", "Add a row with + Row below.")
            } else {
                ("No rows", "")
            })
        } else {
            None
        };
        let columns: Vec<GridCol> = t
            .result
            .columns
            .iter()
            .map(|c| {
                let ty = t.meta.type_of(c).to_string();
                GridCol {
                    name: c.clone(),
                    numeric: is_numeric_type(&ty),
                    type_name: ty,
                    sort: t.sort.as_ref().filter(|(s, _)| s == c).map(|(_, asc)| *asc),
                    link: t.meta.references.iter().find(|f| f.columns.contains(c)).map(|f| f.table.clone()),
                }
            })
            .collect();
        let spec = GridSpec { tab: id, columns, n_rows: t.row_count(), editable: t.kind.editable(), row_numbers: true, first_row_number: t.offset };
        let grid = self.render_grid(spec, window, cx);
        let mut col = v_flex().size_full();
        if let Some(e) = error {
            col = col.child(div().flex_none().p(px(10.0)).child(error_box(&th, &e)));
        }
        col = col.child(div().flex_1().min_h_0().relative().child(grid).when_some(empty, |d, (title, hint)| {
            // painted over the grid's body, below the header
            d.child(
                v_flex()
                    .absolute()
                    .top(px(theme::ROW_HEIGHT + 8.0))
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .items_center()
                    .pt(px(60.0))
                    .gap(px(8.0))
                    .child(div().size(px(44.0)).rounded_full().bg(th.hover).flex().items_center().justify_center().child(Icon::Table.kit().size(px(18.0)).text_color(th.faint)))
                    .child(div().mt(px(8.0)).text_size(px(14.0)).text_color(th.muted).child(title))
                    .when(!hint.is_empty(), |d| d.child(div().text_size(px(12.0)).text_color(th.faint).child(hint))),
            )
        }));
        col.into_any_element()
    }

    /// The bar above the bottom bar while there are unsaved changes.
    fn render_changes_bar(&mut self, id: u64, n: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let roomy = self.center_width(window) >= 520.0;
        let committing = self.table_ref(id).is_some_and(|t| t.committing);
        let label = format!("{n} change{}", if n == 1 { "" } else { "s" });
        bar(&th)
            .h(px(40.0))
            .gap(px(4.0))
            .child(chip(&label, th.warning, th.warning.opacity(0.13), 11.5).mr(px(4.0)))
            .when(roomy, |d| d.child(div().text_size(px(11.5)).text_color(th.faint).whitespace_nowrap().child("Not saved yet")))
            .child(div().flex_1())
            .child(
                button(("review", id as usize), &th, Kind::Ghost, None, "Review", None, false).tooltip(tip("See the SQL that will run")).on_click(cx.listener(move |this, _, window, cx| {
                    let Some(t) = this.table_ref(id) else { return };
                    let act = match t.change_statements() {
                        Ok(st) => Act::Dialog(Dialog::Preview { sql: st.join(";\n") + ";" }),
                        Err(e) => Act::Toast(e, true),
                    };
                    this.act(vec![act], window, cx);
                })),
            )
            .child(button(("discard", id as usize), &th, Kind::Ghost, None, "Discard", None, false).on_click(cx.listener(move |this, _, window, cx| {
                this.grid_edit = None;
                if let Some(t) = this.table_mut(id) {
                    t.edits.clear();
                    t.deleted.clear();
                    t.new_rows.clear();
                    t.details_rows.clear();
                    t.grid.reset();
                }
                this.fields.forget(&format!("details.{id}."));
                let _ = window;
                cx.notify();
            })))
            .child({
                let b = button(("commit", id as usize), &th, Kind::Primary, Some(Icon::Check), if committing { "Saving…" } else { "Commit" }, Some("⌘S"), committing)
                    .tooltip(tip("Save all changes  ⌘S"));
                if committing { b } else { b.on_click(cx.listener(move |this, _, window, cx| this.act(vec![Act::Commit(id)], window, cx))) }
            })
            .into_any_element()
    }

    /// The bottom bar: view switch and row buttons on the left; timing, reload, import,
    /// export, filters and paging on the right. In a narrow tab the right half gets a line of its own.
    fn render_table_bar(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let weak = cx.entity().downgrade();
        let width = self.center_width(window);
        let narrow = width < 900.0;
        let t = self.table_ref(id).unwrap();
        let opts: Vec<(TableView, &str)> = if t.kind == ItemKind::Sequence {
            vec![(TableView::Data, "Data")]
        } else {
            vec![(TableView::Data, "Data"), (TableView::Structure, "Structure")]
        };
        let w = weak.clone();
        let mut left = h_flex().gap(px(4.0)).flex_none().child(segmented(&format!("view-{id}"), &th, t.view, &opts, None, move |v, window, cx| {
            with_view(&w, window, cx, |this, window, cx| this.set_table_view(id, v, window, cx));
        }));
        if t.view == TableView::Data {
            let editable = t.kind.editable();
            let selected = t.grid.selected_rows(t.row_count());
            let del_tip = if selected.len() > 1 { format!("Delete the {} selected rows  ⌫", selected.len()) } else { "Delete the selected row  ⌫".to_string() };
            let add = button(("add-row", id as usize), &th, Kind::Ghost, Some(Icon::Plus), "Row", None, !editable).tooltip(tip("Add a new row"));
            let del = button(("del-row", id as usize), &th, Kind::Ghost, Some(Icon::Minus), "Row", None, !editable || selected.is_empty()).tooltip(tip(&del_tip));
            left = left
                .child(vsep(&th))
                .child(if editable { add.on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(t) = this.table_mut(id) {
                        t.add_row();
                    }
                    cx.notify();
                })) } else { add })
                .child(if editable && !selected.is_empty() { del.on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(t) = this.table_mut(id) {
                        let rows = t.grid.selected_rows(t.row_count());
                        t.toggle_delete_rows(&rows);
                    }
                    cx.notify();
                })) } else { del });
        }

        let mut right = h_flex().gap(px(2.0)).flex_none().ml_auto();
        if t.view != TableView::Data {
            right = right.child(icon_button(("reload-structure", id as usize), &th, Icon::Refresh, "Reload structure", false).on_click(cx.listener(move |this, _, window, cx| {
                this.act(vec![Act::LoadStructure(id)], window, cx)
            })));
            return bar(&th).h(px(42.0)).child(left).child(div().flex_1()).child(right).into_any_element();
        }
        // timing, in a slot that keeps its width so the bar doesn't move as a page loads
        let timing = div().px(px(6.0)).min_w(px(58.0)).flex().justify_end();
        if width < 560.0 {
            // no room: paging matters more, and the toolbar shows when it's working
        } else if t.loading {
            right = right.child(timing.child(Spinner::new().with_size(px(14.0)).color(th.accent)));
        } else if t.elapsed_ms > 0 {
            right = right.child(timing.font_family(theme::mono_font()).text_size(px(11.0)).text_color(th.faint).whitespace_nowrap().child(format!("{} ms", t.elapsed_ms)));
        }
        right = right.child(icon_button(("reload", id as usize), &th, Icon::Refresh, "Reload  ⌘R", false).on_click(cx.listener(move |this, _, window, cx| this.act(vec![Act::LoadData(id)], window, cx))));
        if let Some((rows, bytes, size)) = t.import {
            let pct = if size > 0 { (bytes as f64 / size as f64 * 100.0).min(100.0) } else { 0.0 };
            let full = format!("Importing {} rows · {pct:.0}%", group(rows as i64));
            let short = if narrow { format!("{pct:.0}%") } else { full.clone() };
            right = right
                .child(Spinner::new().with_size(px(14.0)).color(th.accent))
                .child(div().id(("import-progress", id as usize)).px(px(4.0)).font_family(theme::mono_font()).text_size(px(11.0)).text_color(th.muted).whitespace_nowrap().child(short).tooltip(tip(&full)))
                .child(icon_button(("stop-import", id as usize), &th, Icon::Stop, "Stop the import", false).on_click(cx.listener(|this, _, window, cx| this.act(vec![Act::Cancel], window, cx))));
        } else if let Some((rows, bytes)) = t.export {
            let mb = bytes as f64 / 1_048_576.0;
            let full = format!("Exporting {} rows · {mb:.1} MB", group(rows as i64));
            let short = if narrow { format!("{mb:.1} MB") } else { full.clone() };
            right = right
                .child(Spinner::new().with_size(px(14.0)).color(th.accent))
                .child(div().id(("export-progress", id as usize)).px(px(4.0)).font_family(theme::mono_font()).text_size(px(11.0)).text_color(th.muted).whitespace_nowrap().child(short).tooltip(tip(&full)))
                .child(icon_button(("stop-export", id as usize), &th, Icon::Stop, "Stop the export", false).on_click(cx.listener(|this, _, window, cx| this.act(vec![Act::Cancel], window, cx))));
        } else {
            if t.kind == ItemKind::Table {
                right = right.child(icon_button(("import", id as usize), &th, Icon::Import, "Import rows from a CSV file (or drop one here)", false).on_click(cx.listener(move |this, _, window, cx| {
                    this.act(vec![Act::ImportCsv { tab: id, path: None }], window, cx)
                })));
            }
            let export_tip = if t.applied_where.is_empty() { "Export every row as CSV to Downloads" } else { "Export every row that matches the filters as CSV to Downloads" };
            right = right.child(icon_button(("export", id as usize), &th, Icon::Export, export_tip, false).on_click(cx.listener(move |this, _, window, cx| this.act(vec![Act::ExportCsv(id)], window, cx))));
        }
        // filters, with a dot while filters are applied
        let applied = !t.applied_where.is_empty();
        let dot = applied && t.filters.iter().any(|f| f.enabled);
        right = right.child(
            div()
                .relative()
                .child(icon_button(("filter", id as usize), &th, Icon::Filter, "Filter rows  ⌘F", t.show_filters || applied).on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_filters(id);
                    cx.notify();
                })))
                .when(dot, |d| d.child(div().absolute().top(px(3.0)).right(px(3.0)).size(px(7.0)).rounded_full().bg(th.accent))),
        );
        right = right.child(vsep(&th));
        // paging
        let prev_ok = t.offset > 0;
        let next_ok = t.result.rows.len() as u64 >= t.limit as u64;
        let first = if t.result.rows.is_empty() { 0 } else { t.offset + 1 };
        let last = t.offset + t.result.rows.len() as u64;
        let total = match t.total {
            Some(n) if t.estimated => format!(" of ~{}", group(n)),
            Some(n) => format!(" of {}", group(n)),
            None => String::new(),
        };
        let range = if t.result.rows.is_empty() && t.offset == 0 { "0 rows".to_string() } else { format!("{}–{}{}", group(first as i64), group(last as i64), total) };
        let prev = icon_button(("prev", id as usize), &th, Icon::ChevronLeft, "Previous page", false);
        let next = icon_button(("next", id as usize), &th, Icon::ChevronRight, "Next page", false);
        let paging_open = t.paging_open;
        right = right
            .child(if prev_ok {
                prev.on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(t) = this.table_mut(id) {
                        t.offset = t.offset.saturating_sub(t.limit as u64);
                    }
                    this.act(vec![Act::LoadData(id)], window, cx);
                }))
            } else {
                prev.opacity(0.4)
            })
            .child(
                div()
                    .relative()
                    .child(
                        div()
                            .id(("range", id as usize))
                            .h(px(28.0))
                            .px(px(8.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(th.hover))
                            .font_family(theme::mono_font())
                            .text_size(px(11.5))
                            .text_color(th.muted)
                            .whitespace_nowrap()
                            .child(range)
                            .tooltip(tip("Change the page size or offset"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let Some(t) = this.table_mut(id) else { return };
                                t.paging_open = !t.paging_open;
                                t.paging_text = (t.limit.to_string(), t.offset.to_string());
                                this.fields.forget(&format!("paging.{id}."));
                                let _ = window;
                                cx.notify();
                            })),
                    )
                    .when(paging_open, |d| d.child(deferred(self.render_paging(id, window, cx)).with_priority(1))),
            )
            .child(if next_ok {
                next.on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(t) = this.table_mut(id) {
                        t.offset += t.limit as u64;
                    }
                    this.act(vec![Act::LoadData(id)], window, cx);
                }))
            } else {
                next.opacity(0.4)
            });
        bar(&th).min_h(px(42.0)).py(px(5.0)).flex_wrap().gap_x(px(8.0)).gap_y(px(4.0)).child(left).child(right).into_any_element()
    }

    /// The paging popover: page size and offset.
    fn render_paging(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let (limit, offset) = self.table_ref(id).map(|t| t.paging_text.clone()).unwrap_or_default();
        let default_limit = crate::model::DEFAULT_ROW_LIMIT.to_string();
        let mut inputs = Vec::new();
        for (key, label, text, hint) in [("limit", "Limit", limit, default_limit.as_str()), ("offset", "Offset", offset, "0")] {
            let hint = hint.to_string();
            let input = self.fields.input(
                &format!("paging.{id}.{key}"),
                window,
                cx,
                move |s| s.default_value(text).placeholder(hint),
                move |this, ev, text, window, cx| {
                    if let Some(t) = this.table_mut(id) {
                        if key == "limit" {
                            t.paging_text.0 = text;
                        } else {
                            t.paging_text.1 = text;
                        }
                    }
                    if ev == crate::ui::fields::FieldEvent::Enter {
                        this.apply_paging(id, window, cx);
                    }
                },
            );
            inputs.push(h_flex().gap(px(8.0)).child(div().flex_1().text_color(th.muted).child(label)).child(div().w(px(96.0)).child(Input::new(&input).small())));
        }
        v_flex()
            .id(("paging", id as usize))
            .absolute()
            .bottom(px(36.0))
            .right_0()
            .w(px(224.0))
            .p(px(14.0))
            .gap(px(6.0))
            .bg(th.elevated)
            .border_1()
            .border_color(th.grid_line)
            .rounded(px(10.0))
            .shadow_lg()
            .occlude()
            .child(section_label(&th, "Paging").mb(px(4.0)))
            .children(inputs)
            .child(
                h_flex()
                    .mt(px(8.0))
                    .gap(px(4.0))
                    .justify_end()
                    .child(button(("paging-cancel", id as usize), &th, Kind::Ghost, None, "Cancel", None, false).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(t) = this.table_mut(id) {
                            t.paging_open = false;
                        }
                        cx.notify();
                    })))
                    .child(button(("paging-apply", id as usize), &th, Kind::Primary, None, "Apply", None, false).on_click(cx.listener(move |this, _, window, cx| this.apply_paging(id, window, cx)))),
            )
            .into_any_element()
    }

    fn apply_paging(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.table_mut(id) {
            t.limit = t.paging_text.0.trim().parse().unwrap_or(t.limit).max(1);
            t.offset = t.paging_text.1.trim().parse().unwrap_or(t.offset);
            t.paging_open = false;
        }
        self.act(vec![Act::LoadData(id)], window, cx);
    }

    /// Switches a table tab between its rows and its structure.
    pub fn set_table_view(&mut self, id: u64, v: TableView, window: &mut Window, cx: &mut Context<Self>) {
        let mut acts = Vec::new();
        if let Some(t) = self.table_mut(id) {
            t.view = v;
            if v == TableView::Structure && t.structure.is_none() && !t.structure_loading {
                acts.push(Act::LoadStructure(id));
            }
        }
        self.act(acts, window, cx);
        cx.notify();
    }

    /// Shows or hides the filters (⌘F), starting with one empty filter.
    pub fn toggle_filters(&mut self, id: u64) {
        if let Some(t) = self.table_mut(id) {
            t.show_filters = !t.show_filters;
            if t.show_filters && t.filters.is_empty() {
                t.filters.push(Filter::default());
            }
            if t.show_filters {
                self.table_ui.focus_filter = Some(id);
            }
        }
    }

    /// The filters panel above the rows.
    fn render_filters(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let weak = cx.entity().downgrade();
        let t = self.table_ref(id).unwrap();
        let cols: Vec<String> = if t.meta.columns.is_empty() { t.result.columns.clone() } else { t.meta.columns.iter().map(|c| c.name.clone()).collect() };
        let filters = t.filters.clone();
        let filters_or = t.filters_or;
        let applied = t.applied_where.clone();
        let n = filters.len();
        let mut panel = v_flex().w_full().flex_none().px(px(12.0)).py(px(10.0)).gap(px(4.0)).bg(th.header_bg).border_b_1().border_color(th.grid_line_soft);
        for (i, f) in filters.iter().enumerate() {
            let mut row = h_flex().gap(px(6.0)).w_full();
            let w = weak.clone();
            row = row.child(Checkbox::new(("filter-on", id as usize * 1000 + i)).checked(f.enabled).on_click(move |on, window, cx| {
                let on = *on;
                with_view(&w, window, cx, |this, _, _| {
                    if let Some(f) = this.table_mut(id).and_then(|t| t.filters.get_mut(i)) {
                        f.enabled = on;
                    }
                });
            }));
            // column
            let mut items = vec![("Any column".to_string(), f.column.is_empty())];
            items.extend(cols.iter().map(|c| (c.clone(), *c == f.column)));
            let cols2 = cols.clone();
            let w = weak.clone();
            row = row.child(combo(("filter-col", id as usize * 1000 + i), if f.column.is_empty() { "Any column" } else { &f.column }, 160.0, items, move |k, window, cx| {
                let c = if k == 0 { String::new() } else { cols2[k - 1].clone() };
                with_view(&w, window, cx, |this, _, _| {
                    if let Some(f) = this.table_mut(id).and_then(|t| t.filters.get_mut(i)) {
                        f.column = c;
                    }
                });
            }));
            // operator
            let items: Vec<(String, bool)> = FilterOp::ALL.iter().map(|op| (op.label().to_string(), *op == f.op)).collect();
            let w = weak.clone();
            row = row.child(combo(("filter-op", id as usize * 1000 + i), f.op.label(), 118.0, items, move |k, window, cx| {
                with_view(&w, window, cx, |this, _, _| {
                    if let Some(f) = this.table_mut(id).and_then(|t| t.filters.get_mut(i)) {
                        f.op = FilterOp::ALL[k];
                    }
                });
            }));
            if f.op.needs_value() {
                let hint = match f.op {
                    FilterOp::In | FilterOp::NotIn => "a, b, c",
                    FilterOp::Raw => "price > 10 AND …",
                    _ => "Value",
                };
                let max = if f.op.needs_second() { 130.0 } else { 280.0 };
                let v1 = self.filter_input(id, i, false, &f.value, hint, window, cx);
                row = row.child(div().flex_1().max_w(px(max)).min_w(px(80.0)).child(Input::new(&v1).small()));
                if f.op.needs_second() {
                    let v2 = self.filter_input(id, i, true, &f.value2, "Value", window, cx);
                    row = row.child(div().text_color(th.faint).child("and")).child(div().flex_1().max_w(px(max)).min_w(px(80.0)).child(Input::new(&v2).small()));
                }
            }
            row = row
                .child(icon_button(("filter-add", id as usize * 1000 + i), &th, Icon::Plus, "Add a filter", false).size(px(26.0)).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(t) = this.table_mut(id) {
                        let col = t.filters[i].column.clone();
                        t.filters.insert(i + 1, Filter { column: col, ..Default::default() });
                    }
                    this.fields.forget(&format!("filter.{id}."));
                    cx.notify();
                })))
                .child(icon_button(("filter-del", id as usize * 1000 + i), &th, Icon::Minus, "Remove this filter", false).size(px(26.0)).on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(t) = this.table_mut(id) {
                        t.filters.remove(i);
                        if t.filters.is_empty() {
                            t.show_filters = false;
                        }
                    }
                    this.fields.forget(&format!("filter.{id}."));
                    this.apply_filters(id, window, cx);
                })));
            if i == 0 {
                let mut actions = h_flex().gap(px(4.0)).ml_auto().flex_none();
                if n > 1 {
                    let w = weak.clone();
                    actions = actions.child(div().text_color(th.faint).mr(px(4.0)).child("Match")).child(segmented(&format!("match-{id}"), &th, filters_or, &[(false, "All"), (true, "Any")], None, move |v, window, cx| {
                        with_view(&w, window, cx, |this, _, _| {
                            if let Some(t) = this.table_mut(id) {
                                t.filters_or = v;
                            }
                        });
                    }));
                }
                actions = actions
                    .child(button(("filter-clear", id as usize), &th, Kind::Ghost, None, "Clear", None, false).tooltip(tip("Reload without filters")).on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(t) = this.table_mut(id) {
                            t.filters = vec![Filter::default()];
                        }
                        this.fields.forget(&format!("filter.{id}."));
                        this.apply_filters(id, window, cx);
                    })))
                    .child(button(("filter-apply", id as usize), &th, Kind::Primary, None, "Apply", Some("↩"), false).on_click(cx.listener(move |this, _, window, cx| this.apply_filters(id, window, cx))));
                row = row.child(actions);
            }
            panel = panel.child(row);
        }
        if !applied.is_empty() {
            panel = panel.child(div().mt(px(2.0)).font_family(theme::mono_font()).text_size(px(11.0)).text_color(th.faint).child(format!("WHERE {applied}")));
        }
        panel.into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn filter_input(&mut self, id: u64, i: usize, second: bool, value: &str, hint: &str, window: &mut Window, cx: &mut Context<Self>) -> Entity<gpui_kit::component::input::InputState> {
        let value = value.to_string();
        let hint = hint.to_string();
        let key = format!("filter.{id}.{i}.{}", if second { "value2" } else { "value" });
        let input = self.fields.input(&key, window, cx, move |s| s.default_value(value), move |this, ev, text, window, cx| {
            if let Some(f) = this.table_mut(id).and_then(|t| t.filters.get_mut(i)) {
                if second {
                    f.value2 = text;
                } else {
                    f.value = text;
                }
            }
            if ev == crate::ui::fields::FieldEvent::Enter {
                this.apply_filters(id, window, cx);
            }
        });
        input.update(cx, |s, cx| s.set_placeholder(hint, window, cx));
        // ⌘F puts the cursor in the first value, ready to type
        if i == 0 && !second && self.table_ui.focus_filter == Some(id) {
            self.table_ui.focus_filter = None;
            input.update(cx, |s, cx| s.focus(window, cx));
        }
        input
    }

    pub fn apply_filters(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.table_mut(id) {
            t.offset = 0;
        }
        self.act(vec![Act::LoadData(id)], window, cx);
    }

    /// Keys for a table tab's grid. Returns true when the key was used.
    pub fn table_key(&mut self, id: u64, ks: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let key = ks.key.as_str();
        let cmd = if cfg!(target_os = "macos") { ks.modifiers.platform } else { ks.modifiers.control };
        // an edit in place: Escape throws it away
        if self.grid_edit.as_ref().is_some_and(|e| e.tab == id) {
            if key == "escape" {
                self.finish_grid_edit(None, window, cx);
                return true;
            }
            return false;
        }
        if !self.grid_focus.is_focused(window) || self.ws.dialog.is_some() {
            return false;
        }
        let Some(t) = self.table_mut(id) else { return false };
        if t.view != TableView::Data {
            return false;
        }
        let n = t.row_count();
        let nc = t.result.columns.len();
        let mut acts = Vec::new();
        let used = match key {
            "up" | "down" | "left" | "right" if !cmd => t.grid.nav(key, ks.modifiers.shift, n, nc),
            "a" if cmd => {
                t.grid.select_all(n);
                true
            }
            "c" if cmd => {
                if t.grid.multi() {
                    acts.push(Act::Copy(t.rows_tsv(&t.grid.selected_rows(n))));
                } else if let (Some(r), Some(c)) = (t.grid.row, t.grid.col) {
                    if r < n {
                        acts.push(Act::Copy(cell_text(&t.cell(r, c).0)));
                    }
                }
                true
            }
            "escape" => {
                t.grid.collapse();
                true
            }
            "enter" | "f2" if t.kind.editable() => {
                if let (Some(r), Some(c)) = (t.grid.row, t.grid.col) {
                    if r < n && !t.deleted.contains(&r) {
                        let txt = match t.cell(r, c).0 {
                            Cell::Text(s) => s,
                            _ => String::new(),
                        };
                        t.grid.start_edit(r, c, txt);
                    }
                }
                true
            }
            "backspace" | "delete" if t.kind.editable() && !cmd => {
                let rows = t.grid.selected_rows(n);
                if !rows.is_empty() {
                    t.toggle_delete_rows(&rows);
                }
                true
            }
            _ => false,
        };
        if used {
            self.apply(acts, cx);
            cx.notify();
        }
        used
    }

    /// A file dropped on the window goes into the open table.
    pub fn on_file_drop(&mut self, path: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let act = match self.active_id() {
            Some(tab) if self.ws.dialog.is_none() => Act::ImportCsv { tab, path: Some(path) },
            Some(_) => return, // a dialog is open
            None => Act::Toast("Open a table to import a CSV file into it.".into(), true),
        };
        self.act(vec![act], window, cx);
    }

    /// While a file is dragged over the window, says where it would go.
    pub fn render_drop_hint(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // TABLEMUX_TEST_DROP_HINT shows it without a drag, for testing
        if !cx.has_active_drag() {
            self.table_ui.drop_hover = false;
        }
        if !self.table_ui.drop_hover && std::env::var_os("TABLEMUX_TEST_DROP_HINT").is_none() {
            return None;
        }
        let th = theme::get(cx).clone();
        let target = self.ws.active.and_then(|a| match &self.ws.tabs.get(a)?.kind {
            TabKind::Table(t) if t.kind == ItemKind::Table => Some(t.name.clone()),
            _ => None,
        });
        let (title, sub) = match &target {
            Some(t) => (format!("Drop to import into {t}"), "CSV files with or without a header row".to_string()),
            None => ("Open a table first".to_string(), "Then drop the CSV file on it to import its rows".to_string()),
        };
        Some(
            v_flex()
                .absolute()
                .inset(px(10.0))
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .rounded(px(14.0))
                .bg(th.window_bg.opacity(0.88))
                .border_2()
                .border_color(th.accent)
                .child(div().text_size(px(20.0)).text_color(th.text).child(title))
                .child(div().text_size(px(13.0)).text_color(th.muted).child(sub))
                .into_any_element(),
        )
    }
}

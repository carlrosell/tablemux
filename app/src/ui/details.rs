//! The details panel on the right: every field of the selected rows, editable for a
//! table, or every detail of a session in Server activity.

use crate::ui::fields::ValueBox;
use crate::ui::grid::{short_type, Cell, Mark};
use crate::ui::icons::Icon;
use crate::ui::state::{cell_text_raw, group, Act, TabKind, TableTab};
use crate::ui::table::with_view;
use crate::ui::theme::{self, Theme};
use crate::ui::widgets::{icon_button_sized, section_label};
use crate::ui::workspace::WorkspaceView;
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// What the panel shows for one field.
struct FieldView {
    c: usize,
    name: String,
    ty: String,
    pk: bool,
    modified: bool,
    hint: &'static str,
    /// Foreign key: (table, its index in `meta.references`).
    link: Option<(String, usize)>,
}

fn empty(th: &Theme) -> Div {
    v_flex()
        .w_full()
        .items_center()
        .pt(px(40.0))
        .gap(px(4.0))
        .child(div().size(px(44.0)).rounded_full().bg(th.hover).flex().items_center().justify_center().child(Icon::Table.kit().size(px(18.0)).text_color(th.faint)))
        .child(div().mt(px(10.0)).text_color(th.muted).child("No row selected"))
        .child(div().text_size(px(12.0)).text_color(th.faint).child("Pick a row to see every field"))
}

/// A read-only value box, looking like a field.
fn value_box(th: &Theme, value: Option<String>, mono: bool) -> Div {
    let b = div().w_full().min_h(px(30.0)).px(px(9.0)).py(px(6.0)).rounded(px(6.0)).bg(th.input_bg).border_1().border_color(th.grid_line).text_size(px(12.5));
    match value {
        Some(v) => b.text_color(th.text).when(mono, |d| d.font_family(theme::mono_font()).text_size(px(12.0))).child(v),
        None => b.font_family(theme::mono_font()).text_size(px(12.0)).text_color(th.null_text).child("NULL"),
    }
}

fn field_label(th: &Theme, name: &str) -> Div {
    div().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(th.text).child(name.to_string())
}

impl WorkspaceView {
    pub fn render_details(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let title = match self.ws.active.and_then(|a| self.ws.tabs.get(a)).map(|t| &t.kind) {
            Some(TabKind::Table(t)) if t.grid.multi() => format!("{} rows selected", group(t.grid.selected_rows(t.row_count()).len() as i64)),
            _ => "Row details".to_string(),
        };
        let search = self.fields.input("details.search", window, cx, |s| s.placeholder("Find a field"), |this, _, text, _, cx| {
            this.ws.details_search = text;
            cx.notify();
        });
        let body: AnyElement = match self.ws.active.and_then(|a| self.ws.tabs.get(a)).map(|t| (t.id, &t.kind)) {
            Some((id, TabKind::Table(_))) => self.render_table_details(id, window, cx),
            Some((_, TabKind::Activity(t))) => match t.selected_session() {
                Some(s) => {
                    let needle = self.ws.details_search.to_lowercase();
                    let mut col = v_flex().gap(px(4.0));
                    for (name, value) in crate::activity::fields(s) {
                        if !needle.is_empty() && !name.contains(&needle) {
                            continue;
                        }
                        col = col.child(field_label(&th, name)).child(value_box(&th, Some(value), name == "query").mb(px(6.0)));
                    }
                    col.into_any_element()
                }
                None => empty(&th).into_any_element(),
            },
            Some((_, TabKind::Query(q))) => match q.results.get(q.active_result).and_then(|res| Some((res, res.rows.get(q.grid.row?)?))) {
                Some((res, row)) => {
                    let needle = self.ws.details_search.to_lowercase();
                    let mut col = v_flex().gap(px(4.0));
                    for (c, name) in res.columns.iter().enumerate() {
                        if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
                            continue;
                        }
                        col = col.child(field_label(&th, name)).child(value_box(&th, row.get(c).cloned().flatten(), false).mb(px(6.0)));
                    }
                    col.into_any_element()
                }
                None => empty(&th).into_any_element(),
            },
            None => empty(&th).into_any_element(),
        };
        v_flex()
            .w(px(crate::ui::workspace::DETAILS_W))
            .h_full()
            .flex_none()
            .bg(th.sidebar_bg)
            .border_l_1()
            .border_color(th.grid_line_soft)
            .px(px(14.0))
            .pt(px(14.0))
            .pb(px(10.0))
            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).text_color(th.text).child(title))
            .child(div().mt(px(8.0)).mb(px(10.0)).child(Input::new(&search).prefix(Icon::Search.kit().size(px(13.0)).text_color(th.faint))))
            .child(div().id("details-body").flex_1().min_h_0().overflow_y_scroll().child(body))
            .into_any_element()
    }

    /// The fields of the selected rows of table tab `id`. With several rows each field shows
    /// the shared value (or "Multiple values"), and an edit goes to every selected row.
    fn render_table_details(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let needle = self.ws.details_search.to_lowercase();
        let Some(t) = self.table_mut(id) else { return Empty.into_any_element() };
        let rows = t.grid.selected_rows(t.row_count());
        if rows.is_empty() {
            return empty(&th).into_any_element();
        }
        let nc = t.result.columns.len();
        let common = |t: &TableTab, c: usize| -> Option<Cell> {
            let first = t.cell(rows[0], c).0;
            rows[1..].iter().all(|&r| t.cell(r, c).0 == first).then_some(first)
        };
        let mut refill = false;
        if t.details_rows != rows || t.details_buf.len() != nc {
            t.details_buf = (0..nc).map(|c| common(t, c).map(|v| cell_text_raw(&v)).unwrap_or_default()).collect();
            t.details_rows = rows.clone();
            refill = true;
        }
        let live: Vec<usize> = rows.iter().copied().filter(|r| !t.deleted.contains(r)).collect();
        let editable = t.kind.editable() && !live.is_empty();
        let mut views = Vec::new();
        for c in 0..nc {
            let name = t.result.columns[c].clone();
            if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
                continue;
            }
            let value = common(t, c);
            let link = match (&value, rows.len()) {
                (Some(Cell::Text(_)), 1) => t.meta.references.iter().position(|f| f.columns.contains(&name)).map(|i| (t.meta.references[i].table.clone(), i)),
                _ => None,
            };
            views.push(FieldView {
                c,
                ty: short_type(t.meta.type_of(&name)),
                pk: t.meta.columns.iter().any(|m| m.name == name && m.primary),
                modified: rows.iter().any(|&r| t.cell(r, c).1 == Mark::Modified),
                hint: match value {
                    None => "Multiple values",
                    Some(Cell::Null) => "NULL",
                    Some(Cell::Default) => "DEFAULT",
                    _ => "",
                },
                link,
                name,
            });
        }
        let bufs = t.details_buf.clone();
        let same_rows = std::mem::replace(&mut t.details_live, live.clone()) == live;
        // rows of other tables that point at this one (saved rows only)
        let referenced: Vec<(String, String, usize)> = if rows.len() == 1 && rows[0] < t.result.rows.len() && needle.is_empty() {
            t.meta
                .referenced_by
                .iter()
                .enumerate()
                .filter(|(_, fk)| t.link_filters(rows[0], fk).is_some())
                .map(|(i, fk)| (if fk.schema == t.schema { fk.table.clone() } else { format!("{}.{}", fk.schema, fk.table) }, fk.other_columns.join(", "), i))
                .collect()
        } else {
            Vec::new()
        };
        if !same_rows {
            self.fields.forget(&format!("details.{id}."));
        } else if refill {
            // same rows, new values: the fields stay, so one just clicked keeps the focus
            for (c, text) in bufs.iter().enumerate() {
                self.fields.refill(&format!("details.{id}.{c}"), text, window, cx);
            }
        }

        let weak = cx.entity().downgrade();
        let n_live = live.len();
        let mut col = v_flex().gap(px(4.0));
        for f in views {
            let c = f.c;
            let text = bufs.get(c).cloned().unwrap_or_default();
            let live2 = live.clone();
            let input = self.fields.value(&format!("details.{id}.{c}"), text, window, cx, move |this, text, _, cx| {
                if this.table_mut(id).is_some_and(|t| t.type_in_details(&live2, c, text)) {
                    cx.notify();
                }
            });
            let hint = f.hint;
            input.set_placeholder(hint, window, cx);
            let mut head = h_flex()
                .gap(px(4.0))
                .when(f.pk, |d| d.child(Icon::Key.kit().size(px(12.0)).text_color(th.warning)))
                .child(field_label(&th, &f.name))
                .child(div().flex_1())
                .when(f.modified, |d| d.child(div().size(px(6.0)).rounded_full().bg(th.warning)))
                .child(div().font_family(theme::mono_font()).text_size(px(10.5)).text_color(th.faint).child(f.ty.clone()));
            if let Some((table, fk_i)) = f.link {
                head = head.child(icon_button_sized(("details-link", c), &th, Icon::ArrowRight, &format!("Open the row in {table}"), false, 20.0, 12.0).on_click(cx.listener(move |this, _, window, cx| {
                    this.follow_from_details(id, Some(fk_i), None, window, cx);
                })));
            }
            let field = div().id(("details-field", c)).map(|d| match &input {
                ValueBox::Line(i) => d.child(Input::new(i).disabled(!editable)),
                ValueBox::Area(i) => d.child(Textarea::new(i).disabled(!editable)),
            });
            let field: AnyElement = if editable && hint != "NULL" {
                let w = weak.clone();
                let live3 = live.clone();
                field
                    .context_menu(move |menu, _, _| {
                        let label = if n_live > 1 { format!("Set NULL in {n_live} rows") } else { "Set NULL".to_string() };
                        let w = w.clone();
                        let live3 = live3.clone();
                        menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                            let live = live3.clone();
                            with_view(&w, window, cx, |this, window, cx| {
                                if let Some(t) = this.table_mut(id) {
                                    t.set_values(&live, c, None);
                                    if let Some(b) = t.details_buf.get_mut(c) {
                                        b.clear();
                                    }
                                }
                                // the field reports the change, which matches the cleared buffer and is ignored
                                this.fields.set(&format!("details.{id}.{c}"), "", window, cx);
                            });
                        }))
                    })
                    .into_any_element()
            } else {
                field.into_any_element()
            };
            col = col.child(head).child(div().mb(px(6.0)).child(field));
        }
        if !referenced.is_empty() {
            col = col.child(section_label(&th, "Referenced by").mt(px(6.0)).mb(px(4.0)));
            for (title, sub, i) in referenced {
                let tip = format!("Open the rows of {title} whose {sub} match this row");
                col = col.child(link_row(&th, ("refby", i), &title, &sub, &tip).on_click(cx.listener(move |this, _, window, cx| {
                    this.follow_from_details(id, None, Some(i), window, cx);
                })));
            }
        }
        col.into_any_element()
    }

    /// Opens the rows a foreign key of the selected row links to (`out`, an index in
    /// `references`) or the rows that point back at it (`back`, in `referenced_by`).
    fn follow_from_details(&mut self, id: u64, out: Option<usize>, back: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.table_ref(id) else { return };
        let Some(&row) = t.details_rows.first() else { return };
        let fk = match (out, back) {
            (Some(i), _) => t.meta.references.get(i),
            (_, Some(i)) => t.meta.referenced_by.get(i),
            _ => None,
        };
        let Some(fk) = fk else { return };
        let act = match t.link_filters(row, fk) {
            Some(filters) => Act::Follow { from: id, schema: fk.schema.clone(), table: fk.table.clone(), filters },
            None => Act::Toast(format!("Part of the key to {} is NULL, so it points to no row", fk.table), true),
        };
        self.act(vec![act], window, cx);
    }
}

/// A full-width clickable row: a table icon, `title`, `sub` in a fainter color and an arrow.
pub fn link_row(th: &Theme, id: impl Into<ElementId>, title: &str, sub: &str, tip: &str) -> Stateful<Div> {
    let tip = tip.to_string();
    let accent = th.accent;
    let hover = th.hover;
    h_flex()
        .id(id)
        .w_full()
        .h(px(30.0))
        .px(px(7.0))
        .gap(px(8.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .text_color(th.faint)
        .hover(move |s| s.bg(hover).text_color(accent))
        .child(Icon::Table.kit().size(px(14.0)).text_color(th.muted))
        .child(div().text_size(px(12.5)).text_color(th.text).whitespace_nowrap().child(title.to_string()))
        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(11.5)).text_color(th.faint).child(sub.to_string()))
        .child(Icon::ArrowRight.kit().size(px(14.0)))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
}

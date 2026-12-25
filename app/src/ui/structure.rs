//! A table's structure (columns, indexes, constraints, triggers) and the editors that
//! change it: the column and index dialogs.

use crate::db::{ItemKind, QueryResult, Req};
use crate::sql::{self, ident, qualified, ColumnDef, IndexDef};
use crate::ui::fields::FieldEvent;
use crate::ui::icons::Icon;
use crate::ui::state::{column_def, index_dialog, value_at, Act, Dialog};
use crate::ui::table::{combo, with_view};
use crate::ui::theme::{self, Theme};
use crate::ui::widgets::{button, chip, error_box, loading, Kind};
use crate::ui::workspace::WorkspaceView;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// What a right-click or double-click on a structure row asks for.
#[derive(Clone, Copy)]
enum RowAction {
    Copy,
    EditColumn,
    DropColumn,
    DropIndex,
}

/// A dialog's frame: a dimmed backdrop and a card of `width` points in the middle.
pub(crate) fn modal(th: &Theme, id: &str, width: f32, content: impl IntoElement) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("modal-{id}")))
        .absolute()
        .inset_0()
        .occlude()
        .bg(gpui_kit::black().opacity(if th.dark { 0.59 } else { 0.27 }))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .id(SharedString::from(format!("modal-card-{id}")))
                .w(px(width))
                .max_h(relative(0.92))
                .overflow_y_scroll()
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
                .child(content),
        )
}

pub(crate) fn modal_title(th: &Theme, title: &str, subtitle: &str) -> Div {
    v_flex()
        .mb(px(14.0))
        .gap(px(2.0))
        .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).text_color(th.text).child(title.to_string()))
        .when(!subtitle.is_empty(), |d| d.child(div().text_size(px(12.5)).text_color(th.muted).child(subtitle.to_string())))
}

/// A form line: a right-aligned label in a 118-point column, then the field.
pub(crate) fn form_row(th: &Theme, label: &str, field: impl IntoElement) -> Div {
    h_flex()
        .mb(px(4.0))
        .min_h(px(30.0))
        .child(div().w(px(118.0)).flex_none().pr(px(12.0)).text_right().text_size(px(12.5)).text_color(th.muted).child(label.to_string()))
        .child(field)
}

/// A box of SQL (or a note) under a form.
pub(crate) fn sql_box(th: &Theme, lines: Vec<(String, bool)>) -> Div {
    let mut b = v_flex().w_full().bg(th.input_bg).border_1().border_color(th.grid_line).rounded(px(8.0)).p(px(10.0)).gap(px(2.0));
    for (text, is_sql) in lines {
        b = b.child(if is_sql {
            div().font_family(theme::mono_font()).text_size(px(12.0)).text_color(th.sql.text).child(text)
        } else {
            div().text_size(px(12.0)).text_color(th.faint).child(text)
        });
    }
    b
}

/// Width of a structure table's column: from its name, like the grid's first guess.
fn col_width(res: &QueryResult, c: usize) -> f32 {
    (res.columns[c].chars().count() as f32 * 7.2 + 44.0).clamp(90.0, 260.0)
}

impl WorkspaceView {
    /// The structure view of table tab `id`.
    pub fn render_structure(&mut self, id: u64, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let Some(t) = self.table_ref(id) else { return Empty.into_any_element() };
        let err = t.structure_error.clone();
        let Some(s) = t.structure.clone() else {
            return v_flex().size_full().when_some(err, |d, e| d.child(div().p(px(20.0)).child(error_box(&th, &e)))).child(loading(&th, "Loading structure…", 22.0)).into_any_element();
        };
        let is_table = t.kind == ItemKind::Table;
        let mut page = v_flex().id(("structure", id as usize)).size_full().overflow_y_scroll().px(px(20.0)).pt(px(18.0)).pb(px(20.0));
        if let Some(e) = err {
            page = page.child(div().mb(px(12.0)).child(error_box(&th, &e)));
        }
        let sections: [(&str, &QueryResult, Icon); 4] = [("Columns", &s.columns, Icon::Table), ("Indexes", &s.indexes, Icon::Search), ("Constraints", &s.constraints, Icon::Key), ("Triggers", &s.triggers, Icon::Refresh)];
        for (si, (title, res, icon)) in sections.into_iter().enumerate() {
            let mut head = h_flex()
                .gap(px(10.0))
                .mb(px(8.0))
                .child(div().size(px(26.0)).rounded(px(7.0)).bg(th.accent_soft).flex().items_center().justify_center().child(icon.kit().size(px(14.0)).text_color(th.accent)))
                .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).text_color(th.text).child(title))
                .child(chip(&res.rows.len().to_string(), th.muted, th.hover, 11.0));
            if is_table && si == 0 {
                head = head.child(div().flex_1()).child(button("add-column", &th, Kind::Secondary, Some(Icon::Plus), "Add column", None, false).on_click(cx.listener(move |this, _, window, cx| {
                    this.structure_action(id, RowAction::EditColumn, None, window, cx);
                })));
            }
            if is_table && si == 1 {
                head = head.child(div().flex_1()).child(button("add-index", &th, Kind::Secondary, Some(Icon::Plus), "Add index", None, false).on_click(cx.listener(move |this, _, window, cx| {
                    let Some(t) = this.table_ref(id) else { return };
                    let Some(s) = &t.structure else { return };
                    let d = index_dialog(id, t, s, IndexDef { method: "btree".into(), ..Default::default() });
                    this.act(vec![Act::Dialog(d)], window, cx);
                })));
            }
            page = page.child(head);
            if res.rows.is_empty() {
                page = page.child(div().mb(px(26.0)).text_color(th.faint).child(format!("No {}", title.to_lowercase())));
                continue;
            }
            let edit_columns = is_table && si == 0;
            let edit_indexes = is_table && si == 1;
            let widths: Vec<f32> = (0..res.columns.len()).map(|c| col_width(res, c)).collect();
            let mut table = v_flex().min_w_full();
            let mut header = h_flex().h(px(theme::ROW_HEIGHT + 8.0)).bg(th.header_bg).border_b_1().border_color(th.grid_line);
            for (c, name) in res.columns.iter().enumerate() {
                header = header.child(div().w(px(widths[c])).flex_none().px(px(12.0)).text_size(px(theme::DATA_FONT)).text_color(th.text).whitespace_nowrap().overflow_hidden().text_ellipsis().child(name.replace('_', " ")));
            }
            table = table.child(header);
            for (r, row) in res.rows.iter().enumerate() {
                let mut line = h_flex()
                    .id(SharedString::from(format!("struct-{id}-{si}-{r}")))
                    .h(px(theme::ROW_HEIGHT))
                    .when(r % 2 == 1, |d| d.bg(th.stripe))
                    .hover(|s| s.bg(th.hover));
                for (c, v) in row.iter().enumerate() {
                    let cell = div().w(px(widths.get(c).copied().unwrap_or(120.0))).flex_none().px(px(12.0)).whitespace_nowrap().overflow_hidden().text_ellipsis();
                    line = line.child(match v {
                        Some(v) => cell.text_size(px(theme::DATA_FONT)).text_color(th.text).child(v.lines().next().unwrap_or("").to_string()),
                        None => cell.font_family(theme::mono_font()).text_size(px(10.0)).text_color(th.null_text).child("NULL"),
                    });
                }
                let line = line.when(edit_columns, |d| {
                    d.on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                        if e.click_count() >= 2 {
                            this.structure_action(id, RowAction::EditColumn, Some(r), window, cx);
                        }
                    }))
                });
                let weak = cx.entity().downgrade();
                let menu_line = line.context_menu(move |mut menu, _, _| {
                    let item = |label: &str, a: RowAction, danger: bool| {
                        let w = weak.clone();
                        let it = PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| {
                            with_view(&w, window, cx, |this, window, cx| this.structure_action_in(id, si, a, r, window, cx));
                        });
                        if danger { it.danger() } else { it }
                    };
                    menu = menu.min_w(px(200.0)).item(item("Copy cell value", RowAction::Copy, false));
                    if edit_columns {
                        menu = menu.separator().item(item("Edit column…", RowAction::EditColumn, false)).item(item("Drop column…", RowAction::DropColumn, true));
                    } else if edit_indexes {
                        menu = menu.separator().item(item("Drop index…", RowAction::DropIndex, true));
                    }
                    menu
                });
                table = table.child(menu_line);
            }
            page = page.child(
                div()
                    .id(SharedString::from(format!("struct-card-{id}-{si}")))
                    .w_full()
                    .mb(px(26.0))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(th.grid_line)
                    .overflow_x_scroll()
                    .bg(th.window_bg)
                    .child(table),
            );
        }
        if is_table {
            page = page.child(div().text_size(px(12.0)).text_color(th.faint).child("Double-click a column to change it. Right-click a column or index to drop it. Change constraints with a SQL query."));
        }
        page.into_any_element()
    }

    /// A structure row's action from section `si` (Copy copies the first cell).
    fn structure_action_in(&mut self, id: u64, si: usize, a: RowAction, r: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let RowAction::Copy = a {
            let Some(s) = self.table_ref(id).and_then(|t| t.structure.as_ref()) else { return };
            let res = [&s.columns, &s.indexes, &s.constraints, &s.triggers][si];
            let v = res.rows.get(r).and_then(|row| row.first().cloned().flatten()).unwrap_or_else(|| "NULL".into());
            self.act(vec![Act::Copy(v)], window, cx);
            return;
        }
        self.structure_action(id, a, Some(r), window, cx);
    }

    fn structure_action(&mut self, id: u64, a: RowAction, r: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.table_ref(id) else { return };
        let Some(s) = &t.structure else { return };
        // data edits refer to columns by position, so they must be saved or discarded first
        let pending = t.change_count() > 0;
        let blocked = Act::Toast("Commit or discard your data changes first.".into(), true);
        let table = qualified(&t.schema, &t.name);
        let act = match a {
            RowAction::Copy => return,
            RowAction::EditColumn if pending => blocked,
            RowAction::EditColumn => {
                let orig = r.map(|r| column_def(&s.columns, r));
                Act::Dialog(Dialog::Column { tab: id, schema: t.schema.clone(), table: t.name.clone(), form: orig.clone().unwrap_or_default(), orig, error: None, running: false })
            }
            RowAction::DropColumn if pending => blocked,
            RowAction::DropColumn => {
                let name = column_def(&s.columns, r.unwrap_or(0)).name;
                Act::Dialog(Dialog::Confirm {
                    title: format!("Drop column {name}?"),
                    message: "Its data is deleted, along with indexes and constraints that use it. This can't be undone.".into(),
                    statements: vec![sql::drop_column_statement(&table, &name)],
                    drop_item: None,
                    tab: id,
                })
            }
            RowAction::DropIndex => {
                let name = value_at(&s.indexes, r.unwrap_or(0), "index_name");
                // indexes behind a primary key or unique constraint go with the constraint
                let constraint = (0..s.constraints.rows.len()).map(|i| (value_at(&s.constraints, i, "constraint_name"), value_at(&s.constraints, i, "constraint_type"))).find(|(n, _)| *n == name);
                Act::Dialog(match constraint {
                    Some((_, kind)) => Dialog::Confirm {
                        title: format!("Drop constraint {name}?"),
                        message: format!("This index belongs to the {kind} constraint of the same name, so the constraint is dropped with it."),
                        statements: vec![format!("ALTER TABLE {table} DROP CONSTRAINT {}", ident(&name))],
                        drop_item: None,
                        tab: id,
                    },
                    None => Dialog::Confirm {
                        title: format!("Drop index {name}?"),
                        message: "Queries that used it may get slower. You can create it again later.".into(),
                        statements: vec![sql::drop_index_statement(&t.schema, &name)],
                        drop_item: None,
                        tab: id,
                    },
                })
            }
        };
        self.act(vec![act], window, cx);
    }

    /// The dialogs of table tabs (column, index and CSV import), when one is open.
    pub fn render_table_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !matches!(self.ws.dialog, Some(Dialog::Column { .. })) {
            self.fields.forget("coldlg.");
        }
        if !matches!(self.ws.dialog, Some(Dialog::Index { .. })) {
            self.fields.forget("ixdlg.");
        }
        match &self.ws.dialog {
            Some(Dialog::Column { .. }) => Some(self.render_column_dialog(window, cx)),
            Some(Dialog::Index { .. }) => Some(self.render_index_dialog(window, cx)),
            Some(Dialog::Import { .. }) => Some(self.render_import_dialog(window, cx)),
            _ => None,
        }
    }

    /// A text field of the column or index dialog, bound to a field of its form.
    fn dialog_input(&mut self, key: &str, value: &str, hint: &str, set: fn(&mut Dialog, String), window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let value = value.to_string();
        let hint = hint.to_string();
        let input = self.fields.input(key, window, cx, move |s| s.default_value(value), move |this, ev, text, _, cx| {
            if ev == FieldEvent::Changed {
                if let Some(d) = &mut this.ws.dialog {
                    set(d, text);
                }
                cx.notify();
            }
        });
        input.update(cx, |s, cx| s.set_placeholder(hint, window, cx));
        input
    }

    fn render_column_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let weak = cx.entity().downgrade();
        let Some(Dialog::Column { schema, table, orig, form, error, running, .. }) = &self.ws.dialog else { return Empty.into_any_element() };
        let (schema, table, orig, form, error, running) = (schema.clone(), table.clone(), orig.clone(), form.clone(), error.clone(), *running);
        let statements = sql::column_statements(&qualified(&schema, &table), orig.as_ref(), &form);
        let (title, sub) = match &orig {
            None => ("Add column".to_string(), format!("A new column in {table}.")),
            Some(o) => (format!("Edit column {}", o.name), format!("Changes to {table} run together in one transaction.")),
        };
        fn col(d: &mut Dialog) -> Option<&mut ColumnDef> {
            match d {
                Dialog::Column { form, .. } => Some(form),
                _ => None,
            }
        }
        let name = self.dialog_input("coldlg.name", &form.name, "column_name", |d, v| if let Some(f) = col(d) { f.name = v }, window, cx);
        let ty = self.dialog_input("coldlg.type", &form.data_type, "text", |d, v| if let Some(f) = col(d) { f.data_type = v }, window, cx);
        let default = self.dialog_input("coldlg.default", &form.default, "None. SQL, such as 0, now() or 'draft'", |d, v| if let Some(f) = col(d) { f.default = v }, window, cx);
        let comment = self.dialog_input("coldlg.comment", &form.comment, "Optional", |d, v| if let Some(f) = col(d) { f.comment = v }, window, cx);
        if orig.is_none() && form.name.is_empty() && window.focused(cx).is_none() {
            name.update(cx, |s, cx| s.focus(window, cx));
        }
        let fw = 380.0;
        let types: Vec<(String, bool)> = sql::COMMON_TYPES.iter().map(|t| (t.to_string(), form.data_type == *t)).collect();
        let w = weak.clone();
        let w2 = weak.clone();
        let not_null = form.not_null;
        let lines = match &statements {
            Ok(st) if st.is_empty() => vec![("No changes yet".to_string(), false)],
            Ok(st) => st.iter().map(|s| (format!("{s};"), true)).collect(),
            Err(e) => vec![(e.clone(), false)],
        };
        let ready = matches!(&statements, Ok(st) if !st.is_empty()) && !running;
        let label = match (orig.is_none(), running) {
            (_, true) => "Saving…",
            (true, false) => "Add column",
            (false, false) => "Save changes",
        };
        let save = button("coldlg-save", &th, Kind::Primary, None, label, None, !ready);
        let content = v_flex()
            .child(modal_title(&th, &title, &sub))
            .child(form_row(&th, "Name", div().w(px(fw)).child(Input::new(&name).small())))
            .child(form_row(
                &th,
                "Type",
                h_flex().w(px(fw)).gap(px(8.0)).child(div().flex_1().child(Input::new(&ty).small())).child(combo("coltype", "Common", 100.0, types, move |i, window, cx| {
                    let t = sql::COMMON_TYPES[i].to_string();
                    with_view(&w, window, cx, |this, window, cx| {
                        if let Some(f) = this.ws.dialog.as_mut().and_then(col) {
                            f.data_type = t.clone();
                        }
                        this.fields.set("coldlg.type", &t, window, cx);
                    });
                })),
            ))
            .child(form_row(&th, "Default", div().w(px(fw)).child(Input::new(&default).small())))
            .child(form_row(
                &th,
                "",
                Checkbox::new("coldlg-notnull").checked(not_null).label("Required (NOT NULL)").on_click(move |on, window, cx| {
                    let on = *on;
                    with_view(&w2, window, cx, |this, _, _| {
                        if let Some(f) = this.ws.dialog.as_mut().and_then(col) {
                            f.not_null = on;
                        }
                    });
                }),
            ))
            .child(form_row(&th, "Comment", div().w(px(fw)).child(Input::new(&comment).small())))
            .child(div().mt(px(10.0)).child(sql_box(&th, lines)))
            .when_some(error, |d, e| d.child(div().mt(px(8.0)).child(error_box(&th, &e))))
            .child(
                h_flex()
                    .mt(px(16.0))
                    .gap(px(6.0))
                    .justify_end()
                    .child(button("coldlg-cancel", &th, Kind::Ghost, None, "Cancel", None, false).on_click(cx.listener(|this, _, _, cx| {
                        this.ws.dialog = None;
                        cx.notify();
                    })))
                    .child(if ready {
                        save.on_click(cx.listener(move |this, _, _, cx| {
                            if let Ok(st) = &statements {
                                this.run_dialog_batch(st.clone(), cx);
                            }
                        }))
                    } else {
                        save
                    }),
            );
        modal(&th, "column", 540.0, content).into_any_element()
    }

    /// Runs the column or index dialog's statements; the dialog stays open until they're done.
    fn run_dialog_batch(&mut self, st: Vec<String>, cx: &mut Context<Self>) {
        let db = self.ws.conn.database_or_default();
        let Some(Dialog::Column { tab, running, error, .. } | Dialog::Index { tab, running, error, .. }) = &mut self.ws.dialog else { return };
        for s in &st {
            self.ws.history.add(s, &db);
        }
        *running = true;
        *error = None;
        let tab = *tab;
        self.ws.db.send(Req::Batch { tab, statements: st });
        cx.notify();
    }

    fn render_index_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let weak = cx.entity().downgrade();
        let Some(Dialog::Index { schema, table, columns, form, error, running, .. }) = &self.ws.dialog else { return Empty.into_any_element() };
        let (schema, table, columns, form, error, running) = (schema.clone(), table.clone(), columns.clone(), form.clone(), error.clone(), *running);
        let statement = sql::create_index_statement(&schema, &table, &form);
        fn ix(d: &mut Dialog) -> Option<&mut IndexDef> {
            match d {
                Dialog::Index { form, .. } => Some(form),
                _ => None,
            }
        }
        let name = self.dialog_input("ixdlg.name", &form.name, &form.suggested_name(&table), |d, v| if let Some(f) = ix(d) { f.name = v }, window, cx);
        let where_sql = self.dialog_input("ixdlg.where", &form.where_sql, "Optional. SQL, such as deleted_at IS NULL", |d, v| if let Some(f) = ix(d) { f.where_sql = v }, window, cx);
        name.update(cx, |s, cx| s.set_placeholder(form.suggested_name(&table), window, cx));
        let fw = 380.0;
        // the table's columns, numbered in index order when picked
        let mut picks = h_flex().w(px(fw)).flex_wrap().gap(px(4.0));
        for (i, c) in columns.iter().enumerate() {
            let pos = form.columns.iter().position(|x| x == c);
            let text = match pos {
                Some(k) => format!("{}. {c}", k + 1),
                None => c.clone(),
            };
            let c2 = c.clone();
            picks = picks.child(
                div()
                    .id(("ixcol", i))
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .when(pos.is_some(), |d| d.bg(th.accent_soft).text_color(th.accent))
                    .when(pos.is_none(), |d| d.text_color(th.text).hover(|s| s.bg(th.hover)))
                    .child(text)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(f) = this.ws.dialog.as_mut().and_then(ix) {
                            match f.columns.iter().position(|x| *x == c2) {
                                Some(k) => {
                                    f.columns.remove(k);
                                }
                                None => f.columns.push(c2.clone()),
                            }
                        }
                        cx.notify();
                    })),
            );
        }
        let methods: Vec<(String, bool)> = sql::INDEX_METHODS.iter().map(|m| (m.to_string(), form.method == *m)).collect();
        let (w1, w2, w3) = (weak.clone(), weak.clone(), weak.clone());
        let lines = match &statement {
            Ok(st) => vec![(format!("{st};"), true)],
            Err(e) => vec![(e.clone(), false)],
        };
        let ready = statement.is_ok() && !running;
        let save = button("ixdlg-save", &th, Kind::Primary, None, if running { "Building…" } else { "Add index" }, None, !ready);
        let content = v_flex()
            .child(modal_title(&th, "Add index", &format!("A new index on {table}.")))
            .child(form_row(&th, "Columns", picks))
            .child(form_row(&th, "Name", div().w(px(fw)).child(Input::new(&name).small())))
            .child(form_row(
                &th,
                "Method",
                h_flex()
                    .gap(px(12.0))
                    .child(combo("ixmethod", &form.method, 120.0, methods, move |i, window, cx| {
                        with_view(&w1, window, cx, |this, _, _| {
                            if let Some(f) = this.ws.dialog.as_mut().and_then(ix) {
                                f.method = sql::INDEX_METHODS[i].to_string();
                            }
                        });
                    }))
                    .child(Checkbox::new("ixunique").checked(form.unique).label("Unique").on_click(move |on, window, cx| {
                        let on = *on;
                        with_view(&w2, window, cx, |this, _, _| {
                            if let Some(f) = this.ws.dialog.as_mut().and_then(ix) {
                                f.unique = on;
                            }
                        });
                    })),
            ))
            .child(form_row(&th, "Only rows where", div().w(px(fw)).child(Input::new(&where_sql).small())))
            .child(form_row(
                &th,
                "",
                Checkbox::new("ixconc").checked(form.concurrently).label("Build without blocking writes (CONCURRENTLY)").on_click(move |on, window, cx| {
                    let on = *on;
                    with_view(&w3, window, cx, |this, _, _| {
                        if let Some(f) = this.ws.dialog.as_mut().and_then(ix) {
                            f.concurrently = on;
                        }
                    });
                }),
            ))
            .when(form.concurrently, |d| d.child(form_row(&th, "", div().text_size(px(11.5)).text_color(th.faint).child("Slower. If it fails, PostgreSQL leaves an invalid index to drop."))))
            .child(div().mt(px(10.0)).child(sql_box(&th, lines)))
            .when_some(error, |d, e| d.child(div().mt(px(8.0)).child(error_box(&th, &e))))
            .child(
                h_flex()
                    .mt(px(16.0))
                    .gap(px(6.0))
                    .justify_end()
                    .child(button("ixdlg-cancel", &th, Kind::Ghost, None, "Cancel", None, false).on_click(cx.listener(|this, _, _, cx| {
                        this.ws.dialog = None;
                        cx.notify();
                    })))
                    .child(if ready {
                        save.on_click(cx.listener(move |this, _, _, cx| {
                            if let Ok(st) = &statement {
                                this.run_dialog_batch(vec![st.clone()], cx);
                            }
                        }))
                    } else {
                        save
                    }),
            );
        modal(&th, "index", 540.0, content).into_any_element()
    }
}

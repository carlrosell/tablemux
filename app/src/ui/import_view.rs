//! The CSV import dialog: how the file's columns map onto the table, a preview of the
//! first rows, and the problems that keep it from starting.

use crate::db::Req;
use crate::import;
use crate::ui::state::{short, Dialog, TabKind};
use crate::ui::structure::{modal, modal_title};
use crate::ui::table::{combo, with_view};
use crate::ui::theme;
use crate::ui::widgets::{button, error_box, section_label, segmented, Kind};
use crate::ui::workspace::WorkspaceView;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

fn form_mut(d: &mut Option<Dialog>) -> Option<&mut import::Form> {
    match d {
        Some(Dialog::Import { form, .. }) => Some(form),
        _ => None,
    }
}

impl WorkspaceView {
    pub fn render_import_dialog(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let weak = cx.entity().downgrade();
        let Some(Dialog::Import { table, form, error, .. }) = &self.ws.dialog else { return Empty.into_any_element() };
        let problems = form.problems();
        let error = error.clone();
        // Testing aid: TABLEMUX_TEST_IMPORT_RUN starts the import as soon as the form opens.
        if std::env::var_os("TABLEMUX_TEST_IMPORT_RUN").is_some() && error.is_none() && problems.is_empty() {
            cx.defer_in(_window, |this, _, cx| this.start_import(cx));
        }
        let sub = format!("{} · {}", form.sample.name(), import::size_label(form.sample.size));
        let title = format!("Import into {table}");
        let sep = form.sample.sep;
        let header = form.header;
        let names = form.file_columns();
        let first = form.data().first().cloned().unwrap_or_default();
        let targets = form.targets();
        let map = form.map.clone();
        let col_names: Vec<(String, String)> = form.columns.iter().map(|c| (c.name.clone(), c.data_type.clone())).collect();
        let preview_cols: Vec<(usize, String)> = map.iter().enumerate().filter_map(|(i, m)| m.map(|j| (i, col_names[j].0.clone()))).collect();
        let preview_rows: Vec<Vec<import::Field>> = form.data().iter().take(5).cloned().collect();

        let w = weak.clone();
        let w2 = weak.clone();
        let mut content = v_flex().child(modal_title(&th, &title, &sub)).child(
            h_flex()
                .gap(px(14.0))
                .child(segmented("import-sep", &th, sep, &import::SEPARATORS, None, move |s, window, cx| {
                    with_view(&w, window, cx, |this, _, _| {
                        let r = form_mut(&mut this.ws.dialog).map(|f| f.set_separator(s));
                        if let (Some(r), Some(Dialog::Import { error, .. })) = (r, &mut this.ws.dialog) {
                            *error = r.err();
                        }
                    });
                }))
                .child(Checkbox::new("import-header").checked(header).label("First row has column names").on_click(move |on, window, cx| {
                    let on = *on;
                    with_view(&w2, window, cx, |this, _, _| {
                        if let Some(f) = form_mut(&mut this.ws.dialog) {
                            f.set_header(on);
                        }
                    });
                })),
        );

        // each file column, its first value, and where it goes
        let mut list = v_flex().id("import-map").max_h(px(230.0)).overflow_y_scroll().gap(px(2.0));
        for (i, name) in names.iter().enumerate() {
            let sample = match first.get(i).map(import::Field::text) {
                Some(Some(v)) => div().font_family(theme::mono_font()).text_size(px(11.5)).text_color(th.muted).child(v.replace(['\n', '\r'], " ")),
                _ => div().font_family(theme::mono_font()).text_size(px(11.5)).italic().text_color(th.null_text).child("NULL"),
            };
            let current = map.get(i).copied().flatten();
            let shown = match current {
                Some(j) => col_names[j].0.clone(),
                None => "Skip".to_string(),
            };
            let mut items = vec![("Skip".to_string(), current.is_none())];
            items.extend(targets.iter().map(|&j| (format!("{}  {}", col_names[j].0, col_names[j].1), current == Some(j))));
            let targets2 = targets.clone();
            let w = weak.clone();
            list = list.child(
                h_flex()
                    .h(px(28.0))
                    .child(div().w(px(210.0)).flex_none().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.0)).text_color(th.text).child(name.clone()))
                    .child(div().w(px(190.0)).flex_none().overflow_hidden().whitespace_nowrap().text_ellipsis().child(sample))
                    .child(div().w(px(28.0)).flex_none().text_center().text_color(th.faint).child("→"))
                    .child(combo(("import-col", i), &shown, 220.0, items, move |k, window, cx| {
                        let pick = if k == 0 { None } else { Some(targets2[k - 1]) };
                        with_view(&w, window, cx, |this, _, _| {
                            if let Some(f) = form_mut(&mut this.ws.dialog) {
                                if let Some(m) = f.map.get_mut(i) {
                                    *m = pick;
                                }
                            }
                        });
                    })),
            );
        }
        content = content.child(section_label(&th, "Columns").mt(px(16.0)).mb(px(6.0))).child(list);

        // the first rows as they will land
        if !preview_cols.is_empty() && !preview_rows.is_empty() {
            let mut grid = h_flex().gap(px(22.0)).items_start();
            for (i, c) in &preview_cols {
                let mut col = v_flex().gap(px(5.0)).child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(th.muted).whitespace_nowrap().child(c.clone()));
                for rec in &preview_rows {
                    col = col.child(match rec.get(*i).map(import::Field::text) {
                        Some(Some(v)) => div().font_family(theme::mono_font()).text_size(px(11.5)).text_color(th.text).whitespace_nowrap().child(short(&v.replace(['\n', '\r'], " "), 28)),
                        _ => div().font_family(theme::mono_font()).text_size(px(11.5)).italic().text_color(th.null_text).child("NULL"),
                    });
                }
                grid = grid.child(col);
            }
            content = content.child(section_label(&th, "Preview").mt(px(16.0)).mb(px(6.0))).child(
                div().id("import-preview").w_full().overflow_x_scroll().bg(th.input_bg).border_1().border_color(th.grid_line).rounded(px(8.0)).px(px(12.0)).py(px(8.0)).child(grid),
            );
        }

        let ok = problems.is_empty();
        let mut notes = v_flex().mt(px(12.0)).gap(px(2.0));
        for p in &problems {
            notes = notes.child(div().text_size(px(12.0)).text_color(th.error).child(p.clone()));
        }
        if let Some(e) = &error {
            notes = notes.child(div().mt(px(4.0)).child(error_box(&th, e)));
        }
        if ok && error.is_none() {
            notes = notes.child(div().text_size(px(12.0)).text_color(th.faint).child("The rows go in as one statement: if one fails, nothing is imported."));
        }
        let start = button("import-start", &th, Kind::Primary, None, "Import", None, !ok);
        content = content.child(notes).child(
            h_flex()
                .mt(px(16.0))
                .gap(px(6.0))
                .justify_end()
                .child(button("import-cancel", &th, Kind::Ghost, None, "Cancel", None, false).on_click(cx.listener(|this, _, _, cx| {
                    this.ws.dialog = None;
                    cx.notify();
                })))
                .child(if ok { start.on_click(cx.listener(|this, _, _, cx| this.start_import(cx))) } else { start }),
        );
        modal(&th, "import", 700.0, content).into_any_element()
    }

    /// Sends the import and moves the form into its tab, so a failure can reopen it.
    fn start_import(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Import { form, .. }) = &self.ws.dialog else { return };
        if !form.problems().is_empty() {
            return;
        }
        let Some(Dialog::Import { tab, schema, table, form, .. }) = self.ws.dialog.take() else { return };
        let spec = form.spec();
        let size = spec.size;
        self.ws.db.send(Req::Import { tab, schema, table, spec });
        if let Some(TabKind::Table(t)) = self.ws.tab_mut(tab).map(|t| &mut t.kind) {
            t.import = Some((0, 0, size));
            t.import_form = Some(form);
        }
        cx.notify();
    }
}

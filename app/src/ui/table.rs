//! A table tab: its rows in the grid, filters, paging, pending changes and the bars
//! around them.

use crate::ui::grid::{GridCol, GridSpec};
use crate::ui::state::{is_numeric_type, TabKind};
use crate::ui::workspace::WorkspaceView;
use gpui_kit::*;

/// What table tabs keep between frames.
#[derive(Default)]
pub struct TableUi {}

impl WorkspaceView {
    pub fn render_table_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(TabKind::Table(t)) = self.ws.tabs.iter().find(|t| t.id == id).map(|t| &t.kind) else { return Empty.into_any_element() };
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
        let spec = GridSpec { tab: id, columns, n_rows: t.row_count(), editable: t.kind.editable(), row_numbers: true, first_row_number: t.offset, row_menu: &[] };
        self.render_grid(spec, window, cx)
    }
}

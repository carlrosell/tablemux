//! The connection list shown at start.

use crate::ui::state::{ConnForm, TestState, Welcome};
use crate::ui::theme;
use crate::ui::TableMux;
use gpui_kit::component::button::Button;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

/// Opens the form for a new connection.
pub fn open_new_form(w: &mut Welcome) {
    let conn = crate::model::Connection::default();
    w.form = Some(ConnForm { limit_text: String::new(), conn, is_new: true, test: TestState::Idle, show_bootstrap: false, secrets_read: true });
}

impl TableMux {
    pub fn render_welcome(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = theme::get(cx).clone();
        let mut list = v_flex().gap(px(8.0)).p(px(40.0));
        for (i, c) in self.store.connections.iter().enumerate() {
            let conn = c.clone();
            list = list.child(
                h_flex()
                    .gap(px(12.0))
                    .child(div().text_color(th.text).child(c.display_name()))
                    .child(Button::new(("connect", i)).label("Connect").on_click(cx.listener(move |this, _, window, cx| this.connect(conn.clone(), window, cx)))),
            );
        }
        list.into_any_element()
    }
}

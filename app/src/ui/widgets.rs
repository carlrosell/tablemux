//! The small pieces every screen shares, in TableMux's own look: buttons, icon buttons,
//! segmented controls, chips, section labels, search fields, error boxes and spinners.
//!
//! Each returns a GPUI element; the caller adds the handlers (`.on_click(...)`).

use crate::ui::icons::Icon;
use crate::ui::theme::{self, Theme};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

/// A 28-point button: an optional icon, a label and an optional shortcut hint ("⌘S").
/// When `disabled` it ignores clicks and looks faded.
pub fn button(id: impl Into<ElementId>, th: &Theme, kind: Kind, icon: Option<Icon>, text: &str, hint: Option<&str>, disabled: bool) -> Stateful<Div> {
    let (fg, bg, bg_hover, border) = match kind {
        Kind::Primary => (th.on_accent, th.accent, th.accent_hover, None),
        Kind::Danger => (theme::hex(0xFFFFFF), th.error, th.error.opacity(0.9), None),
        Kind::Secondary => (th.text, th.elevated, if th.dark { theme::hex(0x24272F) } else { theme::hex(0xF3F4F6) }, Some(th.grid_line)),
        Kind::Ghost => (th.muted, gpui_kit::transparent_black(), th.hover, None),
    };
    let filled = matches!(kind, Kind::Primary | Kind::Danger);
    let fg = if disabled && !filled { th.faint } else { fg };
    let hint_color = if kind == Kind::Primary { theme::hex(0xFFFFFF).opacity(0.67) } else { th.faint };
    let pad = if text.is_empty() { 7.0 } else { 12.0 };
    let ghost = kind == Kind::Ghost;
    let text_c = th.text;
    let mut b = h_flex()
        .id(id)
        .flex_none()
        .h(px(28.0))
        .px(px(pad))
        .gap(px(7.0))
        .rounded(px(7.0))
        .bg(bg)
        .text_color(fg)
        .text_size(px(13.0))
        .whitespace_nowrap()
        .when_some(border, |d, c| d.border_1().border_color(c))
        .when_some(icon, |d, i| d.child(i.kit().size(px(14.0))))
        .when(!text.is_empty(), |d| d.child(text.to_string()))
        .when_some(hint, |d, h| d.child(div().ml(px(1.0)).text_size(px(11.5)).text_color(hint_color).child(theme::keys(h))));
    if disabled {
        b = b.opacity(if filled { 0.5 } else { 0.7 });
    } else {
        b = b.cursor_pointer().hover(move |s| {
            let s = s.bg(bg_hover);
            if ghost { s.text_color(text_c) } else { s }
        });
    }
    b
}

/// A square button with just an icon, highlighted when `active`, with a tooltip.
pub fn icon_button(id: impl Into<ElementId>, th: &Theme, icon: Icon, tip: &str, active: bool) -> Stateful<Div> {
    icon_button_sized(id, th, icon, tip, active, 28.0, 15.0)
}

pub fn icon_button_sized(id: impl Into<ElementId>, th: &Theme, icon: Icon, tip: &str, active: bool, size: f32, icon_size: f32) -> Stateful<Div> {
    let tip = tip.to_string();
    let hover = th.hover;
    let text = th.text;
    div()
        .id(id)
        .flex_none()
        .size(px(size))
        .rounded(px(7.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(if active { th.accent } else { th.muted })
        .when(active, |d| d.bg(th.accent_soft))
        .hover(move |s| if active { s } else { s.bg(hover).text_color(text) })
        .child(icon.kit().size(px(icon_size)))
        .when(!tip.is_empty(), |d| d.tooltip(move |window, cx| Tooltip::new(theme::keys(&tip)).build(window, cx)))
}

/// A segmented control. `on_pick` hears the option clicked (not the one already chosen).
pub fn segmented<T: PartialEq + Copy + 'static>(
    id: &str,
    th: &Theme,
    value: T,
    options: &[(T, &str)],
    width: Option<f32>,
    on_pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Div {
    let on_pick = std::rc::Rc::new(on_pick);
    let track = if th.dark { theme::hex(0x060709) } else { gpui_kit::black().opacity(0.04) };
    let n = options.len().max(1) as f32;
    let seg_w = width.map(|w| ((w - 6.0 - 2.0 * (n - 1.0)) / n).max(40.0));
    let mut row = h_flex().flex_none().h(px(30.0)).p(px(3.0)).gap(px(2.0)).rounded(px(9.0)).bg(track);
    if th.dark {
        row = row.border_1().border_color(gpui_kit::white().opacity(0.024));
    }
    for (i, (v, label)) in options.iter().enumerate() {
        let selected = *v == value;
        let v = *v;
        let on_pick = on_pick.clone();
        let text = th.text;
        let fill = if th.dark { theme::hex(0x2B2F38) } else { theme::hex(0xFFFFFF) };
        let edge = if th.dark { gpui_kit::white().opacity(0.055) } else { gpui_kit::black().opacity(0.063) };
        row = row.child(
            div()
                .id(SharedString::from(format!("{id}-{i}")))
                .h_full()
                .when_some(seg_w, |d, w| d.w(px(w)))
                .when(seg_w.is_none(), |d| d.px(px(13.0)))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.0))
                .text_size(px(12.5))
                .whitespace_nowrap()
                .text_color(if selected { th.text } else { th.muted })
                .when(selected, |d| d.bg(fill).border_1().border_color(edge).shadow(vec![BoxShadow {
                    color: gpui_kit::black().opacity(if th.dark { 0.27 } else { 0.07 }),
                    offset: point(px(0.0), px(1.0)),
                    blur_radius: px(1.0),
                    spread_radius: px(0.0),
                    inset: false,
                }]))
                .when(!selected, |d| {
                    d.cursor_pointer().hover(move |s| s.text_color(text.opacity(0.85))).on_click(move |_, window, cx| on_pick(v, window, cx))
                })
                .child(label.to_string()),
        );
    }
    row
}

/// A small rounded label, e.g. a tag or a count.
pub fn chip(text: &str, fg: Hsla, bg: Hsla, size: f32) -> Div {
    div().flex_none().px(px(6.0)).py(px(2.0)).rounded_full().bg(bg).text_color(fg).text_size(px(size)).whitespace_nowrap().child(text.to_string())
}

/// Uppercase, spaced-out label for sections.
pub fn section_label(th: &Theme, text: &str) -> Div {
    div().text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(th.faint).child(text.to_uppercase())
}

/// A text field with a search icon inside it.
pub fn search_input(th: &Theme, input: &Entity<InputState>) -> Input {
    Input::new(input).prefix(Icon::Search.kit().size(px(13.0)).text_color(th.faint)).small()
}

/// Error box with a red edge.
pub fn error_box(th: &Theme, text: &str) -> Div {
    div()
        .w_full()
        .bg(th.error_soft)
        .border_1()
        .border_color(th.error.opacity(0.35))
        .rounded(px(8.0))
        .px(px(12.0))
        .py(px(10.0))
        .text_color(th.error)
        .text_size(px(12.5))
        .child(text.to_string())
}

/// A spinner with a short label under it, centered in the space it gets.
pub fn loading(th: &Theme, label: &str, size: f32) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(12.0))
        .child(Spinner::new().with_size(px(size)).color(th.accent))
        .child(div().text_size(px(12.5)).text_color(th.muted).child(label.to_string()))
}

/// A thin line between groups in a bar.
pub fn vsep(th: &Theme) -> Div {
    div().flex_none().w(px(1.0)).h(px(18.0)).mx(px(4.0)).bg(th.grid_line)
}

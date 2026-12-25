//! Text fields that keep their state between frames: each is created the first time it
//! is drawn, under a key, and reports its text back to the view that owns it.

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::{App, AppContext, Context, Entity, SharedString, Subscription, Window};
use std::collections::HashMap;

/// The text box of a database value. A one-line box silently drops line breaks and tabs,
/// which would change the value just by opening it, so values with those get a text area.
#[derive(Clone)]
pub enum ValueBox {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
}

impl ValueBox {
    /// True when a one-line box would lose part of `text`.
    pub fn needs_area(text: &str) -> bool {
        text.contains(['\n', '\r', '\t'])
    }

    pub fn value(&self, cx: &App) -> String {
        match self {
            ValueBox::Line(i) => i.read(cx).value().to_string(),
            ValueBox::Area(i) => i.read(cx).value().to_string(),
        }
    }

    pub fn set_value(&self, text: String, window: &mut Window, cx: &mut App) {
        match self {
            ValueBox::Line(i) => i.update(cx, |i, cx| i.set_value(text, window, cx)),
            ValueBox::Area(i) => i.update(cx, |i, cx| i.set_value(text, window, cx)),
        }
    }

    pub fn set_placeholder(&self, text: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
        match self {
            ValueBox::Line(i) => i.update(cx, |i, cx| i.set_placeholder(text, window, cx)),
            ValueBox::Area(i) => i.update(cx, |i, cx| i.set_placeholder(text, window, cx)),
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        match self {
            ValueBox::Line(i) => i.update(cx, |i, cx| i.focus(window, cx)),
            ValueBox::Area(i) => i.update(cx, |i, cx| i.focus(window, cx)),
        }
    }

    pub fn select_all(&self, window: &mut Window, cx: &mut App) {
        match self {
            ValueBox::Line(i) => i.update(cx, |i, cx| i.select_all(window, cx)),
            ValueBox::Area(i) => i.update(cx, |i, cx| i.select_all(window, cx)),
        }
    }
}

struct Field {
    input: ValueBox,
    _sub: Subscription,
}

pub struct Fields<V> {
    map: HashMap<String, Field>,
    _v: std::marker::PhantomData<V>,
}

impl<V> Default for Fields<V> {
    fn default() -> Self {
        Fields { map: HashMap::new(), _v: std::marker::PhantomData }
    }
}

/// Why a field reported its text.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FieldEvent {
    Changed,
    /// Return was pressed (the text is reported too).
    Enter,
    Focus,
    Blur,
}

impl<V: 'static> Fields<V> {
    /// The field `key`, made with `make` the first time. `on` hears every change, Return,
    /// focus and blur, with the field's text.
    pub fn input(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<V>,
        make: impl FnOnce(InputState) -> InputState,
        on: impl Fn(&mut V, FieldEvent, String, &mut Window, &mut Context<V>) + 'static,
    ) -> Entity<InputState> {
        if let Some(Field { input: ValueBox::Line(i), .. }) = self.map.get(key) {
            return i.clone();
        }
        let input = cx.new(|cx| make(InputState::new(window, cx)));
        let sub = cx.subscribe_in(&input, window, move |this, input, ev: &InputEvent, window, cx| {
            let kind = match ev {
                InputEvent::Change => FieldEvent::Changed,
                InputEvent::PressEnter { .. } => FieldEvent::Enter,
                InputEvent::Focus => FieldEvent::Focus,
                InputEvent::Blur => FieldEvent::Blur,
            };
            let text = input.read(cx).value().to_string();
            on(this, kind, text, window, cx);
        });
        self.map.insert(key.to_string(), Field { input: ValueBox::Line(input.clone()), _sub: sub });
        input
    }

    /// The field `key` for a database value, made to hold `text` exactly the first time.
    /// It stays the same box while its text changes, so typing keeps the focus.
    pub fn value(
        &mut self,
        key: &str,
        text: String,
        window: &mut Window,
        cx: &mut Context<V>,
        on: impl Fn(&mut V, String, &mut Window, &mut Context<V>) + 'static,
    ) -> ValueBox {
        if let Some(f) = self.map.get(key) {
            return f.input.clone();
        }
        if !ValueBox::needs_area(&text) {
            let input = self.input(key, window, cx, |s| s.default_value(text), move |this, ev, text, window, cx| {
                if ev == FieldEvent::Changed {
                    on(this, text, window, cx);
                }
            });
            return ValueBox::Line(input);
        }
        let input = cx.new(|cx| TextareaState::new(window, cx).rows(3).default_value(text));
        let sub = cx.subscribe_in(&input, window, move |this, input, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                on(this, text, window, cx);
            }
        });
        let input = ValueBox::Area(input);
        self.map.insert(key.to_string(), Field { input: input.clone(), _sub: sub });
        input
    }

    pub fn get(&self, key: &str) -> Option<&ValueBox> {
        self.map.get(key).map(|f| &f.input)
    }

    /// Sets a field's text from outside (it reports the change like typing would).
    pub fn set(&self, key: &str, text: &str, window: &mut Window, cx: &mut Context<V>) {
        if let Some(f) = self.map.get(key) {
            f.input.set_value(text.to_string(), window, cx);
        }
    }

    /// Makes the database value field `key` show `text`, keeping the field (and its focus and
    /// cursor) where it can. One that can't hold `text` is made afresh next time.
    pub fn refill(&mut self, key: &str, text: &str, window: &mut Window, cx: &mut Context<V>) {
        let Some(f) = self.map.get(key) else { return };
        if matches!(f.input, ValueBox::Line(_)) && ValueBox::needs_area(text) {
            self.map.remove(key);
        } else if f.input.value(cx) != text {
            f.input.set_value(text.to_string(), window, cx);
        }
    }

    /// Forgets fields whose key starts with `prefix`; they're made afresh next time.
    pub fn forget(&mut self, prefix: &str) {
        self.map.retain(|k, _| !k.starts_with(prefix));
    }

    pub fn focus(&self, key: &str, window: &mut Window, cx: &mut Context<V>) {
        if let Some(f) = self.map.get(key) {
            f.input.focus(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn values_a_one_line_box_would_change_get_a_text_area() {
        for text in ["one\ntwo", "one\r\ntwo", "one\ttwo", "\n"] {
            assert!(ValueBox::needs_area(text), "{text:?}");
        }
        for text in ["", "one two", "  spaced  ", "åäö"] {
            assert!(!ValueBox::needs_area(text), "{text:?}");
        }
    }
}

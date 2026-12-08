//! Text fields that keep their state between frames: each is created the first time it
//! is drawn, under a key, and reports its text back to the view that owns it.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AppContext, Context, Entity, Subscription, Window};
use std::collections::HashMap;

struct Field {
    input: Entity<InputState>,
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
        if let Some(f) = self.map.get(key) {
            return f.input.clone();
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
        self.map.insert(key.to_string(), Field { input: input.clone(), _sub: sub });
        input
    }

    pub fn get(&self, key: &str) -> Option<&Entity<InputState>> {
        self.map.get(key).map(|f| &f.input)
    }

    /// Sets a field's text from outside (it reports the change like typing would).
    pub fn set(&self, key: &str, text: &str, window: &mut Window, cx: &mut Context<V>) {
        if let Some(f) = self.map.get(key) {
            let text = text.to_string();
            f.input.update(cx, |i, cx| i.set_value(text, window, cx));
        }
    }

    /// Forgets fields whose key starts with `prefix`; they're made afresh next time.
    pub fn forget(&mut self, prefix: &str) {
        self.map.retain(|k, _| !k.starts_with(prefix));
    }

    pub fn focus(&self, key: &str, window: &mut Window, cx: &mut Context<V>) {
        if let Some(f) = self.map.get(key) {
            f.input.update(cx, |i, cx| i.focus(window, cx));
        }
    }
}

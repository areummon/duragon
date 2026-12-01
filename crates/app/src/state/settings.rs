use duragon_core::model::Settings;
use gpui_kit::Context;

use crate::theme;

/// The saved settings. The optimistic save lane with its consent question comes with P6.
#[derive(Default)]
pub struct SettingsStore {
    value: Settings,
}

impl SettingsStore {
    pub fn value(&self) -> &Settings {
        &self.value
    }

    pub(super) fn load(&mut self, value: Settings, cx: &mut Context<Self>) {
        self.value = value;
        self.changed(cx);
    }

    pub fn about_updated(&mut self, about: String, cx: &mut Context<Self>) {
        self.value.about_you = about;
        cx.notify();
    }

    fn changed(&self, cx: &mut Context<Self>) {
        let s = &self.value;
        let inputs = (s.appearance, s.ink_colour, s.lettering, s.text_size);
        cx.defer(move |cx| {
            theme::update_inputs(cx, |i| {
                (i.appearance, i.ink, i.lettering, i.text_size) = inputs;
            })
        });
        cx.notify();
    }
}

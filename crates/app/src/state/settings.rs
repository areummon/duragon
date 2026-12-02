use duragon_core::model::Settings;
use gpui_kit::Context;

use crate::services::Services;
use crate::theme;

/// The saved settings. The consent-dialog `SavePlan` serial lane joins in P6;
/// P4 persists non-credential shell preferences (`sidebar_open`, `page_width`, `just_my_words`).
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

    pub fn update(&mut self, patch: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        patch(&mut self.value);
        self.changed(cx);
        let snapshot = self.value.clone();
        Services::query(cx, move |s| s.db.save_settings(&snapshot)).detach();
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

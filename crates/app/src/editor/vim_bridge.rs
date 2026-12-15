//! Bridge between GPUI key events, `NoteEditor`, app-level `Models`, and the pure
//! `duragon_editor::vim::Vim` state machine (design 3.2, 3.5; spec 7.10).
use duragon_core::model::{NoteMetaPatch, ReadingMode};
use duragon_editor::vim::{AppIntent, Pending, VimEnv, VimKey, VimMode, VimOutcome};
use gpui_kit::{App, ClipboardItem, Context, Focusable, KeyDownEvent, Keystroke, Window};

use super::find_bar::ActiveFindBar;
use super::view::NoteEditor;
use crate::state::{CustomizePage, Layer, Modal, Models};

/// Translates a GPUI [`Keystroke`] into the normalized [`VimKey`] expected by [`duragon_editor::vim::Vim`].
pub fn vim_key_from_keystroke(k: &Keystroke) -> VimKey {
    let ctrl = k.modifiers.control;
    let alt = k.modifiers.alt;
    let meta = k.modifiers.platform;
    let lower = k.key.to_ascii_lowercase();

    let key = match lower.as_str() {
        "escape" | "esc" => "Escape".to_string(),
        "backspace" => "Backspace".to_string(),
        "delete" => "Delete".to_string(),
        "enter" | "return" => "Enter".to_string(),
        "tab" => "Tab".to_string(),
        "left" | "arrowleft" => "ArrowLeft".to_string(),
        "right" | "arrowright" => "ArrowRight".to_string(),
        "up" | "arrowup" => "ArrowUp".to_string(),
        "down" | "arrowdown" => "ArrowDown".to_string(),
        "home" => "Home".to_string(),
        "end" => "End".to_string(),
        "pageup" => "PageUp".to_string(),
        "pagedown" => "PageDown".to_string(),
        "space" => " ".to_string(),
        "shift" => "Shift".to_string(),
        "control" | "ctrl" => "Control".to_string(),
        "alt" | "option" => "Alt".to_string(),
        "meta" | "super" | "cmd" | "command" => "Meta".to_string(),
        "capslock" => "CapsLock".to_string(),
        "dead" => "Dead".to_string(),
        _ if !ctrl && !alt && !meta => {
            if let Some(ch) = k.key_char.as_deref().filter(|s| !s.is_empty() && !s.chars().all(char::is_control)) {
                ch.to_string()
            } else if k.modifiers.shift && k.key.len() == 1 {
                shifted_fallback(&k.key)
            } else {
                k.key.clone()
            }
        }
        _ => lower,
    };

    VimKey { key, ctrl, alt, meta }
}

/// Fallback shift mapping for synthetic keystrokes (`simulate_keystrokes`) that omit `key_char`.
fn shifted_fallback(key: &str) -> String {
    match key {
        "4" => "$".to_string(),
        "6" => "^".to_string(),
        s => s.to_ascii_uppercase(),
    }
}

impl NoteEditor {
    /// Whether Vim mode is currently active (reads `SettingsStore`, or `vim_override` in standalone tests).
    pub fn vim_enabled(&self, cx: &App) -> bool {
        if let Some(v) = self.vim_override {
            return v;
        }
        cx.try_global::<Models>().is_some_and(|m| m.settings.read(cx).value().vim_mode)
    }

    /// Whether an IME composition is underway; Escape then belongs to the IME (`App.svelte`: `!e.isComposing`).
    pub fn is_composing(&self) -> bool {
        self.marked_range.is_some()
    }

    pub fn vim_mode(&self) -> VimMode {
        self.vim.mode
    }

    pub fn vim_pending(&self) -> Pending {
        self.vim.pending
    }

    /// Overrides Vim mode for standalone editor tests without `Models`.
    pub fn set_vim_enabled(&mut self, on: bool, cx: &mut Context<Self>) {
        self.vim_override = Some(on);
        if on {
            self.vim.reset(VimMode::Normal);
        }
        cx.notify();
    }

    /// Sets the current Vim mode (used by parity states and integration tests).
    pub fn set_vim_mode(&mut self, mode: VimMode, cx: &mut Context<Self>) {
        self.vim.reset(mode);
        cx.notify();
    }

    /// True when Vim mode is active and NOT in Insert mode, so `EntityInputHandler` must reject text input.
    pub(crate) fn vim_blocks_text_input(&self, cx: &App) -> bool {
        self.vim_enabled(cx) && self.vim.mode != VimMode::Insert
    }

    /// True when Vim mode is active and in Normal mode, so the 7px block caret renders (spec 7.9).
    pub(crate) fn vim_block_caret(&self, cx: &App) -> bool {
        self.vim_enabled(cx) && self.vim.mode == VimMode::Normal
    }

    /// Capture-phase key handler for Vim mode on `NoteEditor`.
    /// Runs before `on_action` bindings and `EntityInputHandler`, stopping propagation only when
    /// Vim consumes the key.
    pub(crate) fn on_vim_key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_handle(cx).is_focused(window) || !self.vim_enabled(cx) {
            return;
        }
        let key = vim_key_from_keystroke(&e.keystroke);
        let composing = self.marked_range.is_some();
        let find_open = cx
            .try_global::<Models>()
            .is_some_and(|m| m.layers.read(cx).is_open(&Layer::FindBar));
        let outcome = {
            let geo = self.geometry.borrow();
            let mut env = VimEnv::new(self.now_ms(), &*geo);
            env.composing = composing;
            env.inline_menu_open = self.inline_menu().is_open();
            env.find_open = find_open;
            env.has_find_query = !self.find_state().query.is_empty();
            self.vim.key(&key, &self.state, &env)
        };

        match outcome {
            VimOutcome::Pass => {}
            VimOutcome::Handled => {
                cx.stop_propagation();
                window.prevent_default();
                cx.notify();
            }
            VimOutcome::Edit { tr, yank } => {
                cx.stop_propagation();
                window.prevent_default();
                if let Some(text) = yank {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                self.dispatch(*tr, cx);
            }
            VimOutcome::App(intent) => {
                cx.stop_propagation();
                window.prevent_default();
                self.dispatch_app_intent(intent, window, cx);
                cx.notify();
            }
        }
    }

    fn dispatch_app_intent(&mut self, intent: AppIntent, window: &mut Window, cx: &mut Context<Self>) {
        if let AppIntent::Yank(text) = intent {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            return;
        }
        let Some(models) = cx.try_global::<Models>().cloned() else {
            return;
        };
        match intent {
            AppIntent::OpenFind => {
                self.open_find_blank(cx);
                let already_open = models.layers.read(cx).is_open(&Layer::FindBar);
                models.layers.update(cx, |l, cx| l.open(Layer::FindBar, window, cx));
                if already_open {
                    if let Some(bar) = cx.try_global::<ActiveFindBar>().and_then(|g| g.0.upgrade()) {
                        bar.update(cx, |b, cx| b.reset_blank(window, cx));
                    }
                }
            }
            AppIntent::FindNext => self.step_find_to_cursor(true, cx),
            AppIntent::FindPrev => self.step_find_to_cursor(false, cx),
            AppIntent::ClearFindHighlights => self.close_find(cx),
            AppIntent::ToggleChat => {
                models.session.update(cx, |s, cx| s.toggle_chat(window, cx));
            }
            AppIntent::OpenCustomize => {
                models.layers.update(cx, |l, cx| {
                    l.open(Layer::Modal(Modal::Customize(CustomizePage::General)), window, cx);
                });
            }
            AppIntent::ToggleWeb => {
                if let Some(web_on) = models.session.read(cx).scope().map(|s| s.note.read(cx).note.web_on) {
                    let patch = NoteMetaPatch { web_on: Some(!web_on), ..Default::default() };
                    models.session.update(cx, |s, cx| s.update_meta(patch, cx));
                }
            }
            AppIntent::ToggleVoice => {
                if let Some(voice_on) = models.session.read(cx).scope().map(|s| s.note.read(cx).note.voice_on) {
                    let patch = NoteMetaPatch { voice_on: Some(!voice_on), ..Default::default() };
                    models.session.update(cx, |s, cx| s.update_meta(patch, cx));
                }
            }
            AppIntent::ToggleReading => {
                if let Some(mode) = models.session.read(cx).scope().map(|s| s.note.read(cx).note.mode) {
                    let next = if mode == ReadingMode::Thinks { ReadingMode::Asks } else { ReadingMode::Thinks };
                    let patch = NoteMetaPatch { mode: Some(next), ..Default::default() };
                    models.session.update(cx, |s, cx| s.update_meta(patch, cx));
                }
            }
            AppIntent::ToggleJustMyWords => {
                models.session.update(cx, |s, cx| s.toggle_just_my_words(cx));
            }
            AppIntent::Yank(_) => unreachable!(),
        }
    }
}

//! App-wide shortcuts and the single keystroke interceptor.
//!
//! `APP_ACTIONS` is the single source of truth for the 9 rebindable app shortcuts (matching, sidebar
//! hints, Customize → Keyboard, and Help all derive from it). `KEYMAP` pairs it with the fixed global
//! shortcuts table for help and introspection.
use std::collections::BTreeMap;
use std::path::Path;

use gpui_kit::{App, Context, EventEmitter, Focusable, Keystroke, Window};
use serde::{Deserialize, Serialize};

use super::layers::{CustomizePage, Layer, Modal};
use super::Models;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub enum AppAction {
    #[serde(rename = "find-note")]
    FindNote,
    #[serde(rename = "new-note")]
    NewNote,
    #[serde(rename = "toggle-chat")]
    ToggleChat,
    #[serde(rename = "open-customize")]
    OpenCustomize,
    #[serde(rename = "find-in-note")]
    FindInNote,
    #[serde(rename = "copy-note")]
    CopyNote,
    #[serde(rename = "export-note")]
    ExportNote,
    #[serde(rename = "just-my-words")]
    JustMyWords,
    #[serde(rename = "riddle-selection")]
    RiddleSelection,
}

impl AppAction {
    pub const fn id(self) -> &'static str {
        match self {
            Self::FindNote => "find-note",
            Self::NewNote => "new-note",
            Self::ToggleChat => "toggle-chat",
            Self::OpenCustomize => "open-customize",
            Self::FindInNote => "find-in-note",
            Self::CopyNote => "copy-note",
            Self::ExportNote => "export-note",
            Self::JustMyWords => "just-my-words",
            Self::RiddleSelection => "riddle-selection",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        APP_ACTIONS.iter().find(|a| a.action.id() == id).map(|a| a.action)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Navigation,
    Note,
}

#[derive(Clone, Copy, Debug)]
pub struct ActionSpec {
    pub action: AppAction,
    pub label: &'static str,
    pub scope: Scope,
    pub default_chord: &'static str,
}

/// The one list of rebindable app actions.
pub static APP_ACTIONS: &[ActionSpec] = &[
    ActionSpec { action: AppAction::FindNote, label: "Find or start a note", scope: Scope::Navigation, default_chord: "mod+k" },
    ActionSpec { action: AppAction::NewNote, label: "New note", scope: Scope::Navigation, default_chord: "mod+n" },
    ActionSpec { action: AppAction::ToggleChat, label: "Open or close chat", scope: Scope::Navigation, default_chord: "mod+j" },
    ActionSpec { action: AppAction::OpenCustomize, label: "Open settings", scope: Scope::Navigation, default_chord: "mod+," },
    ActionSpec { action: AppAction::FindInNote, label: "Find in this note", scope: Scope::Note, default_chord: "mod+f" },
    ActionSpec { action: AppAction::CopyNote, label: "Copy this note", scope: Scope::Note, default_chord: "mod+shift+c" },
    ActionSpec { action: AppAction::ExportNote, label: "Export this note", scope: Scope::Note, default_chord: "mod+shift+e" },
    ActionSpec { action: AppAction::JustMyWords, label: "Just my words", scope: Scope::Note, default_chord: "mod+shift+." },
    ActionSpec { action: AppAction::RiddleSelection, label: "Ask Mind about selection", scope: Scope::Note, default_chord: "mod+enter" },
];

/// Fixed global key rules, paired with [`APP_ACTIONS`].
#[derive(Clone, Copy, Debug)]
pub struct KeyRule {
    pub chord: &'static str,
    pub label: &'static str,
}

pub static KEYMAP: &[KeyRule] = &[
    KeyRule { chord: "escape", label: "Close the newest open surface" },
    KeyRule { chord: "tab", label: "Next control / indent" },
    KeyRule { chord: "shift+tab", label: "Previous control / outdent" },
    KeyRule { chord: "alt", label: "Hold to speak · tap twice for hands-free" },
];

/// Canonical cross-platform chord: fixed modifier order `mod`, `alt`, `shift`,
/// followed by the lowercased key name. `mod` matches both Ctrl and Cmd (platform).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Chord {
    pub mod_key: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String,
}

impl Chord {
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if s.is_empty() {
            return None;
        }
        let mut parts: Vec<&str> = s.split('+').collect();
        let mut key = parts.pop()?.to_ascii_lowercase();
        if key.is_empty() && parts.last() == Some(&"") {
            parts.pop();
            key = "+".into();
        }
        if key.is_empty() {
            return None;
        }
        let (mut mod_key, mut alt, mut shift) = (false, false, false);
        for p in parts {
            match p.to_ascii_lowercase().as_str() {
                "mod" | "ctrl" | "cmd" | "secondary" => mod_key = true,
                "alt" | "opt" => alt = true,
                "shift" => shift = true,
                _ => return None,
            }
        }
        Some(Self { mod_key, alt, shift, key })
    }

    pub fn from_keystroke(k: &Keystroke) -> Self {
        let mod_key = k.modifiers.control || k.modifiers.platform;
        let alt = k.modifiers.alt;
        let shift = k.modifiers.shift;
        let has_mod_or_alt = mod_key || alt;
        let raw = k.key.to_ascii_lowercase();
        let key: String = match raw.as_str() {
            "tab" => "tab".into(),
            "space" | " " => "space".into(),
            "enter" | "return" => "enter".into(),
            "escape" | "esc" => "escape".into(),
            // Physical punctuation under Shift (spec 8.1).
            ">" if has_mod_or_alt && shift => ".".into(),
            "<" if has_mod_or_alt && shift => ",".into(),
            other => other.into(),
        };
        if !has_mod_or_alt && key.chars().count() == 1 && key != "space" {
            return Self { mod_key: false, alt: false, shift: false, key };
        }
        Self { mod_key, alt, shift, key }
    }

    /// Canonical string representation.
    pub fn canonical(&self) -> String {
        let mut parts = Vec::with_capacity(4);
        if self.mod_key {
            parts.push("mod");
        }
        if self.alt {
            parts.push("alt");
        }
        if self.shift {
            parts.push("shift");
        }
        parts.push(self.key.as_str());
        parts.join("+")
    }

    /// Reserved keys that cannot be rebound to app actions.
    pub fn is_reserved(&self) -> bool {
        if self.key.is_empty() {
            return true;
        }
        if !self.mod_key && !self.alt {
            if self.key == "escape" || self.key == "tab" {
                return true;
            }
            if !self.shift && is_function_key(&self.key) {
                return false;
            }
            return true;
        }
        false
    }

    /// Platform display label: e.g. `"Ctrl K"` on Linux/Windows, `"⌘K"` on macOS.
    pub fn format_label(&self) -> String {
        self.format_for_mac(cfg!(target_os = "macos"))
    }

    pub fn format_for_mac(&self, mac: bool) -> String {
        let glyph = match self.key.as_str() {
            "up" | "arrowup" => "↑".to_string(),
            "down" | "arrowdown" => "↓".to_string(),
            "left" | "arrowleft" => "←".to_string(),
            "right" | "arrowright" => "→".to_string(),
            "enter" => "↵".to_string(),
            "tab" => "⇥".to_string(),
            "escape" => "Esc".to_string(),
            "space" => "Space".to_string(),
            "backspace" => "⌫".to_string(),
            "delete" => "Del".to_string(),
            other => other.to_uppercase(),
        };
        let mut tokens: Vec<String> = Vec::with_capacity(4);
        if self.mod_key {
            tokens.push(if mac { "⌘" } else { "Ctrl" }.into());
        }
        if self.alt {
            tokens.push(if mac { "⌥" } else { "Alt" }.into());
        }
        if self.shift {
            tokens.push(if mac { "⇧" } else { "Shift" }.into());
        }
        tokens.push(glyph);
        tokens.join(if mac { "" } else { " " })
    }
}

fn is_function_key(key: &str) -> bool {
    key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=12).contains(&n))
}

/// Returns true when a keystroke's key name is a bare modifier key (ignored while rebinding).
pub fn is_modifier_only_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "control" | "ctrl" | "shift" | "alt" | "option" | "meta" | "super" | "command" | "cmd" | "platform" | "os"
    )
}

#[derive(Clone, Copy, Debug)]
pub struct DispatchedAction(pub AppAction);

pub struct Keymap {
    overrides: BTreeMap<AppAction, Chord>,
    /// The chord in force per `APP_ACTIONS` entry, rebuilt whenever `overrides` changes so matching a keystroke parses nothing.
    effective: Vec<(AppAction, Chord)>,
    has_bare_bindings: bool,
    last_dispatched: Option<AppAction>,
    capturing: bool,
}

impl Default for Keymap {
    fn default() -> Self {
        let mut keymap = Self { overrides: BTreeMap::new(), effective: Vec::new(), has_bare_bindings: false, last_dispatched: None, capturing: false };
        keymap.rebuild();
        keymap
    }
}

impl EventEmitter<DispatchedAction> for Keymap {}

impl Keymap {
    pub fn load_from_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return;
        };
        let Ok(map) = serde_json::from_str::<BTreeMap<String, String>>(&raw) else {
            return;
        };
        self.overrides.clear();
        for (id, binding) in map {
            let Some(action) = AppAction::from_id(&id) else {
                continue;
            };
            let Some(chord) = Chord::parse(&binding) else {
                continue;
            };
            if chord.is_reserved() || chord == default_chord(action) {
                continue;
            }
            self.overrides.insert(action, chord);
        }
        self.rebuild();
        cx.notify();
    }

    fn rebuild(&mut self) {
        self.effective = APP_ACTIONS
            .iter()
            .map(|spec| (spec.action, self.overrides.get(&spec.action).cloned().unwrap_or_else(|| default_chord(spec.action))))
            .collect();
        self.has_bare_bindings = self.effective.iter().any(|(_, c)| !c.mod_key && !c.alt);
    }

    pub fn chord_for(&self, action: AppAction) -> Chord {
        self.effective.iter().find(|(a, _)| *a == action).map_or_else(|| default_chord(action), |(_, c)| c.clone())
    }

    pub fn label_for(&self, action: AppAction) -> String {
        self.chord_for(action).format_label()
    }

    pub fn match_keystroke(&self, keystroke: &Keystroke) -> Option<AppAction> {
        let has_mod_or_alt = keystroke.modifiers.control || keystroke.modifiers.platform || keystroke.modifiers.alt;
        if !has_mod_or_alt {
            if !self.has_bare_bindings {
                return None;
            }
            if !self.effective.iter().any(|(_, c)| !c.mod_key && !c.alt && c.key.eq_ignore_ascii_case(&keystroke.key)) {
                return None;
            }
        }
        let chord = Chord::from_keystroke(keystroke);
        self.effective.iter().find(|(_, c)| *c == chord).map(|(a, _)| *a)
    }

    pub fn set_override(&mut self, action: AppAction, chord: Chord, cx: &mut Context<Self>) -> Result<(), String> {
        if chord.is_reserved() {
            return Err("Use a modifier chord (Ctrl/⌘ or Alt) or a function key.".into());
        }
        if let Some(conflict) = APP_ACTIONS.iter().find(|spec| spec.action != action && self.chord_for(spec.action) == chord) {
            return Err(format!("Already used by “{}”.", conflict.label));
        }
        if chord == default_chord(action) {
            self.overrides.remove(&action);
        } else {
            self.overrides.insert(action, chord);
        }
        self.rebuild();
        self.persist(cx);
        cx.notify();
        Ok(())
    }

    pub fn reset(&mut self, action: AppAction, cx: &mut Context<Self>) {
        if self.overrides.remove(&action).is_some() {
            self.rebuild();
            self.persist(cx);
            cx.notify();
        }
    }

    pub fn reset_all(&mut self, cx: &mut Context<Self>) {
        if !self.overrides.is_empty() {
            self.overrides.clear();
            self.rebuild();
            self.persist(cx);
            cx.notify();
        }
    }

    pub fn record_dispatch(&mut self, action: AppAction, cx: &mut Context<Self>) {
        self.last_dispatched = Some(action);
        cx.emit(DispatchedAction(action));
        cx.notify();
    }

    pub fn last_dispatched(&self) -> Option<AppAction> {
        self.last_dispatched
    }

    pub fn is_overridden(&self, action: AppAction) -> bool {
        self.overrides.contains_key(&action)
    }

    pub fn has_any_override(&self) -> bool {
        !self.overrides.is_empty()
    }

    pub fn set_capturing(&mut self, capturing: bool) {
        self.capturing = capturing;
    }

    pub fn is_capturing(&self) -> bool {
        self.capturing
    }

    fn persist(&self, cx: &App) {
        let path = cx.global::<crate::services::Services>().dirs.keymap();
        if self.overrides.is_empty() {
            let _ = std::fs::remove_file(path);
            return;
        }
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let serialized: BTreeMap<&str, String> = self.overrides.iter().map(|(a, c)| (a.id(), c.canonical())).collect();
        if let Ok(json) = serde_json::to_string_pretty(&serialized) {
            let _ = std::fs::write(path, json);
        }
    }
}

pub fn default_chord(action: AppAction) -> Chord {
    let raw = APP_ACTIONS
        .iter()
        .find(|spec| spec.action == action)
        .map(|spec| spec.default_chord)
        .expect("every AppAction is in APP_ACTIONS");
    Chord::parse(raw).expect("valid default chord")
}

/// Installs the single app keystroke interceptor (`cx.intercept_keystrokes`, design 3.3).
/// Enforces spec 8.1 dispatch rules, and stops propagation only when an action runs.
pub fn install(cx: &mut App) {
    cx.intercept_keystrokes(|event, window, cx| {
        if cx.try_global::<Models>().is_none() {
            return;
        }
        let models = Models::get(cx).clone();
        if !models.session.read(cx).ready() {
            return;
        }
        if models.voice.read(cx).is_alt_down() && !event.keystroke.key.eq_ignore_ascii_case("alt") {
            models.voice.update(cx, |v, cx| v.on_other_key(window, cx));
        }
        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            models.voice.update(cx, |v, cx| v.stop_hands_free(cx));
        }
        if models.keymap.read(cx).is_capturing() {
            return;
        }
        let Some(action) = models.keymap.read(cx).match_keystroke(&event.keystroke) else {
            return;
        };
        if dispatch(action, window, cx) {
            cx.stop_propagation();
        }
    })
    .detach();
}

/// Runs `action` under spec 8.1 dispatch rules. Returns `true` when the keystroke was consumed.
pub fn dispatch(action: AppAction, window: &mut Window, cx: &mut App) -> bool {
    let models = Models::get(cx).clone();
    let top_modal = models.layers.read(cx).top_modal().cloned();
    let can_toggle = |allow_top: bool| allow_top || top_modal.is_none();

    match action {
        AppAction::FindNote => {
            if can_toggle(matches!(top_modal, Some(Modal::Palette))) {
                models.layers.update(cx, |l, cx| {
                    l.toggle_modal(Modal::Palette, window, cx);
                });
                models.keymap.update(cx, |k, cx| k.record_dispatch(action, cx));
            }
            true
        }
        AppAction::FindInNote => {
            if can_toggle(false) {
                let already_open = models.layers.read(cx).is_open(&Layer::FindBar);
                models.layers.update(cx, |l, cx| l.open(Layer::FindBar, window, cx));
                if already_open {
                    if let Some(fb) = cx.try_global::<crate::editor::find_bar::ActiveFindBar>().and_then(|g| g.0.upgrade()) {
                        fb.update(cx, |bar, cx| bar.refocus(window, cx));
                    }
                }
                models.keymap.update(cx, |k, cx| k.record_dispatch(action, cx));
            }
            true
        }
        AppAction::ToggleChat => {
            if can_toggle(false) {
                models.session.update(cx, |s, cx| s.toggle_chat(window, cx));
                models.keymap.update(cx, |k, cx| k.record_dispatch(action, cx));
            }
            true
        }
        AppAction::OpenCustomize => {
            // A Mind editor on top blocks toggling Customize (spec 8.1).
            let customize_on_top = matches!(top_modal, Some(Modal::Customize(_)));
            if can_toggle(customize_on_top) {
                models.layers.update(cx, |l, cx| {
                    l.toggle_modal(Modal::Customize(CustomizePage::General), window, cx);
                });
                models.keymap.update(cx, |k, cx| k.record_dispatch(action, cx));
            }
            true
        }
        AppAction::NewNote => {
            if can_toggle(false) {
                models.session.update(cx, |s, cx| s.new_note(String::new(), cx));
                models.keymap.update(cx, |k, cx| k.record_dispatch(action, cx));
            }
            true
        }
        AppAction::CopyNote => {
            models.session.update(cx, |s, cx| s.copy_note(cx));
            models.keymap.update(cx, |k, cx| k.record_dispatch(action, cx));
            true
        }
        AppAction::ExportNote => {
            models.session.update(cx, |s, cx| s.export_note(super::ExportFormat::Markdown, cx));
            models.keymap.update(cx, |k, cx| k.record_dispatch(action, cx));
            true
        }
        AppAction::JustMyWords => {
            models.session.update(cx, |s, cx| s.toggle_just_my_words(cx));
            models.keymap.update(cx, |k, cx| k.record_dispatch(action, cx));
            true
        }
        AppAction::RiddleSelection => {
            // Consume mod+enter ONLY while the note editor holds focus and the toolbar is up (not in Ask
            // mode), so a dialog's own Mod+Enter (Mind Save, TellCard) is never stolen.
            let editor_focused = models
                .session
                .read(cx)
                .scope()
                .and_then(|s| s.editor.clone())
                .is_some_and(|ed| ed.read(cx).focus_handle(cx).is_focused(window));
            let fired = editor_focused
                && cx
                    .try_global::<crate::editor::toolbar::ActiveToolbar>()
                    .and_then(|g| g.0.upgrade())
                    .is_some_and(|tb| tb.update(cx, |t, cx| !t.is_asking() && t.fire("riddle", window, cx)));
            if fired {
                models.keymap.update(cx, |k, cx| k.record_dispatch(action, cx));
            }
            fired
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_default_chord_parses_and_is_not_reserved() {
        assert_eq!(APP_ACTIONS.len(), 9);
        for spec in APP_ACTIONS {
            let chord = Chord::parse(spec.default_chord).expect("valid default");
            assert!(!chord.is_reserved(), "{} default must not be reserved", spec.action.id());
            assert_eq!(chord.canonical(), spec.default_chord);
        }
    }

    #[test]
    fn reserved_rules_match_keys_ts() {
        assert!(Chord::parse("escape").unwrap().is_reserved());
        assert!(Chord::parse("tab").unwrap().is_reserved());
        assert!(Chord::parse("shift+tab").unwrap().is_reserved());
        assert!(Chord::parse("a").unwrap().is_reserved());
        assert!(!Chord::parse("f5").unwrap().is_reserved());
        assert!(!Chord::parse("mod+k").unwrap().is_reserved());
        assert!(!Chord::parse("alt+j").unwrap().is_reserved());
    }

    #[test]
    fn labels_match_keys_ts_format() {
        let k = Chord::parse("mod+k").unwrap();
        assert_eq!(k.format_for_mac(false), "Ctrl K");
        assert_eq!(k.format_for_mac(true), "⌘K");
        let dot = Chord::parse("mod+shift+.").unwrap();
        assert_eq!(dot.format_for_mac(false), "Ctrl Shift .");
        assert_eq!(dot.format_for_mac(true), "⌘⇧.");
        let comma = Chord::parse("mod+,").unwrap();
        assert_eq!(comma.format_for_mac(false), "Ctrl ,");
        assert_eq!(comma.format_for_mac(true), "⌘,");
    }

    #[test]
    fn shifted_punctuation_normalizes_to_physical_key() {
        let mut ks = Keystroke::parse("ctrl-shift->").unwrap();
        ks.modifiers.shift = true;
        let chord = Chord::from_keystroke(&ks);
        assert_eq!(chord.canonical(), "mod+shift+.");
    }
}

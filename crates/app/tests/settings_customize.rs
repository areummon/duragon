//! Headless harness integration tests for P6: SettingsStore consent gating & serial save lane,
//! Customize 8 pages, keyboard rebinding & `keymap.json` persistence, Mind dialog CRUD, and Tell card brief.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use duragon_app::services::Services;
use duragon_app::state::{AppAction, Chord, CustomizePage, Layer, MindTarget, Modal, Models};
use duragon_app::verify::harness::{launch, Fixture};
use duragon_core::model::{Frequency, ProviderConfig, ProviderKind, Tone, BUILTIN_RIDDLER_ID};
use gpui_kit::Task;

fn custom_provider(id: &str, name: &str, url: &str) -> ProviderConfig {
    ProviderConfig {
        id: id.into(),
        name: name.into(),
        kind: ProviderKind::OpenAi,
        base_url: Some(url.into()),
        command: None,
        args: vec![],
        env_var: None,
        models: vec!["custom-model".into()],
        builtin: false,
    }
}

#[test]
fn consent_refusal_reloads_settings_from_sqlite_and_shows_toast() {
    let mut h = launch(Fixture::default());
    let asked = Arc::new(AtomicUsize::new(0));
    let asked_clone = asked.clone();

    h.cx.update(|cx| {
        Models::cloned(cx).settings.update(cx, |store, _| {
            store.set_consent_prompt(Arc::new(move |asks, _| {
                assert!(!asks.addresses.is_empty(), "new custom URL must trigger consent asks");
                asked_clone.fetch_add(1, Ordering::SeqCst);
                Task::ready(false)
            }));
        });
    });

    let before_count = h.cx.update(|cx| Models::get(cx).settings.read(cx).value().providers.len());

    // Attempt to add a custom provider with a new address -> consent refused.
    h.cx.update(|cx| {
        Models::cloned(cx).settings.update(cx, |store, cx| {
            store.update(
                |v| v.providers.push(custom_provider("untrusted-api", "Untrusted API", "https://evil.example/v1")),
                cx,
            );
        });
    });
    h.settle();

    assert_eq!(asked.load(Ordering::SeqCst), 1, "consent prompt should be called once");
    let after_count = h.cx.update(|cx| Models::get(cx).settings.read(cx).value().providers.len());
    assert_eq!(after_count, before_count, "refused change must reload previous settings from DB");
    assert!(
        !h.db().get_settings().unwrap().providers.iter().any(|p| p.id == "untrusted-api"),
        "refused provider must not be persisted in SQLite"
    );
    assert_eq!(
        h.snapshot().toast.as_deref(),
        Some("That wasn’t allowed, so it wasn’t saved."),
        "refusal must show exact toast"
    );
}

#[test]
fn consent_allow_persists_settings_cleanly() {
    let mut h = launch(Fixture::default());
    let asked = Arc::new(AtomicUsize::new(0));
    let asked_clone = asked.clone();

    h.cx.update(|cx| {
        Models::cloned(cx).settings.update(cx, |store, _| {
            store.set_consent_prompt(Arc::new(move |asks, _| {
                assert!(!asks.addresses.is_empty());
                asked_clone.fetch_add(1, Ordering::SeqCst);
                Task::ready(true)
            }));
        });
    });

    h.cx.update(|cx| {
        Models::cloned(cx).settings.update(cx, |store, cx| {
            store.update(
                |v| v.providers.push(custom_provider("my-proxy", "My Proxy", "https://proxy.example/v1")),
                cx,
            );
        });
    });
    h.settle();

    assert_eq!(asked.load(Ordering::SeqCst), 1);
    let stored = h.db().get_settings().unwrap();
    assert!(
        stored.providers.iter().any(|p| p.id == "my-proxy"),
        "allowed provider must persist in SQLite"
    );
    assert!(h.snapshot().toast.is_none(), "allowed save must not show error toast");
}

#[test]
fn keyboard_rebinding_refuses_conflicts_persists_overrides_and_dispatches_rebound_chord() {
    let mut h = launch(Fixture::default());
    let ws = h.workspace.clone().expect("workspace");

    // Open Customize -> Keyboard.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .layers
            .update(cx, |l, cx| l.open(Layer::Modal(Modal::Customize(CustomizePage::Keyboard)), window, cx));
    })
    .expect("open keyboard page");
    h.draw();

    // Begin rebinding FindNote (default mod+k).
    h.cx.update_window(h.window, |_, window, cx| {
        let cust = ws.read(cx).customize.clone();
        cust.update(cx, |c, cx| c.begin_rebind(AppAction::FindNote, window, cx));
    })
    .expect("begin rebind");

    // Press ctrl-n (already used by New note) -> must refuse with conflict error and stay in capture mode.
    h.keys("ctrl-n");
    let (rebinding, err) = h.cx.update(|cx| {
        let c = ws.read(cx).customize.read(cx);
        (c.rebinding(), c.rebind_error().cloned())
    });
    assert_eq!(rebinding, Some(AppAction::FindNote));
    let (err_action, err_msg) = err.expect("conflict error expected");
    assert_eq!(err_action, AppAction::FindNote);
    assert!(err_msg.contains("New note"), "conflict message must name conflicting action: {err_msg}");

    // Now press ctrl-shift-p -> valid non-conflicting chord, persists to keymap.json.
    h.keys("ctrl-shift-p");
    let (rebinding_after, chord_after, keymap_path) = h.cx.update(|cx| {
        let c = ws.read(cx).customize.read(cx);
        let km = Models::get(cx).keymap.read(cx);
        let path = cx.global::<Services>().dirs.keymap();
        (c.rebinding(), km.chord_for(AppAction::FindNote), path)
    });
    assert_eq!(rebinding_after, None);
    assert_eq!(chord_after, Chord::parse("mod+shift+p").unwrap());
    assert!(keymap_path.is_file(), "keymap.json must be written at {}", keymap_path.display());
    let persisted = std::fs::read_to_string(&keymap_path).expect("read keymap.json");
    assert!(persisted.contains("\"find-note\": \"mod+shift+p\""), "unexpected keymap.json: {persisted}");

    // Close Customize and verify the rebound chord dispatches FindNote (opens Command Palette).
    h.keys("escape");
    assert!(h.snapshot().layers.is_empty());

    h.keys("ctrl-shift-p");
    let snap = h.snapshot();
    assert_eq!(snap.last_action.as_deref(), Some("find-note"));
    assert_eq!(snap.layers, vec!["modal:palette"]);
}

#[test]
fn mind_dialog_create_edit_and_delete_persists_in_sqlite_and_updates_library() {
    let mut h = launch(Fixture::default());
    let ws = h.workspace.clone().expect("workspace");

    // 1. Create a new Mind with assign=true via Mod+Enter.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.open(Layer::Modal(Modal::Mind(MindTarget::New { assign: true })), window, cx);
        });
    })
    .expect("open new mind");

    h.cx.update_window(h.window, |_, _, cx| {
        let md = ws.read(cx).mind_dialog.clone();
        md.update(cx, |d, cx| {
            d.set_fields(
                "Systems Reviewer",
                "Focuses on failure modes.",
                "Ask about latency and crashes.",
                Tone::Blunt,
                Frequency::Matters,
                cx,
            );
        });
    })
    .expect("fill mind fields");

    h.keys("ctrl-enter");
    h.settle();

    assert!(h.snapshot().layers.is_empty(), "MindDialog must close on Mod+Enter save");
    assert_eq!(h.snapshot().toast.as_deref(), Some("Systems Reviewer is ready."));

    let db_minds = h.db().list_riddlers().unwrap();
    let created = db_minds
        .iter()
        .find(|m| m.name == "Systems Reviewer")
        .expect("created mind must be in SQLite")
        .clone();
    assert!(!created.builtin);
    assert!(
        h.cx.update(|cx| Models::get(cx).library.read(cx).minds.iter().any(|m| m.id == created.id)),
        "Library::minds must include created mind"
    );
    let open_riddler = h.cx.update(|cx| {
        Models::get(cx)
            .session
            .read(cx)
            .scope()
            .unwrap()
            .note
            .read(cx)
            .note
            .riddler_id
            .clone()
    });
    assert_eq!(open_riddler, created.id, "assign=true must assign new mind to open note");

    // 2. Edit the custom Mind.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.open(Layer::Modal(Modal::Mind(MindTarget::Edit(created.id.clone()))), window, cx);
        });
    })
    .expect("open edit mind");

    h.cx.update_window(h.window, |_, window, cx| {
        let md = ws.read(cx).mind_dialog.clone();
        md.update(cx, |d, cx| {
            d.set_fields(
                "Strict Reviewer",
                "Focuses on edge cases.",
                "Question every assumption.",
                Tone::Plain,
                Frequency::Often,
                cx,
            );
            d.save(window, cx);
        });
    })
    .expect("save edited mind");
    h.settle();

    let updated = h.db().get_riddler(&created.id).unwrap();
    assert_eq!(updated.name, "Strict Reviewer");
    assert_eq!(updated.frequency, Frequency::Often);

    // 3. Delete the custom Mind -> removed from SQLite & Library, open note falls back to builtin.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.open(Layer::Modal(Modal::Mind(MindTarget::Edit(created.id.clone()))), window, cx);
        });
    })
    .expect("open edit for delete");

    h.cx.update_window(h.window, |_, window, cx| {
        let md = ws.read(cx).mind_dialog.clone();
        md.update(cx, |d, cx| d.delete(window, cx));
    })
    .expect("delete mind");
    h.settle();

    assert!(h.db().get_riddler(&created.id).is_err(), "deleted mind must be gone from SQLite");
    assert!(
        !h.cx.update(|cx| Models::get(cx).library.read(cx).minds.iter().any(|m| m.id == created.id)),
        "deleted mind must be gone from Library::minds"
    );
    let fallback_riddler = h.cx.update(|cx| {
        Models::get(cx)
            .session
            .read(cx)
            .scope()
            .unwrap()
            .note
            .read(cx)
            .note
            .riddler_id
            .clone()
    });
    assert_eq!(fallback_riddler, BUILTIN_RIDDLER_ID, "open note must fall back to builtin mind");
}

#[test]
fn tell_card_saves_note_brief_on_mod_enter_and_cancels_on_escape() {
    let mut h = launch(Fixture::default());
    let ws = h.workspace.clone().expect("workspace");
    let note_id = h.snapshot().open_note_id.expect("open note id");

    // Open Tell card, type a brief, cancel with Escape -> brief must stay empty.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::TellCard, window, cx));
    })
    .expect("open tell card");
    h.type_text("Throwaway draft");
    h.keys("escape");
    h.settle();

    assert!(h.snapshot().layers.is_empty());
    assert_eq!(h.db().get_note(&note_id).unwrap().brief, "");

    // Reopen Tell card, type a brief, press Ctrl+Enter -> brief persists in SQLite and Tell card closes.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::TellCard, window, cx));
    })
    .expect("reopen tell card");
    h.cx.update_window(h.window, |_, _, cx| {
        let tc = ws.read(cx).page.read(cx).tell_card.clone();
        tc.update(cx, |t, cx| t.set_draft("  Prep for system design. Be blunt.  ", cx));
    })
    .expect("set draft");
    h.keys("ctrl-enter");
    h.settle();

    assert!(h.snapshot().layers.is_empty(), "TellCard must close after Mod+Enter save");
    assert_eq!(h.db().get_note(&note_id).unwrap().brief, "Prep for system design. Be blunt.");
    let live_brief = h.cx.update(|cx| {
        Models::get(cx)
            .session
            .read(cx)
            .scope()
            .unwrap()
            .note
            .read(cx)
            .note
            .brief
            .clone()
    });
    assert_eq!(live_brief, "Prep for system design. Be blunt.");
}

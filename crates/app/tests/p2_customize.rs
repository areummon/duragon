//! Customize parity unit (parity2): consent wording, key lane, rebind cancel, field focus, About-you save.
use duragon_app::state::settings::consent_text;
use duragon_app::state::{AppAction, CustomizePage, Layer, Modal, Models, ServerState};
use duragon_app::verify::harness::{launch, Fixture, Harness};
use duragon_app::views::customize::fields::{FieldId, KeyTarget};
use duragon_core::consent::Asks;
use gpui_kit::{
    point, px, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput,
};

/// Focus and blur only reach listeners in an active window, as on a desktop.
fn activate(h: &mut Harness) {
    h.cx.update_window(h.window, |_, w, _| w.activate_window()).expect("activate");
    h.settle();
}

fn open_page(h: &mut Harness, page: CustomizePage) {
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .layers
            .update(cx, |l, cx| l.open(Layer::Modal(Modal::Customize(page)), window, cx));
    })
    .expect("open customize");
    h.settle();
    h.draw();
}

fn click(h: &mut Harness, x: f32, y: f32) {
    let pos = point(px(x), px(y));
    for down in [true, false] {
        h.cx.update_window(h.window, |_, window, cx| {
            let ev = if down {
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: pos,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                })
            } else {
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: pos,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                })
            };
            window.dispatch_event(ev, cx);
        })
        .expect("click");
        h.draw();
    }
}

#[test]
fn consent_dialog_uses_masters_wording() {
    let addr = Asks { programs: vec![], addresses: vec!["https://x.example/v1".into()] };
    let (title, body) = consent_text(&addr);
    assert_eq!(title, "Use this address?");
    assert_eq!(
        body,
        "Duragon will send what it reads, and the provider’s key, here:\n\nhttps://x.example/v1\n\nAllow it only if you just set it up yourself."
    );
    let prog = Asks { programs: vec!["mycli --flag".into()], addresses: vec![] };
    let (title, body) = consent_text(&prog);
    assert_eq!(title, "Run this command?");
    assert!(body.starts_with("Duragon will run this on your computer when a job uses it:\n\nmycli --flag\n\n"));
}

#[test]
fn escape_after_a_rebind_conflict_clears_the_error_too() {
    let mut h = launch(Fixture::default());
    let ws = h.workspace.clone().expect("workspace");
    open_page(&mut h, CustomizePage::Keyboard);
    h.cx.update_window(h.window, |_, window, cx| {
        let cust = ws.read(cx).customize.clone();
        cust.update(cx, |c, cx| c.begin_rebind(AppAction::FindNote, window, cx));
    })
    .expect("begin");
    h.draw();
    h.keys("ctrl-n");
    assert!(h.cx.update(|cx| ws.read(cx).customize.read(cx).rebind_error().is_some()));
    h.keys("escape");
    let (rebinding, err) = h.cx.update(|cx| {
        let c = ws.read(cx).customize.read(cx);
        (c.rebinding(), c.rebind_error().cloned())
    });
    assert_eq!(rebinding, None);
    assert_eq!(err, None, "the conflict message must go with the cancelled rebind");
}

#[test]
fn clicking_elsewhere_in_the_dialog_cancels_a_rebind() {
    let mut h = launch(Fixture::default());
    let ws = h.workspace.clone().expect("workspace");
    open_page(&mut h, CustomizePage::Keyboard);
    h.cx.update_window(h.window, |_, window, cx| {
        let cust = ws.read(cx).customize.clone();
        cust.update(cx, |c, cx| c.begin_rebind(AppAction::FindNote, window, cx));
    })
    .expect("begin");
    assert!(h.cx.update(|cx| ws.read(cx).customize.read(cx).rebinding().is_some()));
    // The page title strip, right of the heading.
    click(&mut h, 500.0, 60.0);
    assert_eq!(h.cx.update(|cx| ws.read(cx).customize.read(cx).rebinding()), None);
}

#[test]
fn a_key_the_core_refuses_stays_typed_with_the_reason_inline_and_no_toast() {
    let mut h = launch(Fixture::default());
    let ws = h.workspace.clone().expect("workspace");
    open_page(&mut h, CustomizePage::Providers);
    let target = KeyTarget::Provider("no-such-provider".into());
    let id = FieldId::Key(target.clone());
    h.cx.update_window(h.window, |_, window, cx| {
        let cust = ws.read(cx).customize.clone();
        cust.update(cx, |c, cx| {
            c.focus_field(id.clone(), window, cx);
            let input = c.providers_ui.fields.input(&id).expect("field");
            input.update(cx, |f, cx| f.set_text("sk-secret", cx));
        });
    })
    .expect("focus");
    h.cx.update(|cx| {
        let cust = ws.read(cx).customize.clone();
        cust.update(cx, |c, cx| c.submit_key(target.clone(), cx));
    });
    h.settle();
    let (draft, error) = h.cx.update(|cx| {
        let c = ws.read(cx).customize.read(cx);
        (c.field_text(&id, cx), c.providers_ui.fields.error(&id))
    });
    assert_eq!(draft.as_deref(), Some("sk-secret"), "the typed key must stay");
    assert!(error.expect("inline error").starts_with("The key wasn’t saved:"));
    assert!(h.snapshot().toast.is_none(), "the failure is inline, not a toast");
}

#[test]
fn a_saved_key_clears_the_draft_and_shows_as_stored() {
    let mut h = launch(Fixture::default());
    let ws = h.workspace.clone().expect("workspace");
    open_page(&mut h, CustomizePage::Providers);
    let target = KeyTarget::Provider("openai".into());
    let id = FieldId::Key(target.clone());
    h.cx.update_window(h.window, |_, window, cx| {
        ws.read(cx).customize.clone().update(cx, |c, cx| {
            c.providers_ui.pinned_providers.insert("openai".into());
            c.providers_ui.expanded_providers.insert("openai".into());
            c.focus_field(id.clone(), window, cx);
        });
    })
    .expect("focus");
    h.draw();
    h.type_text("sk-abcdef123456");
    h.keys("enter");
    h.settle();
    let (draft, stored) = h.cx.update(|cx| {
        let draft = ws.read(cx).customize.read(cx).field_text(&id, cx);
        let stored = Models::get(cx)
            .settings
            .read(cx)
            .credential_statuses()
            .iter()
            .any(|c| c.provider_id == "openai" && c.has_stored_key);
        (draft, stored)
    });
    assert_eq!(draft.as_deref(), Some(""), "a stored key leaves the field empty");
    assert!(stored, "the key must show as saved after the lane finishes");
}

#[test]
fn keys_typed_into_a_field_stop_when_the_page_changes() {
    let mut h = launch(Fixture::default());
    let ws = h.workspace.clone().expect("workspace");
    open_page(&mut h, CustomizePage::Providers);
    let id = FieldId::Key(KeyTarget::Provider("openai".into()));
    h.cx.update_window(h.window, |_, window, cx| {
        ws.read(cx).customize.clone().update(cx, |c, cx| {
            c.providers_ui.pinned_providers.insert("openai".into());
            c.providers_ui.expanded_providers.insert("openai".into());
            c.focus_field(id.clone(), window, cx);
        });
    })
    .expect("focus");
    h.draw();
    h.type_text("a");
    open_page(&mut h, CustomizePage::General);
    h.draw();
    h.type_text("zz");
    let text = h.cx.update(|cx| ws.read(cx).customize.read(cx).field_text(&id, cx));
    assert_eq!(text.as_deref(), Some("a"), "the hidden key field must not take keys");
}

#[test]
fn opening_providers_probes_the_local_servers() {
    let mut h = launch(Fixture::default());
    open_page(&mut h, CustomizePage::Providers);
    h.settle();
    let servers = h.cx.update(|cx| Models::get(cx).settings.read(cx).servers().clone());
    assert!(
        matches!(servers.get("ollama"), Some(ServerState::Checking | ServerState::Stopped(_) | ServerState::Running(_))),
        "ollama must have been probed: {servers:?}"
    );
}

#[test]
fn about_you_saves_when_it_loses_focus_and_the_draft_goes_once_stored() {
    let mut h = launch(Fixture::default());
    activate(&mut h);
    let ws = h.workspace.clone().expect("workspace");
    open_page(&mut h, CustomizePage::About);
    h.cx.update_window(h.window, |_, window, cx| {
        ws.read(cx).customize.clone().update(cx, |c, cx| c.focus_about(window, cx));
    })
    .expect("focus");
    h.draw();
    h.type_text("I study moss");
    h.cx.update_window(h.window, |_, window, cx| ws.read(cx).customize.clone().update(cx, |c, cx| c.blur_fields(window, cx)))
        .expect("blur");
    h.draw();
    h.settle();
    assert_eq!(h.db().get_settings().unwrap().about_you, "I study moss");
}

#[test]
fn something_else_adds_a_provider_from_the_form() {
    use duragon_app::views::customize::fields::NewField;
    let mut h = launch(Fixture::default());
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update(|cx| {
        Models::cloned(cx).settings.update(cx, |s, _| {
            s.set_consent_prompt(std::sync::Arc::new(|_, _| gpui_kit::Task::ready(true)));
        });
    });
    open_page(&mut h, CustomizePage::Providers);
    h.cx.update_window(h.window, |_, window, cx| {
        ws.read(cx).customize.clone().update(cx, |c, cx| c.begin_new_provider(window, cx));
    })
    .expect("begin");
    assert!(!h.cx.update(|cx| ws.read(cx).customize.read(cx).new_provider_ready(cx)));
    h.type_text("Groq");
    h.cx.update_window(h.window, |_, window, cx| {
        ws.read(cx).customize.clone().update(cx, |c, cx| c.focus_field(FieldId::New(NewField::Address), window, cx));
    })
    .expect("focus address");
    h.draw();
    h.type_text("https://api.groq.com/openai/v1");
    h.keys("enter");
    h.settle();
    let stored = h.db().get_settings().unwrap();
    let p = stored.providers.iter().find(|p| p.name == "Groq").expect("provider stored");
    assert!(p.id.starts_with("groq-"));
    assert_eq!(p.base_url.as_deref(), Some("https://api.groq.com/openai/v1"));
}

#[test]
fn mic_levels_do_not_notify_the_voice_store() {
    use duragon_core::events::{CoreEvent, VoiceEvent};
    let mut h = launch(Fixture::default());
    let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = hits.clone();
    let _sub = h.cx.update(|cx| {
        let voice = Models::get(cx).voice.clone();
        cx.observe(&voice, move |_, _| {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        })
    });
    h.cx.update(|cx| {
        for l in [0.1, 0.4, 0.8] {
            duragon_app::events::route(CoreEvent::Voice(VoiceEvent::Level(l)), cx);
        }
    });
    h.settle();
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0, "levels must not wake the voice observers");
    assert_eq!(h.cx.update(|cx| Models::get(cx).mic.read(cx).level), 0.8);
}

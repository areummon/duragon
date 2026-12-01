#![cfg(unix)]
mod common;
use common::fake_claude;
use duragon_core::ai::Ai;
use duragon_core::db::Db;
use duragon_core::events::{CoreEvent, Events, VoiceEvent};
use duragon_core::model::*;
use duragon_core::voice::{ModelState, VoiceStatus};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Typed(Mutex<Vec<CoreEvent>>);

impl Events for Typed {
    fn emit(&self, event: CoreEvent) {
        self.0.lock().unwrap().push(event);
    }
}

#[tokio::test]
async fn an_answer_flow_arrives_as_typed_events_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    let note = db.create_note(Some("Plants")).unwrap();
    let doc = json!({"type":"doc","content":[
        {"type":"title","content":[{"type":"text","text":"Plants"}]},
        {"type":"paragraph","content":[{"type":"text","text":"What is chlorophyll?"}]}]});
    db.save_note(&note.meta.id, "Plants", &doc, "Plants\nWhat is chlorophyll?").unwrap();
    let mut settings = db.get_settings().unwrap();
    settings.learn_about_you = false;
    db.save_settings(&settings).unwrap();
    let events = Arc::new(Typed::default());
    let mut ai = Ai::new(db, events.clone());
    ai.bin = Some(fake_claude(dir.path(), &json!({"message": "A green pigment."}), &json!({})));

    ai.answer(&note.meta.id, "What is chlorophyll?", 0).await.unwrap();

    let got = events.0.lock().unwrap();
    match got.as_slice() {
        [CoreEvent::Thinking { note_id, target, task }, CoreEvent::Thread(thread)] => {
            assert_eq!((note_id.as_str(), target.as_str(), *task), (note.meta.id.as_str(), "What is chlorophyll?", AiTask::Answer));
            assert_eq!(thread.note_id, note.meta.id);
            assert_eq!(thread.kind, ThreadKind::Reply);
            assert_eq!(thread.messages[0].author, Author::Riddled);
            assert_eq!(thread.messages[0].text, "A green pigment.");
        }
        other => panic!("{other:?}"),
    }
}

fn sample_message() -> Message {
    Message {
        id: "m1".into(),
        note_id: "n1".into(),
        thread_id: Some("t1".into()),
        author: Author::Riddled,
        text: "Hi".into(),
        drawing: DrawingState::None,
        svg: None,
        sources: vec![],
        symbols: vec![],
        trimmed: false,
        created_at: 7,
    }
}

fn wire(event: CoreEvent) -> (&'static str, Value) {
    event.wire()
}

#[test]
fn the_wire_keeps_the_names_and_payloads_the_svelte_code_listens_for() {
    let m = sample_message();
    let thread = Thread {
        id: "t1".into(),
        note_id: "n1".into(),
        quote: "q".into(),
        status: ThreadStatus::Open,
        kind: ThreadKind::Question,
        pinned: false,
        messages: vec![m.clone()],
        created_at: 7,
    };
    assert_eq!(
        wire(CoreEvent::Thinking { note_id: "n".into(), target: "x".into(), task: AiTask::Read }),
        ("ai:thinking", json!({"noteId": "n", "target": "x", "task": "read"}))
    );
    assert_eq!(wire(CoreEvent::Thread(thread.clone())), ("ai:thread", serde_json::to_value(&thread).unwrap()));
    assert_eq!(wire(CoreEvent::Message(m.clone())), ("ai:message", serde_json::to_value(&m).unwrap()));
    assert_eq!(wire(CoreEvent::Quiet { note_id: "n".into(), target: "x".into() }), ("ai:quiet", json!({"noteId": "n", "target": "x"})));
    assert_eq!(
        wire(CoreEvent::AiError { note_id: "n".into(), task: AiTask::Chat, message: "boom".into() }),
        ("ai:error", json!({"noteId": "n", "task": "chat", "message": "boom"}))
    );
    assert_eq!(wire(CoreEvent::AboutUpdated("I garden.".into())), ("about:updated", json!("I garden.")));
    assert_eq!(
        wire(CoreEvent::ChatSummary { note_id: "n".into(), summary: "s".into() }),
        ("chat:summary", json!({"noteId": "n", "summary": "s"}))
    );
    let status = VoiceStatus { stt: ModelState::Ready, vad: ModelState::Missing, tts: ModelState::Downloading, progress: 0.5, error: None, listening: true };
    assert_eq!(
        wire(CoreEvent::Voice(VoiceEvent::Status(status))),
        ("voice:status", json!({"stt": "ready", "vad": "missing", "tts": "downloading", "progress": 0.5, "error": null, "listening": true}))
    );
    assert_eq!(wire(CoreEvent::Voice(VoiceEvent::Level(0.25))), ("voice:level", json!(0.25)));
    assert_eq!(
        wire(CoreEvent::Voice(VoiceEvent::Transcript { text: "hello".into(), is_final: true })),
        ("voice:transcript", json!({"text": "hello", "final": true}))
    );
    assert_eq!(
        wire(CoreEvent::Voice(VoiceEvent::Speaking { message_id: Some("m1".into()), playing: true })),
        ("voice:speaking", json!({"messageId": "m1", "playing": true}))
    );
    assert_eq!(
        wire(CoreEvent::Voice(VoiceEvent::Speaking { message_id: None, playing: false })),
        ("voice:speaking", json!({"messageId": null, "playing": false}))
    );
}

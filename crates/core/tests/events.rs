#![cfg(unix)]
mod common;
use common::{fake_claude, Capture};
use duragon_core::ai::Ai;
use duragon_core::db::Db;
use duragon_core::events::CoreEvent;
use duragon_core::model::*;
use serde_json::json;
use std::sync::Arc;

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
    let events = Arc::new(Capture::default());
    let mut ai = Ai::new(db, events.clone());
    ai.bin = Some(fake_claude(dir.path(), &json!({"message": "A green pigment."}), &json!({})));

    ai.answer(&note.meta.id, "What is chlorophyll?", 0).await.unwrap();

    let got = events.all();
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

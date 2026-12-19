//! What a model is sent of a note's pictures: only when the writer turned it on, only the four nearest the focus,
//! and only to a model that can see.
mod common;
use common::{Capture, StubServer};
use duragon_core::ai::{run_ai, Ai, AiRequest, WebAccess};
use duragon_core::ai::vision::PreparedImage;
use duragon_core::attachments;
use duragon_core::db::Db;
use duragon_core::model::*;
use image::{DynamicImage, ImageBuffer, ImageFormat, Rgb};
use serde_json::{json, Value};
use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const FOCUS: &str = "The focus sits at the end.";

fn provider(id: &str, kind: ProviderKind, url: &str) -> ProviderConfig {
    ProviderConfig {
        id: id.into(),
        name: "Here".into(),
        kind,
        base_url: Some(url.into()),
        command: None,
        args: vec![],
        env_var: None,
        models: vec![],
        builtin: false,
    }
}

fn png(w: u32) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(ImageBuffer::from_pixel(w, 4, Rgb([9u8, 90, 200]))).write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

struct Fx {
    ai: Ai,
    note: String,
    _root: tempfile::TempDir,
}

/// A note with an opening paragraph, `images` pictures named a, b, c and so on, and the focus paragraph last.
fn fixture(kind: ProviderKind, id: &str, model: &str, url: &str, show: bool, images: usize) -> Fx {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    let mut settings = Settings { learn_about_you: false, chat_provider: id.into(), chat_model: model.into(), show_images_to_ai: show, ..Settings::default() };
    settings.providers.push(provider(id, kind, url));
    db.save_settings(&settings).unwrap();
    let note = db.create_note(Some("Pictures")).unwrap();
    let mut content = vec![
        json!({"type":"title","content":[{"type":"text","text":"Pictures"}]}),
        json!({"type":"paragraph","content":[{"type":"text","text":"Opening words."}]}),
    ];
    for n in 0..images {
        let stored = attachments::store(root.path(), &png(8 + n as u32)).unwrap();
        let alt = ((b'a' + n as u8) as char).to_string();
        content.push(json!({"type":"image","attrs":{"alt":alt,"ext":"png","height":4,"id":stored.id,"width":stored.w}}));
    }
    content.push(json!({"type":"paragraph","content":[{"type":"text","text":FOCUS}]}));
    db.save_note(&note.meta.id, "Pictures", &json!({"type":"doc","content":content}), "Pictures").unwrap();
    let mut ai = Ai::new(db, Arc::new(Capture::default()));
    ai.root = root.path().to_path_buf();
    Fx { ai, note: note.meta.id, _root: root }
}

fn chats(got: &Arc<Mutex<Vec<common::CapturedReq>>>) -> Vec<Value> {
    got.lock().unwrap().iter().filter(|r| r.path.contains("chat")).map(|r| serde_json::from_str(&r.body).unwrap()).collect()
}

/// A stub that also keeps what it was sent.
fn recording(models: Value, refuses: fn(&str) -> bool) -> (StubServer, Arc<Mutex<Vec<common::CapturedReq>>>) {
    let got: Arc<Mutex<Vec<common::CapturedReq>>> = Arc::default();
    let kept = got.clone();
    let stub = StubServer::start(move |req, _| {
        kept.lock().unwrap().push(req.clone());
        if !req.path.contains("chat") {
            return (200, models.to_string());
        }
        if refuses(&req.body) {
            return (400, json!({"error": "this model cannot read images"}).to_string());
        }
        let said = "{\"message\":\"ok\"}";
        (200, json!({"message": {"content": said}, "choices": [{"message": {"content": said}}]}).to_string())
    });
    (stub, got)
}

fn openai_models(model: &str) -> Value {
    json!({"data": [{"id": model, "max_model_len": 32768}]})
}

fn image_urls(body: &Value) -> usize {
    body["messages"][1]["content"].as_array().map_or(0, |c| c.iter().filter(|p| p["type"] == "image_url").count())
}

#[tokio::test]
async fn six_images_send_the_four_nearest_the_focus_in_note_order() {
    let (stub, got) = recording(openai_models("gpt-4o"), |_| false);
    let fx = fixture(ProviderKind::Local, "six", "gpt-4o", &stub.url, true, 6);
    fx.ai.chat(&fx.note, "What do you see?", FOCUS).await.unwrap();
    let sent = chats(&got);
    assert_eq!(sent.len(), 1);
    assert_eq!(image_urls(&sent[0]), 4);
    let text = sent[0]["messages"][1]["content"][0]["text"].as_str().unwrap();
    for line in ["Image 1, shown as [image: c]", "Image 2, shown as [image: d]", "Image 3, shown as [image: e]", "Image 4, shown as [image: f]"] {
        assert!(text.contains(line), "{line} in {text}");
    }
    assert!(!text.contains("Image 5") && !text.contains("shown as [image: a]"), "{text}");
    assert!(text.contains("NOTE TEXT:") && text.contains("[image: a]") && text.contains(FOCUS), "the text still names every image");
}

#[tokio::test]
async fn with_the_setting_off_no_request_carries_a_picture() {
    let (stub, got) = recording(openai_models("gpt-4o"), |_| false);
    let fx = fixture(ProviderKind::Local, "off", "gpt-4o", &stub.url, false, 3);
    fx.ai.chat(&fx.note, "What do you see?", FOCUS).await.unwrap();
    let sent = chats(&got);
    assert_eq!(sent.len(), 1);
    assert!(sent[0]["messages"][1]["content"].is_string(), "the user turn is the plain string, as before");
    assert!(!sent[0].to_string().contains("image_url") && !sent[0].to_string().contains("attached"));
}

#[tokio::test]
async fn a_model_known_to_be_text_only_gets_the_placeholder_alone() {
    let (stub, got) = recording(openai_models("deepseek-chat"), |_| false);
    let fx = fixture(ProviderKind::Local, "blind", "deepseek-chat", &stub.url, true, 3);
    fx.ai.chat(&fx.note, "What do you see?", FOCUS).await.unwrap();
    let sent = chats(&got);
    assert!(sent[0]["messages"][1]["content"].as_str().unwrap().contains("[image: a]"));
}

#[tokio::test]
async fn a_missing_file_is_skipped_and_the_rest_are_still_sent() {
    let (stub, got) = recording(openai_models("gpt-4o"), |_| false);
    let fx = fixture(ProviderKind::Local, "gone", "gpt-4o", &stub.url, true, 2);
    for entry in std::fs::read_dir(attachments::dir(&fx.ai.root)).unwrap().filter_map(Result::ok).filter(|e| e.path().is_file()).take(1) {
        std::fs::remove_file(entry.path()).unwrap();
    }
    fx.ai.chat(&fx.note, "What do you see?", FOCUS).await.unwrap();
    let sent = chats(&got);
    assert_eq!(image_urls(&sent[0]), 1);
    assert!(sent[0]["messages"][1]["content"][0]["text"].as_str().unwrap().contains("Image 1, shown as"));
}

#[tokio::test]
async fn an_unknown_model_that_refuses_pictures_is_asked_in_text_and_not_sent_them_again() {
    let (stub, got) = recording(openai_models("mystery-7b"), |body| body.contains("image_url"));
    let fx = fixture(ProviderKind::Local, "mystery", "mystery-7b", &stub.url, true, 2);
    fx.ai.chat(&fx.note, "First?", FOCUS).await.unwrap();
    let first = chats(&got);
    assert_eq!((first.len(), image_urls(&first[0]), image_urls(&first[1])), (2, 2, 0), "refused with pictures, answered without");
    fx.ai.chat(&fx.note, "Second?", FOCUS).await.unwrap();
    let all = chats(&got);
    assert_eq!(all.len(), 3, "the second question goes out once, in text");
    assert_eq!(image_urls(&all[2]), 0);
}

#[tokio::test]
async fn ollama_sends_base64_images_only_when_the_model_lists_vision() {
    for (capabilities, seen) in [(json!(["completion", "vision"]), 2), (json!(["completion"]), 0)] {
        let models = json!({"models": [{"name": "m", "details": {"context_length": 8192}, "capabilities": capabilities}]});
        let (stub, got) = recording(models, |_| false);
        let fx = fixture(ProviderKind::Ollama, "mine-ollama", "m", &stub.url, true, 2);
        fx.ai.chat(&fx.note, "What do you see?", FOCUS).await.unwrap();
        let sent = chats(&got);
        assert!(!sent.is_empty(), "{capabilities}: {:?}", got.lock().unwrap().iter().map(|r| r.path.clone()).collect::<Vec<_>>());
        let message = &sent[0]["messages"][1];
        assert_eq!(message["images"].as_array().map_or(0, Vec::len), seen, "{capabilities}");
        if seen > 0 {
            assert!(message["images"][0].as_str().unwrap().starts_with("/9j/"), "a jpeg, base64");
            assert!(message["content"].as_str().unwrap().contains("Image 1, shown as [image: a]"));
        } else {
            assert!(message["content"].as_str().unwrap().starts_with("NOTE TITLE"), "the payload as it was");
        }
    }
}

#[tokio::test]
async fn ollama_asked_for_pictures_it_cannot_read_is_asked_again_without() {
    let models = json!({"models": [{"name": "m", "details": {"context_length": 8192}}]});
    let (stub, got) = recording(models, |body| body.contains("\"images\""));
    let fx = fixture(ProviderKind::Ollama, "ollama-silent", "m", &stub.url, true, 1);
    fx.ai.chat(&fx.note, "What do you see?", FOCUS).await.unwrap();
    let sent = chats(&got);
    assert_eq!(sent.len(), 2);
    assert!(sent[0]["messages"][1]["images"].is_array() && sent[1]["messages"][1].get("images").is_none());
}

#[tokio::test]
async fn a_request_without_pictures_has_the_body_it_always_had() {
    let (stub, got) = recording(json!({"models": [{"name": "m"}]}), |_| false);
    let req = AiRequest {
        provider: provider("plain", ProviderKind::Ollama, &stub.url),
        model: "m".into(),
        thinking: ThinkingLevel::Default,
        api_key: None,
        system_prompt: "SYS".into(),
        schema: json!({"type": "object"}),
        payload: "the note".into(),
        web: WebAccess::Off,
        timeout: Duration::from_secs(5),
        cancel: None,
        bin: None,
        notes_exclude: None,
        mcp_server: None,
        db: None,
        images: Vec::<PreparedImage>::new(),
    };
    run_ai(req).await.unwrap();
    let sent = chats(&got);
    assert_eq!(sent[0]["messages"][1], json!({"role": "user", "content": "the note"}));
}

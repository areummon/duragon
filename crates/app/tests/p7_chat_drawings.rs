//! Integration tests for Unit P7: Chat panel, InkText, AI drawings & DrawingDialog,
//! plus the P6 follow-up regression test for coalesced `about_edits_in_flight`.
#![cfg(all(feature = "test-support", unix))]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use duragon_app::services::Services;
use duragon_app::state::{Layer, Modal, Models};
use duragon_app::theme::{self, Theme, ThemeInputs};
use duragon_app::verify::harness::{launch, Fixture};
use duragon_app::views::drawing::{preprocess_svg, render_drawing};
use duragon_app::views::ink_text::{
    ask_about_symbol, locate_symbols_in_tex, lookup_symbol_at, parse_reply, Block, Inline,
};
use duragon_core::model::{Appearance, Author, Symbol};
use serde_json::{json, Value};

fn write_fake_claude(dir: &Path, reply_json: &Value) -> PathBuf {
    let wrapped = json!({
        "type": "result",
        "is_error": false,
        "result": "",
        "structured_output": reply_json,
    })
    .to_string();
    let path = dir.join("fake-claude");
    let script = format!("#!/bin/sh\ncat >/dev/null\ncat <<'DURAGON_EOF'\n{wrapped}\nDURAGON_EOF\n");
    std::fs::write(&path, script).expect("write fake claude");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

#[test]
fn fake_cli_chat_flow_tracks_waiting_reply_and_fresh_window_expiry() {
    let mut h = launch(Fixture::default());
    let tmp = tempfile::tempdir().expect("temp dir");
    let fake_bin = write_fake_claude(
        tmp.path(),
        &json!({
            "message": "Chloroplasts carry out photosynthesis, not mitochondria.",
            "draw": null
        }),
    );

    h.cx.allow_parking();
    h.cx.update(|cx| {
        cx.global_mut::<Services>().ai.bin = Some(fake_bin);
    });

    // Open chat panel and submit a message.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Chat, window, cx));
        let scope = Models::get(cx).session.read(cx).scope().cloned().expect("scope");
        scope.chat.update(cx, |chat, cx| {
            chat.send("Where does photosynthesis happen?".into(), String::new(), cx);
        });
    })
    .expect("send chat");

    // Immediately after send: optimistic user message is present and waiting is true.
    let (waiting_now, msg_count_now) = h.cx.update(|cx| {
        let chat = Models::get(cx).session.read(cx).scope().unwrap().chat.read(cx);
        (chat.waiting(), chat.messages().len())
    });
    assert!(waiting_now, "chat should enter waiting state right after send");
    assert_eq!(msg_count_now, 1);

    // Wait for the fake CLI subprocess to finish and emit CoreEvent::Message.
    let mut reply_id: Option<String> = None;
    for _ in 0..200 {
        h.cx.run_until_parked();
        let found = h.cx.update(|cx| {
            let chat = Models::get(cx).session.read(cx).scope().unwrap().chat.read(cx);
            chat.messages()
                .iter()
                .find(|m| m.author == Author::Riddled)
                .map(|m| (m.id.clone(), m.text.clone(), chat.waiting()))
        });
        if let Some((id, text, waiting)) = found {
            assert!(!waiting, "waiting must clear when assistant reply lands");
            assert!(text.contains("Chloroplasts"), "unexpected reply text: {text}");
            reply_id = Some(id);
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let reply_id = reply_id.expect("fake claude reply never arrived");

    // Fresh window is active right after landing.
    let fresh_before = h.cx.update(|cx| {
        let chat = Models::get(cx).session.read(cx).scope().unwrap().chat.read(cx);
        chat.is_fresh(&reply_id, cx)
    });
    assert!(fresh_before, "newly arrived reply must be inside fresh window");

    // Advancing the test clock past the fresh window expires it without timers.
    h.advance(Duration::from_secs(10));
    let fresh_after = h.cx.update(|cx| {
        let chat = Models::get(cx).session.read(cx).scope().unwrap().chat.read(cx);
        chat.is_fresh(&reply_id, cx)
    });
    assert!(!fresh_after, "advancing clock must expire fresh window");
}

#[test]
fn drawing_svg_substitutes_theme_vars_and_rerenders_on_light_to_dark_switch() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 170" style="fill:none;stroke-linecap:round;stroke-linejoin:round">
<g data-step="1" data-caption="Light comes in">
<path d="M20 30 Q40 52 62 74" stroke="var(--ink)" stroke-width="1.3" marker-end="url(#arrow)"/>
<text x="10" y="14" font-size="12" fill="var(--graphite)" style="font-family:var(--font-sans)">sunlight</text>
</g>
<g data-step="2" data-caption="The chloroplast catches it">
<path d="M110 100 Q112 70 160 68 Q208 70 210 100 Q208 130 160 132 Q112 130 110 100 Z" stroke="var(--ink)" stroke-width="1.6" style="fill:var(--riddle-wash)"/>
<text x="124" y="156" font-size="14" fill="var(--ink)" style="font-family:var(--font-voice)">chloroplast</text>
</g>
</svg>"#;

    let light = Theme::resolve(&ThemeInputs { appearance: Appearance::Light, ..Default::default() }, false);
    let dark = Theme::resolve(&ThemeInputs { appearance: Appearance::Dark, ..Default::default() }, false);

    let pre_light = preprocess_svg(svg, &light, None);
    let pre_dark = preprocess_svg(svg, &dark, None);
    assert!(!pre_light.contains("var(--"), "light SVG still has raw CSS vars");
    assert!(!pre_dark.contains("var(--"), "dark SVG still has raw CSS vars");
    assert!(pre_light.contains("id=\"arrow\""), "arrow marker def missing");
    assert_ne!(pre_light, pre_dark, "light and dark preprocessed SVGs must differ");

    let rendered_light = render_drawing(svg, &light, Some(2)).expect("light drawing render");
    let rendered_dark = render_drawing(svg, &dark, Some(2)).expect("dark drawing render");
    assert_eq!(rendered_light.captions, vec!["Light comes in", "The chloroplast catches it"]);
    assert_ne!(
        rendered_light.rgba.as_ref(),
        rendered_dark.rgba.as_ref(),
        "switching theme light -> dark must produce updated pixels"
    );

    // Verify DrawingDialog opens via Modal::Drawing and closes on Escape.
    let mut h = launch(Fixture::default());
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .layers
            .update(cx, |l, cx| l.open(Layer::Modal(Modal::Drawing(svg.into())), window, cx));
    })
    .expect("open drawing dialog");
    h.draw().advance(Duration::from_millis(250));
    assert!(
        h.snapshot().layers.iter().any(|l| l.starts_with("modal:drawing:")),
        "drawing dialog modal must be open"
    );
    h.keys("escape");
    h.draw().advance(Duration::from_millis(250));
    assert!(
        !h.snapshot().layers.iter().any(|l| l.starts_with("modal:drawing:")),
        "Escape must close drawing dialog"
    );

    // Also verify theme switch through ThemeState updates theme.dark.
    h.cx.update(|cx| theme::update_inputs(cx, |i| i.appearance = Appearance::Dark));
    assert!(h.snapshot().theme.dark);
}

#[test]
fn ink_text_parses_prose_code_and_math_with_symbol_tooltip_lookup() {
    let reply = [
        "Area scales as $A = \\pi r^2$, where `r` is radius.",
        "$$A = \\int_0^r 2\\pi s\\,ds$$",
        "```rust\nfn area(r: f64) -> f64 { std::f64::consts::PI * r * r }\n```",
    ]
    .join("\n\n");

    let blocks = parse_reply(&reply);
    assert_eq!(blocks.len(), 3);
    assert!(matches!(
        &blocks[0],
        Block::Para(inlines)
            if inlines.iter().any(|i| matches!(i, Inline::Math(m) if m == "A = \\pi r^2"))
                && inlines.iter().any(|i| matches!(i, Inline::Code(c) if c == "r"))
    ));
    assert!(matches!(&blocks[1], Block::Math { tex } if tex == "A = \\int_0^r 2\\pi s\\,ds"));
    assert!(matches!(&blocks[2], Block::Code { lang, code } if lang == "rust" && code.contains("fn area")));

    let symbols = vec![
        Symbol { tex: "A".into(), meaning: "area of the circle".into() },
        Symbol { tex: "\\pi".into(), meaning: "circumference over diameter".into() },
        Symbol { tex: "r".into(), meaning: "radius of the circle".into() },
    ];
    let located = locate_symbols_in_tex(r"A = \pi r^2", false, 18.0, &symbols);
    assert!(located.len() >= 2, "expected located symbol boxes, got {located:?}");
    let target = &located[0];
    let hit = lookup_symbol_at(&located, target.x + target.width / 2.0, target.y + target.height / 2.0)
        .expect("symbol lookup at center must hit");
    assert_eq!(hit.meaning, target.meaning);
    assert_eq!(
        ask_about_symbol(&symbols[0]),
        "Explain $A$ in more detail: what does it represent here?"
    );
}

#[test]
fn p6_followup_three_rapid_coalesced_about_you_edits_return_in_flight_to_zero() {
    let mut h = launch(Fixture::default());

    // Queue 3 rapid about_you edits back-to-back in a single turn so edits 2 and 3 coalesce into PendingSave.
    h.cx.update(|cx| {
        let settings = Models::get(cx).settings.clone();
        settings.update(cx, |s, cx| {
            s.update(|v| v.about_you = "edit 1".into(), cx);
            s.update(|v| v.about_you = "edit 2".into(), cx);
            s.update(|v| v.about_you = "edit 3".into(), cx);
            assert_eq!(s.about_edits_in_flight(), 3, "all 3 edits should be counted while in flight");
        });
    });

    h.settle();

    let (in_flight, stored) = h.cx.update(|cx| {
        let s = Models::get(cx).settings.read(cx);
        (s.about_edits_in_flight(), s.value().about_you.clone())
    });
    assert_eq!(in_flight, 0, "about_edits_in_flight must return to 0 after coalesced saves finish");
    assert_eq!(stored, "edit 3");

    // Verify subsequent backend `about_updated` is NOT blocked.
    h.cx.update(|cx| {
        Models::cloned(cx)
            .settings
            .update(cx, |s, cx| s.about_updated("learned from backend".into(), cx));
    });
    let after = h.cx.update(|cx| Models::get(cx).settings.read(cx).value().about_you.clone());
    assert_eq!(after, "learned from backend");
}

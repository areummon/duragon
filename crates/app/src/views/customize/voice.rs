//! Voice page (`VoicePage.svelte`, spec 4.21).
use duragon_core::model::Settings;
use duragon_core::voice::{ModelState, VoiceStatus};
use gpui_kit::*;

use crate::state::Models;
use crate::theme::{TextColor, Theme};
use crate::ui::{self, r};

use super::controls::switch_row;

pub fn render(
    s: &Settings,
    status: Option<&VoiceStatus>,
    t: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let speak_switch = div().mt(r(22.)).child(switch_row(
        "voice-in-new",
        "New notes speak aloud",
        Some("Each new thought is read out once as it’s written. Typing stops it."),
        s.voice_in_new_notes,
        |v, _, cx| {
            Models::cloned(cx)
                .settings
                .update(cx, |st, cx| st.update(|s| s.voice_in_new_notes = v, cx));
        },
        t,
        window,
        cx,
    ));

    let tts_ready = status.is_some_and(|st| st.tts == ModelState::Ready);
    let stt_ready = status.is_some_and(|st| st.stt == ModelState::Ready);

    let (voice_val, voice_by) = if tts_ready {
        (voice_display_name(&s.voice_name), "Kokoro")
    } else {
        ("None installed".to_string(), "Install below")
    };
    let (listen_val, listen_by) = if stt_ready {
        ("Parakeet".to_string(), "Duragon")
    } else {
        ("None installed".to_string(), "Install below")
    };

    let jobs = div()
        .mt(r(22.))
        .border_1()
        .border_color(t.c.rule)
        .rounded(r(12.))
        .flex()
        .flex_col()
        .child(render_voice_row(
            "voice-pick-tts",
            "Voice",
            voice_by,
            "Reads Duragon’s thoughts aloud.",
            &voice_val,
            false,
            t,
            window,
            cx,
        ))
        .child(render_voice_row(
            "voice-pick-stt",
            "Speech to text",
            listen_by,
            "Turns what you say into words.",
            &listen_val,
            true,
            t,
            window,
            cx,
        ));

    let frac = ((s.speaking_speed as f32 - 0.5) / 1.5).clamp(0.0, 1.0);
    let speed = div()
        .mt(r(22.))
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_baseline()
                .justify_between()
                .mb(r(8.))
                .child(
                    div()
                        .text_size(r(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.c.ink)
                        .child("Speaking speed"),
                )
                .child(
                    div()
                        .text_size(r(13.))
                        .text_color(t.c.graphite)
                        .child(format!("{:.2}×", s.speaking_speed)),
                ),
        )
        .child(ui::slider(
            "voice-speed-slider",
            frac,
            560.0,
            |v, _, cx| {
                let speed = 0.5 + (v as f64) * 1.5;
                let snapped = (speed * 20.0).round() / 20.0;
                Models::cloned(cx)
                    .settings
                    .update(cx, |st, cx| st.update(|s| s.speaking_speed = snapped.clamp(0.5, 2.0), cx));
            },
            |_, cx| {
                Models::cloned(cx).settings.update(cx, |st, cx| st.update(|s| s.speaking_speed = 1.0, cx));
            },
            window,
            cx,
        ))
        .child(
            div()
                .mt(r(2.))
                .flex()
                .justify_between()
                .text_size(r(12.5))
                .text_color(t.c.faint)
                .child("Slower")
                .child("Faster"),
        );

    let models_meta = [
        ("stt", "Parakeet", "Speech to text", "482 MB", status.map(|st| st.stt)),
        ("vad", "Silero VAD", "Hands-free listening", "about 1 MB", status.map(|st| st.vad)),
        ("tts", "Kokoro", "Speech", "132 MB", status.map(|st| st.tts)),
    ];

    let mut model_list = div()
        .mt(r(18.))
        .border_1()
        .border_color(t.c.rule)
        .rounded(r(12.))
        .flex()
        .flex_col();
    for (i, (id, name, what, size, state)) in models_meta.into_iter().enumerate() {
        let mut row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(r(16.))
            .min_h(r(62.))
            .px(r(16.))
            .py(r(12.));
        if i > 0 {
            row = row.border_t_1().border_color(t.c.rule);
        }
        let right: AnyElement = match state {
            Some(ModelState::Ready) => div()
                .flex()
                .items_center()
                .gap(r(10.))
                .child(div().text_size(r(13.)).text_color(t.c.text(TextColor::Green)).child("Installed"))
                .child(div().text_size(r(12.5)).text_color(t.c.faint).child("Remove"))
                .into_any_element(),
            Some(ModelState::Downloading) => {
                let pct = status.map(|st| (st.progress * 100.0).round() as u32).unwrap_or(0);
                div()
                    .text_size(r(13.))
                    .text_color(t.c.faint)
                    .child(format!("Downloading {pct}%"))
                    .into_any_element()
            }
            _ => {
                let verb = if matches!(state, Some(ModelState::Error)) { "Try again" } else { "Install" };
                div()
                    .id(SharedString::from(format!("voice-install-{id}")))
                    .flex()
                    .items_center()
                    .gap(r(5.))
                    .h(r(30.))
                    .px(r(14.))
                    .rounded_full()
                    .bg(t.c.ink)
                    .text_color(t.c.paper)
                    .text_size(r(13.))
                    .cursor(crate::cursors::hand())
                    .child(verb)
                    .child(div().opacity(0.7).child(size))
                    .into_any_element()
            }
        };

        row = row
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(div().text_size(r(14.)).font_weight(FontWeight::MEDIUM).text_color(t.c.ink).child(name))
                    .child(div().mt(r(1.)).text_size(r(13.)).text_color(t.c.faint).child(what)),
            )
            .child(right);
        model_list = model_list.child(row);
    }

    let on_computer = div()
        .mt(r(10.))
        .border_1()
        .border_color(t.c.rule)
        .rounded(r(12.))
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(r(16.))
                .min_h(r(62.))
                .px(r(16.))
                .py(r(12.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_size(r(14.)).font_weight(FontWeight::MEDIUM).text_color(t.c.ink).child("Speech Dispatcher"))
                        .child(div().mt(r(1.)).text_size(r(13.)).text_color(t.c.faint).child("System voices")),
                )
                .child(div().text_size(r(13.)).text_color(t.c.faint).child("Not found")),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(r(16.))
                .min_h(r(62.))
                .px(r(16.))
                .py(r(12.))
                .border_t_1()
                .border_color(t.c.rule)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_size(r(14.)).font_weight(FontWeight::MEDIUM).text_color(t.c.ink).child("whisper.cpp"))
                        .child(div().mt(r(1.)).text_size(r(13.)).text_color(t.c.faint).child("Speech to text · local GGML models")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(r(10.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .h(r(28.))
                                .px(r(11.))
                                .border_1()
                                .border_color(t.c.rule)
                                .rounded(r(8.))
                                .bg(t.c.paper)
                                .text_size(r(12.5))
                                .text_color(t.c.ink)
                                .child("Add model…"),
                        )
                        .child(div().text_size(r(12.5)).text_color(t.c.faint).child("Set binary…")),
                ),
        );

    div()
        .flex()
        .flex_col()
        .child(
            div()
                .max_w(r(460.))
                .text_size(r(14.))
                .line_height(relative(1.5))
                .text_color(t.c.graphite)
                .child("How Duragon sounds when it speaks, and what turns your voice into words."),
        )
        .child(speak_switch)
        .child(jobs)
        .child(speed)
        .child(
            div()
                .mt(r(34.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(r(16.))
                                .line_height(relative(1.3))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.c.ink)
                                .child("Models"),
                        )
                        .child(
                            div()
                                .mt(r(3.))
                                .max_w(r(460.))
                                .text_size(r(13.5))
                                .line_height(relative(1.45))
                                .text_color(t.c.faint)
                                .child("Duragon listens and speaks on this machine. Download any of its own models, or use the voices and models this computer already has. Nothing leaves your computer."),
                        ),
                )
                .child(model_list)
                .child(
                    div()
                        .mt(r(26.))
                        .text_size(r(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.c.ink)
                        .child("On this computer"),
                )
                .child(on_computer)
                .child(
                    div()
                        .mt(r(10.))
                        .max_w(r(520.))
                        .text_size(r(12.5))
                        .line_height(relative(1.45))
                        .text_color(t.c.faint)
                        .child("Add any local whisper.cpp .bin model from disk."),
                ),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_voice_row(
    id: &'static str,
    label: &'static str,
    by: &'static str,
    desc: &'static str,
    value: &str,
    border_top: bool,
    t: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let mut row = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(r(12.))
        .min_h(r(60.))
        .px(r(16.))
        .py(r(10.));
    if border_top {
        row = row.border_t_1().border_color(t.c.rule);
    }
    row.child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(r(8.))
                    .child(div().text_size(r(13.5)).font_weight(FontWeight::MEDIUM).text_color(t.c.ink).child(label))
                    .child(div().text_size(r(12.)).text_color(t.c.faint).child(by)),
            )
            .child(div().mt(r(2.)).text_size(r(12.5)).text_color(t.c.faint).child(desc)),
    )
    .child(ui::select_trigger(id, value.to_string(), false, window, cx))
}

fn voice_display_name(raw: &str) -> String {
    let tail = raw.rsplit('/').next().unwrap_or(raw);
    let clean = tail.split('_').next_back().unwrap_or(tail);
    let mut chars = clean.chars();
    match chars.next() {
        Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str()),
        None => raw.to_string(),
    }
}

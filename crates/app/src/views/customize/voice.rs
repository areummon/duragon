//! Voice page (`VoicePage.svelte`, `VoiceRow.svelte`, `VoicePicker.svelte`, spec 4.21).
use crate::ui::KeyStop;
use duragon_core::model::Settings;
use duragon_core::voice::listen_models::LocalWhisperState;
use duragon_core::voice::{ModelKind, ModelState, VoiceOption, VoiceStatus};
use gpui_kit::*;

use crate::motion::tokens;
use crate::state::{Models, Voice};
use crate::theme::{with_alpha, TextColor, Theme};
use crate::ui::text_field::TextField;
use crate::ui::{self, icon_with_stroke, r, Icon, Stroke};

use super::controls::switch_row;
use super::providers::{search_line, OpenJobPicker};
use super::{CustomizeDialog, Pick};

/// What the Voice page shows of the voice store, read once per render.
pub struct VoiceView {
    pub status: Option<VoiceStatus>,
    pub voices: Vec<VoiceOption>,
    pub listen_models: Vec<VoiceOption>,
    pub removing: Option<ModelKind>,
    pub error: Option<String>,
    pub local_whisper: Option<LocalWhisperState>,
    pub local_error: Option<String>,
    pub busy: bool,
}

impl VoiceView {
    pub fn read(v: &Voice) -> Self {
        Self {
            status: v.status.clone(),
            voices: v.voices.clone(),
            listen_models: v.listen_models.clone(),
            removing: v.removing,
            error: v.model_error().map(String::from),
            local_whisper: v.local_whisper.clone(),
            local_error: v.local_error.clone(),
            busy: v.models_busy(),
        }
    }
}

const DOWNLOAD_BAR: crate::motion::Motion = crate::motion::Motion::new(120, crate::motion::Ease::Linear);

const MODELS: [(ModelKind, &str, &str, &str); 3] = [
    (ModelKind::Stt, "Parakeet", "Speech to text", "482 MB"),
    (ModelKind::Vad, "Silero VAD", "Hands-free listening", "about 1 MB"),
    (ModelKind::Tts, "Kokoro", "Speech", "132 MB"),
];

fn model_state(status: Option<&VoiceStatus>, kind: ModelKind) -> Option<ModelState> {
    status.map(|s| match kind {
        ModelKind::Stt => s.stt,
        ModelKind::Vad => s.vad,
        ModelKind::Tts => s.tts,
    })
}

fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

fn chosen<'a>(options: &'a [VoiceOption], id: &str) -> Option<&'a VoiceOption> {
    options.iter().find(|o| o.id == id).or(options.first())
}

fn text_button(id: SharedString, label: impl Into<SharedString>, enabled: bool, t: &Theme) -> Stateful<Div> {
    let b = div().id(id).text_size(r(12.5)).text_color(t.c.faint).child(label.into());
    if enabled {
        b.cursor(crate::cursors::hand()).hover({
            let ink = t.c.ink;
            move |s| s.text_color(ink)
        })
    } else {
        b.opacity(0.4)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    s: &Settings,
    voice: &VoiceView,
    picker: Option<OpenJobPicker>,
    query: &Entity<TextField>,
    picked: Option<usize>,
    scroll: &ScrollHandle,
    t: &Theme,
    window: &mut Window,
    cx: &mut Context<CustomizeDialog>,
) -> AnyElement {
    let status = voice.status.as_ref();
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

    let spoken = chosen(&voice.voices, &s.voice_name);
    let heard = chosen(&voice.listen_models, &s.listen_model);
    let voice_by = spoken.map_or("Install below", |v| v.engine.as_str());
    let listen_by = heard.map_or("Install below", |m| if m.engine == "Parakeet" { "Duragon" } else { m.engine.as_str() });

    let jobs = div()
        .mt(r(22.))
        .border_1()
        .border_color(t.c.rule)
        .rounded(r(12.))
        .flex()
        .flex_col()
        .child(render_voice_row(
            OpenJobPicker::Voice,
            "voice-pick-tts",
            "Voice",
            voice_by,
            "Reads Duragon’s thoughts aloud.",
            spoken.map_or("None installed", |v| v.name.as_str()),
            &voice.voices,
            spoken.map(|v| v.id.as_str()),
            picker,
            query,
            picked,
            scroll,
            t,
            window,
            cx,
        ))
        .child(render_voice_row(
            OpenJobPicker::Listen,
            "voice-pick-stt",
            "Speech to text",
            listen_by,
            "Turns what you say into words.",
            heard.map_or("None installed", |m| m.name.as_str()),
            &voice.listen_models,
            heard.map(|m| m.id.as_str()),
            picker,
            query,
            picked,
            scroll,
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

    let mut model_list = div()
        .mt(r(18.))
        .border_1()
        .border_color(t.c.rule)
        .rounded(r(12.))
        .flex()
        .flex_col();
    for (i, (kind, name, what, size)) in MODELS.into_iter().enumerate() {
        let state = model_state(status, kind);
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
            Some(ModelState::Ready) => {
                let removing = voice.removing == Some(kind);
                let label = if removing { "Removing…" } else { "Remove" };
                div()
                    .flex()
                    .items_center()
                    .gap(r(10.))
                    .child(div().text_size(r(13.)).text_color(t.c.text(TextColor::Green)).child("Installed"))
                    .child({
                        let b = text_button(SharedString::from(format!("voice-remove-{name}")), label, !voice.busy, t);
                        if voice.busy {
                            b
                        } else {
                            b.button_stop(t).on_click(move |_, _, cx| {
                                Models::cloned(cx).voice.update(cx, |v, cx| v.remove_model(kind, cx));
                            })
                        }
                    })
                    .into_any_element()
            }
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
                let b = div()
                    .id(SharedString::from(format!("voice-install-{name}")))
                    .flex()
                    .items_center()
                    .gap(r(5.))
                    .h(r(30.))
                    .px(r(14.))
                    .rounded_full()
                    .bg(t.c.ink)
                    .text_color(t.c.paper)
                    .text_size(r(13.))
                    .child(verb)
                    .child(div().opacity(0.7).child(size));
                if voice.busy {
                    b.opacity(0.35).into_any_element()
                } else {
                    let press_id = SharedString::from(format!("voice-install-{name}")).into();
                    let b = b.cursor(crate::cursors::hand()).button_stop(t).on_click(move |_, _, cx| {
                        Models::cloned(cx).voice.update(cx, |v, cx| v.install_model(kind, cx));
                    });
                    ui::pressable(&press_id, 0.97, tokens::PRESS, b, window, cx)
                }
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
        if state == Some(ModelState::Downloading) {
            let progress = status.map_or(0.0, |st| st.progress).clamp(0.0, 1.0);
            let progress = crate::motion::transition_value(SharedString::from(format!("voice-progress-{name}")), progress, DOWNLOAD_BAR, window, cx);
            model_list = model_list.child(
                div().h(r(2.)).bg(t.c.rule).child(div().h_full().w(relative(progress)).bg(t.c.ink)),
            );
        }
    }

    let speechd: Vec<&VoiceOption> = voice.voices.iter().filter(|v| v.source == "Speech Dispatcher").collect();
    let speechd_summary = if speechd.is_empty() {
        String::new()
    } else {
        let mut modules: Vec<&str> = Vec::new();
        for v in &speechd {
            if !modules.contains(&v.engine.as_str()) {
                modules.push(&v.engine);
            }
        }
        format!("{} · {}", modules.join(", "), count(speechd.len(), "voice"))
    };
    let whisper_count = voice.listen_models.iter().filter(|m| m.engine == "whisper.cpp").count();
    let local = voice.local_whisper.as_ref();
    let whisper_what = if whisper_count > 0 {
        format!("{} ready", count(whisper_count, "model"))
    } else if local.is_some_and(|l| l.bin_path.is_some() && !l.bin_missing) {
        "Binary ready · add a .bin model".to_string()
    } else {
        "Speech to text · local GGML models".to_string()
    };

    let row_base = || {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(r(16.))
            .min_h(r(62.))
            .px(r(16.))
            .py(r(12.))
    };
    let title = |name: &'static str, what: String| {
        div()
            .flex()
            .flex_col()
            .child(div().text_size(r(14.)).font_weight(FontWeight::MEDIUM).text_color(t.c.ink).child(name))
            .child(div().mt(r(1.)).text_size(r(13.)).text_color(t.c.faint).child(what))
    };
    let mut on_computer = div()
        .mt(r(10.))
        .border_1()
        .border_color(t.c.rule)
        .rounded(r(12.))
        .flex()
        .flex_col()
        .child(row_base().child(title("Speech Dispatcher", "System voices".into())).child(
            div()
                .text_size(r(13.))
                .text_color(if speechd_summary.is_empty() { t.c.faint } else { t.c.graphite })
                .child(if speechd_summary.is_empty() { "Not found".to_string() } else { speechd_summary }),
        ))
        .child(
            row_base()
                .border_t_1()
                .border_color(t.c.rule)
                .child(title("whisper.cpp", whisper_what))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(r(10.))
                        .child(
                            div()
                                .id("whisper-add-model")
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
                                .cursor(crate::cursors::hand())
                                .button_stop(t).on_click(|_, _, cx| pick_path(cx, |v, path, cx| v.add_whisper_model(path, cx)))
                                .child("Add model…"),
                        )
                        .child(
                            text_button(
                                "whisper-set-bin".into(),
                                if local.is_some_and(|l| l.bin_custom) { "Change binary…" } else { "Set binary…" },
                                true,
                                t,
                            )
                            .button_stop(t).on_click(|_, _, cx| pick_path(cx, |v, path, cx| v.set_whisper_bin(Some(path), cx))),
                        ),
                ),
        );
    let badge = |missing: bool| {
        div()
            .text_size(r(12.))
            .text_color(if missing { t.c.text(TextColor::Red) } else { t.c.text(TextColor::Green) })
            .child(if missing { "Missing" } else { "Ready" })
    };
    let subrow = |name: String, path: String| {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(r(12.))
            .py(r(9.))
            .pr(r(16.))
            .pl(r(24.))
            .border_t_1()
            .border_color(t.c.rule)
            .bg(with_alpha(t.c.shelf, 0.55))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().text_size(r(13.)).font_weight(FontWeight::MEDIUM).text_color(t.c.ink).child(name))
                    .child(
                        div()
                            .text_size(r(12.))
                            .text_color(t.c.faint)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(path),
                    ),
            )
    };
    if let Some(l) = local {
        if let (true, Some(path)) = (l.bin_custom, l.bin_path.clone()) {
            on_computer = on_computer.child(
                subrow("whisper-cli binary".into(), path).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(r(10.))
                        .child(badge(l.bin_missing))
                        .child(
                            text_button("whisper-bin-reset".into(), "Reset", true, t)
                                .button_stop(t).on_click(|_, _, cx| Models::cloned(cx).voice.update(cx, |v, cx| v.set_whisper_bin(None, cx))),
                        ),
                ),
            );
        }
        for (i, m) in l.models.iter().enumerate() {
            let path = m.path.clone();
            on_computer = on_computer.child(
                subrow(m.name.clone(), m.path.clone()).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(r(10.))
                        .child(badge(m.missing))
                        .child(
                            text_button(SharedString::from(format!("whisper-model-rm-{i}")), "Remove", true, t).button_stop(t).on_click(
                                move |_, _, cx| {
                                    let path = path.clone();
                                    Models::cloned(cx).voice.update(cx, |v, cx| v.remove_whisper_model(path, cx));
                                },
                            ),
                        ),
                ),
            );
        }
    }

    let error_line = |msg: &str| div().mt(r(12.)).text_size(r(13.)).text_color(t.c.text(TextColor::Red)).child(msg.to_string());

    let mut models_section = div()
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
        .child(model_list);
    if let Some(e) = &voice.error {
        models_section = models_section.child(error_line(e));
    }
    models_section = models_section
        .child(
            div()
                .mt(r(26.))
                .text_size(r(13.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.c.ink)
                .child("On this computer"),
        )
        .child(on_computer);
    if let Some(e) = &voice.local_error {
        models_section = models_section.child(error_line(e));
    }
    models_section = models_section.child(
        div()
            .mt(r(10.))
            .max_w(r(520.))
            .text_size(r(12.5))
            .line_height(relative(1.45))
            .text_color(t.c.faint)
            .child("Add any local whisper.cpp .bin model from disk."),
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
        .child(models_section)
        .into_any_element()
}

fn pick_path(cx: &mut App, then: impl FnOnce(&mut Voice, std::path::PathBuf, &mut Context<Voice>) + 'static) {
    let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(paths))) = rx.await {
            if let Some(path) = paths.into_iter().next() {
                cx.update(|cx| Models::cloned(cx).voice.update(cx, |v, cx| then(v, path, cx)));
            }
        }
    })
    .detach();
}

#[allow(clippy::too_many_arguments)]
fn render_voice_row(
    which: OpenJobPicker,
    id: &'static str,
    label: &'static str,
    by: &str,
    desc: &'static str,
    value: &str,
    options: &[VoiceOption],
    current: Option<&str>,
    picker: Option<OpenJobPicker>,
    query: &Entity<TextField>,
    picked: Option<usize>,
    scroll: &ScrollHandle,
    t: &Theme,
    window: &mut Window,
    cx: &mut Context<CustomizeDialog>,
) -> Stateful<Div> {
    let open = picker == Some(which);
    let trigger = ui::select_trigger(id, value.to_string(), open, window, cx).w(r(220.));
    let mut control = div().relative().flex_none().child(trigger);
    if ui::rising_live(format!("voice-picker-{which:?}"), open, window, cx) {
        control = control.children(render_voice_picker(which, open, options, current, query, picked, scroll, t, window, cx));
    }
    let mut row = div().id(SharedString::from(format!("{id}-row"))).flex().items_center().justify_between().gap(r(12.)).min_h(r(60.)).px(r(16.)).py(r(10.));
    if which == OpenJobPicker::Listen {
        row = row.border_t_1().border_color(t.c.rule);
    }
    row.press_inside(
        t,
        cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.toggle_job_picker(which, window, cx);
        }),
    )
        .child(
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
                        .child(div().text_size(r(12.)).text_color(t.c.faint).child(by.to_string())),
                )
                .child(div().mt(r(2.)).text_size(r(12.5)).text_color(t.c.faint).child(desc)),
        )
        .child(control)
}

/// The picker's options grouped by "engine · source" in first-seen order, filtered by `query` (`VoicePicker.svelte`).
pub fn voice_groups<'a>(options: &'a [VoiceOption], query: &str) -> Vec<(String, Vec<&'a VoiceOption>)> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<(String, Vec<&VoiceOption>)> = Vec::new();
    for o in options {
        if !q.is_empty() && !format!("{} {} {}", o.name, o.description, o.engine).to_lowercase().contains(&q) {
            continue;
        }
        let name = format!("{} · {}", o.engine, o.source);
        match out.iter_mut().find(|(label, _)| *label == name) {
            Some((_, group)) => group.push(o),
            None => out.push((name, vec![o])),
        }
    }
    out
}

/// `VoicePicker.svelte:93`: rise -4 / .97 / 180ms from the top-right corner.
pub const VOICE_PICKER: ui::Rising = ui::Rising { origin: ui::Origin::TopRight, y: -4.0, ms: 180 };

#[allow(clippy::too_many_arguments)]
fn render_voice_picker(
    which: OpenJobPicker,
    open: bool,
    options: &[VoiceOption],
    current: Option<&str>,
    query: &Entity<TextField>,
    picked: Option<usize>,
    scroll: &ScrollHandle,
    t: &Theme,
    window: &mut Window,
    cx: &mut Context<CustomizeDialog>,
) -> Option<AnyElement> {
    let is_voice = which == OpenJobPicker::Voice;
    query.update(cx, |f, cx| f.set_placeholder(if is_voice { "Find a voice" } else { "Find a model" }, cx));
    let typed = query.read(cx).text().trim().to_string();
    let groups = voice_groups(options, &typed);
    let shown: Vec<&VoiceOption> = groups.iter().flat_map(|(_, g)| g.iter().copied()).collect();
    let start = if typed.is_empty() { shown.iter().position(|o| Some(o.id.as_str()) == current).unwrap_or(0) } else { 0 };
    let active = picked.unwrap_or(start).min(shown.len().saturating_sub(1));
    let mut list = div()
        .id("voice-picker-list")
        .max_h(r(260.))
        .overflow_y_scroll()
        .track_scroll(scroll)
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .flex()
        .flex_col()
        .p(r(4.));
    if shown.is_empty() {
        let text = if options.is_empty() {
            if is_voice { "No voices are installed on this computer." } else { "No speech-to-text models are installed on this computer." }
        } else {
            "Nothing matches."
        };
        list = list.child(div().px(r(10.)).py(r(8.)).text_size(r(12.5)).text_color(t.c.faint).child(text));
    }
    let mut picks = Vec::with_capacity(shown.len());
    let mut rows = Vec::with_capacity(shown.len());
    let mut child = 0;
    for (label, group) in groups {
        list = list.child(div().px(r(10.)).pt(r(8.)).pb(r(4.)).text_size(r(12.)).text_color(t.c.faint).child(label));
        child += 1;
        for o in group {
            let i = picks.len();
            let is_cur = current == Some(o.id.as_str());
            let pick = if is_voice {
                Pick::Voice { id: o.id.clone(), current: is_cur }
            } else {
                Pick::Listen { id: o.id.clone(), current: is_cur }
            };
            let opt_id = ElementId::Name(format!("vp-{}-{}", if is_voice { "tts" } else { "stt" }, o.id).into());
            let bg = ui::color(
                (opt_id.clone(), "bg"),
                if i == active { t.c.riddle_wash } else { with_alpha(t.c.riddle_wash, 0.0) },
                tokens::UI_FAST,
                window,
                cx,
            );
            let on_pick = pick.clone();
            let mut row = div()
                .id(opt_id)
                .flex()
                .items_center()
                .justify_between()
                .gap(r(8.))
                .min_h(r(30.))
                .px(r(10.))
                .rounded(r(7.))
                .bg(bg)
                .text_size(r(13.))
                .text_color(t.c.ink)
                .cursor(crate::cursors::hand())
                .on_mouse_move(cx.listener(move |this, _, _, cx| this.highlight_option(i, cx)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.pick(&on_pick, cx);
                    }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(o.name.clone())
                        .child(div().text_size(r(11.5)).text_color(t.c.faint).child(o.description.clone())),
                );
            if is_voice {
                let sample_id = o.id.clone();
                row = row.child(
                    div()
                        .id(SharedString::from(format!("vp-sample-{}", o.id)))
                        .text_size(r(12.))
                        .text_color(t.c.faint)
                        .child("Play")
                        .press(t, move |_, _, cx| {
                            cx.stop_propagation();
                            let id = sample_id.clone();
                            Models::cloned(cx).voice.update(cx, |v, cx| v.toggle_sample(&id, cx));
                        }),
                );
            }
            if is_cur {
                row = row.child(icon_with_stroke(Icon::Check, r(14.), Stroke::W16).text_color(t.c.graphite));
            }
            list = list.child(row);
            picks.push(pick);
            rows.push(child);
            child += 1;
        }
    }

    let card = div()
        .id("voice-picker-card")
        .w(r(300.))
        .overflow_hidden()
        .rounded(r(10.))
        .border_1()
        .border_color(t.c.rule)
        .bg(t.c.paper)
        .shadow(ui::shadows(&t.shadow.lift))
        .flex()
        .flex_col()
        .capture_key_down(cx.listener(move |this, e, _, cx| this.picker_key(e, &picks, &rows, active, cx)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(search_line(query, t))
        .child(list)
        .child(
            div()
                .id("voice-picker-more")
                .px(r(14.))
                .py(r(8.))
                .border_t_1()
                .border_color(t.c.rule)
                .text_size(r(12.5))
                .text_color(t.c.graphite)
                .cursor(crate::cursors::hand())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.providers_ui.open_picker = None;
                        this.scroll_to_end(window, cx);
                        cx.notify();
                    }),
                )
                .child(if is_voice { "Get more voices" } else { "Get more models" }),
        );
    let rising = ui::rising(format!("voice-picker-{which:?}"), open, VOICE_PICKER, card, window, cx)?;
    Some(deferred(div().absolute().right_0().top(r(38.)).child(rising)).with_priority(40).into_any_element())
}

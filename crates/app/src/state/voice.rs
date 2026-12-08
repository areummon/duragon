//! Voice state, pure push-to-talk (`Ptt`) state machine, and core `VoiceClient` wiring
//! (`src/lib/state/voice.svelte.ts`, spec 5.7, design 3.3).
use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use duragon_core::events::VoiceEvent;
use duragon_core::model::Author;
use duragon_core::voice::listen_models::LocalWhisperState;
use duragon_core::voice::{ModelKind, ModelState, VoiceOption, VoiceStatus};
use duragon_editor::{NodeType, Origin, Pos, Selection};
use gpui_kit::{App, Context, Entity, Subscription, Window};

use super::chat::{Chat, ChatEvent};
use super::layers::{CustomizePage, Layer, Modal};
use super::threads::{Threads, ThreadsEvent};
use super::toasts::ToastAction;
use super::Models;
use crate::editor::view::{EditorEvent, NoteEditor};
use crate::services::Services;

/// Minimum Alt hold duration for push-to-talk release to transcribe & insert (spec 5.7).
pub const MIN_HOLD_MS: u64 = 400;
/// Maximum interval between two Alt presses to enter hands-free listening (spec 5.7).
pub const DOUBLE_TAP_MS: u64 = 350;
/// Number of rolling microphone level bars in the listening pill.
pub const LEVEL_BARS: usize = 5;
/// Maximum deduplicated auto-read message IDs kept in memory.
const MAX_SPOKEN_IDS: usize = 200;

/// Active listening mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum VoiceMode {
    #[default]
    Off,
    Hold,
    Hands,
}

impl VoiceMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Hold => "hold",
            Self::Hands => "hands",
        }
    }
}

/// Inputs to the pure push-to-talk state machine (`design.md` §3.3).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PttInput {
    AltDown,
    AltUp,
    OtherKey,
    Escape,
    Blur,
    VadAvailable(bool),
    ListenModelAvailable(bool),
}

/// Side effects emitted by [`Ptt::on`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PttEffect {
    StartListening { hands_free: bool },
    StopAndInsert,
    Cancel,
    StopHands,
    NeedListenModel,
    NeedVadModel,
}

/// Pure push-to-talk and hands-free state machine (no GPUI or I/O dependencies).
///
/// Mirrors `voiceKeydown` / `voiceKeyup` / `voiceBlur` / `stopHandsFree` in `voice.svelte.ts`:
/// - Hold Alt ≥ 400ms then release → `StopAndInsert`; shorter release → `Cancel`.
/// - Any other key pressed while Alt is held → `Cancel` (Alt was used as a shortcut modifier).
/// - Double-tap Alt within 350ms → `Hands` (requires Silero VAD, else `NeedVadModel`).
/// - Alt or Escape while in `Hands` → `StopHands`.
/// - Window blur while in `Hold` → `Cancel` (clears `alt_down`).
#[derive(Clone, Debug, Default)]
pub struct Ptt {
    mode: VoiceMode,
    alt_down: bool,
    alt_used: bool,
    swallow: bool,
    last_down: Option<Instant>,
    hold_since: Option<Instant>,
    listen_model_available: bool,
    vad_available: bool,
}

impl Ptt {
    pub fn new(listen_model_available: bool, vad_available: bool) -> Self {
        Self { listen_model_available, vad_available, ..Self::default() }
    }

    pub fn mode(&self) -> VoiceMode {
        self.mode
    }

    pub fn is_alt_down(&self) -> bool {
        self.alt_down
    }

    pub fn on(&mut self, input: PttInput, now: Instant) -> Vec<PttEffect> {
        let mut effects = Vec::new();
        match input {
            PttInput::VadAvailable(avail) => {
                self.vad_available = avail;
            }
            PttInput::ListenModelAvailable(avail) => {
                self.listen_model_available = avail;
            }
            PttInput::AltDown => {
                if self.alt_down {
                    return effects;
                }
                self.alt_down = true;
                self.alt_used = false;
                self.swallow = false;
                let double = self
                    .last_down
                    .is_some_and(|prev| now.saturating_duration_since(prev) < Duration::from_millis(DOUBLE_TAP_MS));

                if self.mode == VoiceMode::Hands {
                    self.swallow = true;
                    self.last_down = None;
                    self.mode = VoiceMode::Off;
                    effects.push(PttEffect::StopHands);
                    return effects;
                }

                self.last_down = Some(now);

                if !self.listen_model_available {
                    self.swallow = true;
                    effects.push(PttEffect::NeedListenModel);
                    return effects;
                }

                if double && !self.vad_available {
                    if self.mode == VoiceMode::Hold {
                        self.mode = VoiceMode::Off;
                        effects.push(PttEffect::Cancel);
                    }
                    self.swallow = true;
                    effects.push(PttEffect::NeedVadModel);
                    return effects;
                }

                if double {
                    if self.mode == VoiceMode::Hold {
                        effects.push(PttEffect::Cancel);
                    }
                    self.mode = VoiceMode::Hands;
                    self.swallow = true;
                    self.last_down = None;
                    effects.push(PttEffect::StartListening { hands_free: true });
                    return effects;
                }

                self.hold_since = Some(now);
                self.mode = VoiceMode::Hold;
                effects.push(PttEffect::StartListening { hands_free: false });
            }
            PttInput::AltUp => {
                self.alt_down = false;
                if self.swallow {
                    self.swallow = false;
                    return effects;
                }
                if self.mode == VoiceMode::Hold {
                    self.mode = VoiceMode::Off;
                    let held_long_enough = self
                        .hold_since
                        .is_some_and(|since| now.saturating_duration_since(since) >= Duration::from_millis(MIN_HOLD_MS));
                    if !self.alt_used && held_long_enough {
                        effects.push(PttEffect::StopAndInsert);
                    } else {
                        effects.push(PttEffect::Cancel);
                    }
                }
            }
            PttInput::OtherKey => {
                if self.alt_down {
                    self.alt_used = true;
                    if self.mode == VoiceMode::Hold {
                        self.mode = VoiceMode::Off;
                        effects.push(PttEffect::Cancel);
                    }
                }
            }
            PttInput::Escape => match self.mode {
                VoiceMode::Hands => {
                    self.mode = VoiceMode::Off;
                    self.last_down = None;
                    effects.push(PttEffect::StopHands);
                }
                VoiceMode::Hold => {
                    self.alt_used = true;
                    self.mode = VoiceMode::Off;
                    effects.push(PttEffect::Cancel);
                }
                VoiceMode::Off => {}
            },
            PttInput::Blur => {
                self.alt_down = false;
                if self.mode == VoiceMode::Hold {
                    self.mode = VoiceMode::Off;
                    effects.push(PttEffect::Cancel);
                }
            }
        }
        effects
    }
}

/// Microphone levels while listening, ~20 a second. Apart from [`Voice`] so only the listening pill redraws for them.
#[derive(Default)]
pub struct MicLevels {
    /// Rolling 5-bar levels, newest last.
    pub levels: [f32; LEVEL_BARS],
    /// Latest level (0..=1).
    pub level: f32,
}

impl MicLevels {
    pub fn set(&mut self, levels: [f32; LEVEL_BARS], cx: &mut Context<Self>) {
        self.levels = levels;
        self.level = levels[LEVEL_BARS - 1];
        cx.notify();
    }

    fn push(&mut self, level: f32, cx: &mut Context<Self>) {
        self.levels.rotate_left(1);
        self.levels[LEVEL_BARS - 1] = level;
        self.level = level;
        cx.notify();
    }
}

enum ListenJob {
    Start { hands_free: bool, chosen: String },
    Stop { insert_words: bool, seq: u64 },
}

/// App-wide voice store: helper status, mic levels, push-to-talk, TTS playback, and auto-read.
#[derive(Default)]
pub struct Voice {
    pub status: Option<VoiceStatus>,
    pub voices: Vec<VoiceOption>,
    pub listen_models: Vec<VoiceOption>,
    /// The model being removed from disk.
    pub removing: Option<ModelKind>,
    /// Why the last install or removal failed.
    pub install_error: Option<String>,
    pub local_whisper: Option<LocalWhisperState>,
    pub local_error: Option<String>,
    pub mode: VoiceMode,
    /// The message currently being read aloud, if any.
    pub speaking_message_id: Option<String>,
    pub playing: bool,
    /// Latest `(text, is_final)` transcript from the voice helper.
    pub transcript: Option<(String, bool)>,
    ptt: Ptt,
    alt_was_down: bool,
    spoken: HashSet<String>,
    starting_speech: bool,
    initialized: bool,
    listen_seq: u64,
    listen_lane: VecDeque<ListenJob>,
    listen_running: bool,
    /// Per-note subscriptions (editor typing → interrupt speech, chat arrival → auto-read).
    scope_subs: Vec<Subscription>,
}

impl Voice {
    /// Replaces per-note subscriptions when `Session` opens a note.
    pub fn attach_scope(
        &mut self,
        editor: Option<&Entity<NoteEditor>>,
        threads: &Entity<Threads>,
        chat: &Entity<Chat>,
        cx: &mut Context<Self>,
    ) {
        self.scope_subs.clear();
        if let Some(ed) = editor {
            self.scope_subs.push(cx.subscribe(ed, |this, _, event: &EditorEvent, cx| {
                if *event == EditorEvent::Typed {
                    this.interrupt_speech(cx);
                }
            }));
        }
        self.scope_subs.push(cx.subscribe(threads, |this, _, event: &ThreadsEvent, cx| {
            if let ThreadsEvent::RiddledMessage { note_id, message_id, text } = event {
                this.auto_speak(note_id, message_id, Author::Riddled, text, cx);
            }
        }));
        self.scope_subs.push(cx.subscribe(chat, |this, _, event: &ChatEvent, cx| match event {
            ChatEvent::MessageArrived(msg) => {
                this.auto_speak(&msg.note_id, &msg.id, msg.author, &msg.text, cx);
            }
        }));
    }

    /// Loads initial voice model status and available listen models from core without spawning the helper.
    pub fn init(&mut self, cx: &mut Context<Self>) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        let task = Services::query(cx, |s| {
            let status = s.voice.status();
            let whisper = s.db.get_local_whisper()?;
            let listen_models = s.voice.listen_models(&whisper).into_iter().map(|m| m.option()).collect::<Vec<_>>();
            Ok((status, listen_models))
        });
        cx.spawn(async move |this, cx| {
            if let Ok((status, listen_models)) = task.await {
                let _ = this.update(cx, |v, cx| {
                    let now = cx.background_executor().now();
                    v.ptt.on(PttInput::VadAvailable(status.vad == ModelState::Ready), now);
                    v.ptt.on(PttInput::ListenModelAvailable(!listen_models.is_empty()), now);
                    v.status = Some(status);
                    v.listen_models = listen_models;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Refreshes available TTS voices and STT listen models.
    pub fn refresh_voices(&mut self, system: bool, cx: &mut Context<Self>) {
        let task = Services::query(cx, move |s| {
            let voices = s.voice.voices(system);
            let whisper = s.db.get_local_whisper()?;
            let listen_models = s.voice.listen_models(&whisper).into_iter().map(|m| m.option()).collect::<Vec<_>>();
            Ok((voices, listen_models))
        });
        cx.spawn(async move |this, cx| {
            if let Ok((voices, listen_models)) = task.await {
                let _ = this.update(cx, |v, cx| {
                    let now = cx.background_executor().now();
                    v.ptt.on(PttInput::ListenModelAvailable(!listen_models.is_empty()), now);
                    v.voices = voices;
                    v.listen_models = listen_models;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn is_alt_down(&self) -> bool {
        self.ptt.is_alt_down()
    }

    pub fn is_starting_speech(&self) -> bool {
        self.starting_speech
    }

    pub fn has_spoken(&self, message_id: &str) -> bool {
        self.spoken.contains(message_id)
    }

    pub fn sample_playing(&self, voice_id: &str) -> bool {
        self.playing && self.speaking_message_id.as_deref() == Some(sample_id(voice_id).as_str())
    }

    /// Applies an incoming `CoreEvent::Voice` from `events::route`.
    pub fn apply(&mut self, event: VoiceEvent, cx: &mut Context<Self>) {
        match event {
            VoiceEvent::Status(s) => {
                let changed_models = self
                    .status
                    .as_ref()
                    .is_none_or(|was| was.stt != s.stt || was.tts != s.tts);
                let now = cx.background_executor().now();
                self.ptt.on(PttInput::VadAvailable(s.vad == ModelState::Ready), now);
                if s.stt == ModelState::Ready {
                    self.ptt.on(PttInput::ListenModelAvailable(true), now);
                }
                self.status = Some(s);
                if changed_models && cx.try_global::<Services>().is_some() {
                    self.refresh_voices(false, cx);
                }
            }
            VoiceEvent::Level(l) => {
                let clamped = l.clamp(0.0, 1.0);
                Models::cloned(cx).mic.update(cx, |m, cx| m.push(clamped, cx));
                return;
            }
            VoiceEvent::Transcript { text, is_final } => {
                let hands_free_final = self.mode == VoiceMode::Hands && is_final;
                let trimmed = text.trim().to_string();
                self.transcript = Some((text, is_final));
                if hands_free_final && !trimmed.is_empty() {
                    insert_transcript_into_target(&trimmed, true, cx);
                }
            }
            VoiceEvent::Speaking { message_id, playing } => {
                if playing {
                    self.starting_speech = false;
                }
                self.playing = playing;
                self.speaking_message_id = if playing { message_id } else { None };
            }
        }
        cx.notify();
    }

    /// Edge-detects Alt modifier press/release from GPUI `ModifiersChangedEvent`.
    pub fn on_modifiers_changed(&mut self, alt_down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if alt_down == self.alt_was_down {
            return;
        }
        self.alt_was_down = alt_down;
        let input = if alt_down { PttInput::AltDown } else { PttInput::AltUp };
        self.drive_ptt(input, Some(window), cx);
    }

    /// Any non-Alt key pressed while Alt is held cancels push-to-talk (so Alt+key shortcuts work).
    pub fn on_other_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drive_ptt(PttInput::OtherKey, Some(window), cx);
    }

    /// Escape stops hands-free or cancels an active hold. Returns `true` if listening was active.
    pub fn on_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_active = self.mode != VoiceMode::Off;
        self.drive_ptt(PttInput::Escape, Some(window), cx);
        was_active
    }

    /// Window blur cancels an active hold and clears Alt tracking.
    pub fn on_blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.alt_was_down = false;
        self.drive_ptt(PttInput::Blur, Some(window), cx);
    }

    /// Stops hands-free listening if currently active.
    pub fn stop_hands_free(&mut self, cx: &mut Context<Self>) {
        if self.mode == VoiceMode::Hands {
            self.drive_ptt(PttInput::Escape, None, cx);
        }
    }

    /// Speaks `text` aloud through core's `VoiceClient`. If no voice is installed, toasts with an Open action.
    pub fn read_aloud(
        &mut self,
        message_id: Option<String>,
        text: String,
        voice_override: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if text.trim().is_empty() {
            return;
        }
        self.starting_speech = true;
        cx.notify();

        let (default_voice, speed) = {
            let s = Models::get(cx).settings.read(cx).value();
            (s.voice_name.clone(), s.speaking_speed as f32)
        };
        let voice_name = voice_override.unwrap_or(default_voice);
        let cached_voices = self.voices.clone();

        let task = Services::run_async(cx, move |s| {
            Box::pin(async move {
                let voices = if cached_voices.is_empty() {
                    tokio::task::spawn_blocking({
                        let vc = s.voice.clone();
                        move || vc.voices(false)
                    })
                    .await
                    .unwrap_or_default()
                } else {
                    cached_voices
                };
                if voices.is_empty() {
                    return Ok(SpeakOutcome::NoVoices);
                }
                s.voice.speak(message_id, &text, &voice_name, speed).await?;
                Ok(SpeakOutcome::Started(voices))
            })
        });

        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |v, cx| match result {
                Ok(SpeakOutcome::NoVoices) => {
                    v.starting_speech = false;
                    need_voice_model("Speaking needs a voice. Get one in Customize → Voice.", cx);
                    cx.notify();
                }
                Ok(SpeakOutcome::Started(voices)) => {
                    if v.voices.is_empty() {
                        v.voices = voices;
                    }
                    // If interrupted before speak finished starting, ensure playback stops.
                    if !v.starting_speech && !v.playing {
                        v.stop_speaking_backend(cx);
                    }
                    cx.notify();
                }
                Err(e) => {
                    v.starting_speech = false;
                    Models::cloned(cx).toasts.update(cx, |t, cx| t.show(e.to_string(), None, cx));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Stops any active or pending speech playback.
    pub fn stop_speaking(&mut self, cx: &mut Context<Self>) {
        self.starting_speech = false;
        self.playing = false;
        self.speaking_message_id = None;
        self.stop_speaking_backend(cx);
        cx.notify();
    }

    /// Called on `EditorEvent::Typed`: stops playback or speech about to begin.
    pub fn interrupt_speech(&mut self, cx: &mut Context<Self>) {
        if self.playing || self.starting_speech {
            self.stop_speaking(cx);
        }
    }

    /// Plays or stops the sample phrase `"Does this still hold?"` in `voice_id`.
    pub fn toggle_sample(&mut self, voice_id: &str, cx: &mut Context<Self>) {
        if self.sample_playing(voice_id) {
            self.stop_speaking(cx);
        } else {
            self.read_aloud(Some(sample_id(voice_id)), "Does this still hold?".into(), Some(voice_id.into()), cx);
        }
    }

    /// Auto-read hook for newly arrived assistant messages (Chat, Threads, and E7/P8 callers).
    /// Speaks each `Author::Riddled` message at most once when the open note matches `note_id` and has `voice_on`.
    pub fn auto_speak(&mut self, note_id: &str, message_id: &str, author: Author, text: &str, cx: &mut Context<Self>) {
        if author != Author::Riddled || self.spoken.contains(message_id) || text.trim().is_empty() {
            return;
        }
        if self.spoken.len() >= MAX_SPOKEN_IDS {
            self.spoken.clear();
        }
        self.spoken.insert(message_id.to_string());

        let should_speak = Models::get(cx)
            .session
            .read(cx)
            .scope()
            .is_some_and(|scope| scope.id == note_id && scope.note.read(cx).note.voice_on);

        if should_speak {
            self.read_aloud(Some(message_id.to_string()), text.to_string(), None, cx);
        }
    }

    /// Seeds listening state directly (for parity screenshots and headless tests).
    pub fn seed_listening(&mut self, mode: VoiceMode, levels: [f32; LEVEL_BARS], cx: &mut Context<Self>) {
        self.mode = mode;
        Models::cloned(cx).mic.update(cx, |m, cx| m.set(levels, cx));
        self.ptt.mode = mode;
        cx.notify();
    }

    /// Seeds available listen/VAD capabilities on the internal `Ptt` state machine (for tests).
    pub fn set_capabilities(&mut self, listen_model: bool, vad: bool, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.ptt.on(PttInput::ListenModelAvailable(listen_model), now);
        self.ptt.on(PttInput::VadAvailable(vad), now);
    }

    fn drive_ptt(&mut self, input: PttInput, _window: Option<&mut Window>, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let effects = self.ptt.on(input, now);
        self.mode = self.ptt.mode();
        for effect in effects {
            match effect {
                PttEffect::StartListening { hands_free } => {
                    Models::cloned(cx).mic.update(cx, |m, cx| m.set([0.0; LEVEL_BARS], cx));
                    self.start_listening_backend(hands_free, cx);
                }
                PttEffect::StopAndInsert => {
                    self.stop_listening_backend(true, cx);
                }
                PttEffect::Cancel | PttEffect::StopHands => {
                    self.stop_listening_backend(false, cx);
                }
                PttEffect::NeedListenModel => {
                    need_voice_model("Speech to text needs a model. Get one in Customize → Voice.", cx);
                }
                PttEffect::NeedVadModel => {
                    need_voice_model("Hands-free listening needs Silero VAD. Install it in Customize → Voice.", cx);
                }
            }
        }
        cx.notify();
    }

    fn start_listening_backend(&mut self, hands_free: bool, cx: &mut Context<Self>) {
        if cx.try_global::<Services>().is_none() {
            return;
        }
        self.listen_seq += 1;
        let chosen = Models::get(cx).settings.read(cx).value().listen_model.clone();
        self.listen_lane.push_back(ListenJob::Start { hands_free, chosen });
        self.pump_listen(cx);
    }

    fn stop_listening_backend(&mut self, insert_words: bool, cx: &mut Context<Self>) {
        if cx.try_global::<Services>().is_none() {
            return;
        }
        self.listen_seq += 1;
        let seq = self.listen_seq;
        self.listen_lane.push_back(ListenJob::Stop { insert_words, seq });
        self.pump_listen(cx);
    }

    /// Starts and stops reach the core one at a time, in the order they were asked (`serial` in `voice.svelte.ts`).
    fn pump_listen(&mut self, cx: &mut Context<Self>) {
        if self.listen_running {
            return;
        }
        let Some(job) = self.listen_lane.pop_front() else {
            return;
        };
        self.listen_running = true;
        let (task, insert_at) = match job {
            ListenJob::Start { hands_free, chosen } => (
                Services::run_async(cx, move |s| {
                    Box::pin(async move {
                        let whisper = tokio::task::spawn_blocking({
                            let db = s.db.clone();
                            move || db.get_local_whisper()
                        })
                        .await??;
                        s.voice.listen_start(hands_free, &chosen, &whisper).await?;
                        Ok(String::new())
                    })
                }),
                None,
            ),
            ListenJob::Stop { insert_words, seq } => (
                Services::run_async(cx, |s| Box::pin(async move { s.voice.listen_stop().await })),
                insert_words.then_some(seq),
            ),
        };
        cx.spawn(async move |this, cx| {
            let text = task.await.unwrap_or_default();
            let _ = this.update(cx, |v, cx| {
                v.listen_running = false;
                if let Some(seq) = insert_at {
                    if v.listen_seq == seq && !text.trim().is_empty() {
                        insert_transcript_into_target(&text, false, cx);
                    }
                }
                v.pump_listen(cx);
            });
        })
        .detach();
    }

    fn stop_speaking_backend(&self, cx: &App) {
        if cx.try_global::<Services>().is_none() {
            return;
        }
        Services::run_async(cx, |s| Box::pin(async move { s.voice.stop_speaking().await })).detach();
    }
}

enum SpeakOutcome {
    NoVoices,
    Started(Vec<VoiceOption>),
}

fn sample_id(voice_id: &str) -> String {
    format!("sample:{voice_id}")
}

fn need_voice_model(text: &str, cx: &mut App) {
    let action = ToastAction::new("Open", |window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.open(Layer::Modal(Modal::Customize(CustomizePage::Voice)), window, cx);
        });
    });
    Models::cloned(cx).toasts.update(cx, |t, cx| t.show(text, Some(action), cx));
}

/// Inserts dictated text into the active note editor.
///
/// Mirrors `caretReady` / `insertWords` / `insertParagraph` in `voice.svelte.ts:121-141`:
/// - If the caret is in the title, moves it to the end of the document body first.
/// - Hold-to-speak (`as_paragraph = false`): inserts inline words, prepending a space when needed.
/// - Hands-free (`as_paragraph = true`): splits to a new paragraph when the current block is non-empty.
pub fn insert_transcript_into_target(text: &str, as_paragraph: bool, cx: &mut App) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    let Some(editor) = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()) else {
        return;
    };
    editor.update(cx, |ed, cx| {
        let mut tr = ed.state().tr(Origin::Input, ed.now_ms());
        let from = tr.selection().from(tr.doc());
        let in_title = tr.doc().resolve(from).is_ok_and(|r| *r.parent().ty() == NodeType::Title);
        if in_title {
            let end_pos = Pos::new(tr.doc().content().size().saturating_sub(1));
            tr.set_selection(Selection::cursor(end_pos));
        }

        let cur_from = tr.selection().from(tr.doc());
        if as_paragraph {
            let is_empty_block = tr.doc().resolve(cur_from).is_ok_and(|r| r.parent().content().size() == 0);
            if !is_empty_block {
                let _ = tr.split(cur_from, 1, None);
            }
            let _ = tr.insert_text(trimmed, None);
        } else {
            let needs_space = tr.doc().resolve(cur_from).ok().is_some_and(|r| {
                r.node_before()
                    .and_then(|n| n.text().map(|before| !before.is_empty() && !before.ends_with(char::is_whitespace)))
                    .unwrap_or(false)
            });
            let payload = if needs_space { format!(" {trimmed}") } else { trimmed.to_string() };
            let _ = tr.insert_text(&payload, None);
        }
        ed.dispatch(tr, cx);
        ed.request_focus();
    });
}

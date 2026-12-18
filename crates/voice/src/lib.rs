//! Local voice for Duragon: Parakeet or whisper.cpp speech-to-text, Kokoro text-to-speech, Silero VAD.
//! Self-contained so `duragon-core` and its tests never link the native speech libraries.
pub mod audio;
pub mod models;
pub mod stt;
pub mod tts;
pub mod wav;

use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use audio::{Capture, Player, PlayerCancel};
use models::Kind;
use stt::{ListenModel, Recognizer, Stt};
use tts::Tts;
pub use tts::VoiceOption;

/// Where events go (`voice:status`, `voice:level`, `voice:transcript`, `voice:speaking`).
pub type Emit = Arc<dyn Fn(&str, Value) + Send + Sync>;

const MAX_HOLD_SECONDS: usize = 300;
const IDLE_UNLOAD: Duration = Duration::from_secs(180);
const MAX_TTS_LOOKAHEAD_SECS: usize = 4;

/// Ask glibc to return freed ONNX / model arenas to the OS on Linux.
pub fn trim_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        extern "C" {
            fn malloc_trim(pad: usize) -> std::ffi::c_int;
        }
        unsafe {
            malloc_trim(0);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelState {
    Missing,
    Downloading,
    Ready,
    Error,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatus {
    pub stt: ModelState,
    pub vad: ModelState,
    pub tts: ModelState,
    pub progress: f32,
    pub error: Option<String>,
    pub listening: bool,
}

struct Listen {
    capture: Capture,
    worker: JoinHandle<String>,
}

struct Speak {
    cancel: Arc<AtomicBool>,
    player: Option<PlayerCancel>,
    join: JoinHandle<()>,
}

struct Inner {
    status: VoiceStatus,
    listen: Option<Listen>,
    speak: Option<Speak>,
}

impl VoiceStatus {
    fn state(&mut self, kind: Kind) -> &mut ModelState {
        match kind {
            Kind::Stt => &mut self.stt,
            Kind::Vad => &mut self.vad,
            Kind::Tts => &mut self.tts,
        }
    }

    fn downloading(&self) -> bool {
        [self.stt, self.vad, self.tts].contains(&ModelState::Downloading)
    }
}

impl Inner {
    /// A voice that reaches its end leaves its thread here, finished.
    fn speaking(&self) -> bool {
        self.speak.as_ref().is_some_and(|s| !s.join.is_finished())
    }
}

struct Cached<T> {
    model: Arc<T>,
    last_used: Instant,
}

#[derive(Clone)]
pub struct Voice {
    models: PathBuf,
    emit: Emit,
    inner: Arc<Mutex<Inner>>,
    stt: Arc<Mutex<Option<Cached<Stt>>>>,
    vad: Arc<Mutex<Option<Cached<sherpa_onnx::VoiceActivityDetector>>>>,
    tts: Arc<Mutex<Option<Cached<Tts>>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Voice {
    /// `models` is `<app_data_dir>/models`.
    pub fn new(models: PathBuf, emit: Emit) -> Self {
        Self {
            models,
            emit,
            inner: Arc::new(Mutex::new(Inner {
                status: VoiceStatus {
                    stt: ModelState::Missing,
                    vad: ModelState::Missing,
                    tts: ModelState::Missing,
                    progress: 0.0,
                    error: None,
                    listening: false,
                },
                listen: None,
                speak: None,
            })),
            stt: Arc::default(),
            vad: Arc::default(),
            tts: Arc::default(),
        }
    }

    pub fn models_dir(&self) -> &std::path::Path {
        &self.models
    }

    pub fn voices(&self) -> Vec<VoiceOption> {
        tts::voices()
    }

    /// Current state, with ready/missing re-read from disk.
    pub fn status(&self) -> VoiceStatus {
        let mut g = lock(&self.inner);
        for kind in Kind::ALL {
            let ready = models::is_ready(&self.models, kind);
            let slot = g.status.state(kind);
            if *slot != ModelState::Downloading {
                *slot = match (ready, *slot) {
                    (true, _) => ModelState::Ready,
                    (false, ModelState::Error) => ModelState::Error,
                    (false, _) => ModelState::Missing,
                };
            }
        }
        g.status.clone()
    }

    fn emit_status(&self) {
        let s = self.status();
        (self.emit)("voice:status", serde_json::to_value(s).unwrap_or(Value::Null));
    }

    fn set_state(&self, kind: Kind, state: ModelState, progress: Option<f32>, error: Option<String>) {
        {
            let mut g = lock(&self.inner);
            *g.status.state(kind) = state;
            if let Some(p) = progress {
                g.status.progress = p;
            }
            g.status.error = error;
        }
        self.emit_status();
    }

    /// Downloads one model, one download at a time. Resumable (`.part` files) and atomic (rename on completion).
    pub async fn install(&self, kind: Kind) -> Result<()> {
        let asset = kind.asset();
        {
            let mut g = lock(&self.inner);
            if g.status.downloading() {
                return Ok(());
            }
            g.status.error = None;
            g.status.progress = 0.0;
            *g.status.state(kind) = ModelState::Downloading;
        }
        self.emit_status();
        let client = reqwest::Client::builder().build()?;
        let me = self.clone();
        let mut last = Instant::now() - Duration::from_secs(1);
        let mut on_bytes = move |b: u64| {
            if last.elapsed() < Duration::from_millis(100) {
                return;
            }
            last = Instant::now();
            lock(&me.inner).status.progress = b.min(asset.bytes) as f32 / asset.bytes as f32;
            me.emit_status();
        };
        if let Err(e) = models::install_asset(&client, asset, &self.models, &mut on_bytes).await {
            let msg = format!("{e:#}");
            self.set_state(kind, ModelState::Error, None, Some(msg.clone()));
            return Err(anyhow!(msg));
        }
        self.set_state(kind, ModelState::Ready, Some(1.0), None);
        Ok(())
    }

    fn stt_model(&self) -> Result<Arc<Stt>> {
        let mut cell = lock(&self.stt);
        if let Some(c) = cell.as_mut() {
            c.last_used = Instant::now();
            return Ok(c.model.clone());
        }
        if !models::is_ready(&self.models, Kind::Stt) {
            bail!("The speech recognition model is not installed yet.");
        }
        let s = Arc::new(Stt::load(&self.models)?);
        *cell = Some(Cached { model: s.clone(), last_used: Instant::now() });
        Ok(s)
    }

    fn vad_model(&self) -> Result<Arc<sherpa_onnx::VoiceActivityDetector>> {
        let mut cell = lock(&self.vad);
        if let Some(c) = cell.as_mut() {
            c.last_used = Instant::now();
            c.model.reset();
            c.model.clear();
            return Ok(c.model.clone());
        }
        if !models::is_ready(&self.models, Kind::Vad) {
            bail!("Hands-free listening needs Silero VAD. Install it in Customize → Voice models.");
        }
        let v = Arc::new(stt::new_vad(&self.models)?);
        *cell = Some(Cached { model: v.clone(), last_used: Instant::now() });
        Ok(v)
    }

    fn tts_model(&self) -> Result<Arc<Tts>> {
        let mut cell = lock(&self.tts);
        if let Some(c) = cell.as_mut() {
            c.last_used = Instant::now();
            return Ok(c.model.clone());
        }
        if !models::is_ready(&self.models, Kind::Tts) {
            bail!("The voice model is not installed yet.");
        }
        let t = Arc::new(Tts::load(&self.models)?);
        *cell = Some(Cached { model: t.clone(), last_used: Instant::now() });
        Ok(t)
    }

    /// Drops cached ONNX models that have been idle longer than `max_idle`, freeing RAM.
    pub fn unload_idle(&self, max_idle: Duration) -> bool {
        let active = {
            let g = lock(&self.inner);
            (g.listen.is_some(), g.speaking())
        };
        let mut dropped = false;
        if !active.0 {
            let mut cell = lock(&self.stt);
            if cell.as_ref().is_some_and(|c| c.last_used.elapsed() >= max_idle) {
                *cell = None;
                dropped = true;
            }
            let mut vad_cell = lock(&self.vad);
            if vad_cell.as_ref().is_some_and(|c| c.last_used.elapsed() >= max_idle) {
                *vad_cell = None;
                dropped = true;
            }
        }
        if !active.1 {
            let mut cell = lock(&self.tts);
            if cell.as_ref().is_some_and(|c| c.last_used.elapsed() >= max_idle) {
                *cell = None;
                dropped = true;
            }
        }
        if dropped {
            trim_heap();
        }
        dropped
    }

    /// True while downloading, listening, or speaking.
    pub fn is_busy(&self) -> bool {
        let g = lock(&self.inner);
        g.listen.is_some() || g.speaking() || g.status.downloading()
    }

    /// Unloads idle models after the default timeout.
    pub fn unload_if_idle(&self) -> bool {
        self.unload_idle(IDLE_UNLOAD)
    }

    /// Transcribes 16 kHz mono samples.
    pub fn transcribe(&self, samples: &[f32]) -> Result<String> {
        self.stt_model()?.transcribe(samples)
    }

    /// Synthesizes text to samples at the returned rate.
    pub fn synthesize(&self, text: &str, voice: &str, speed: f32) -> Result<(Vec<f32>, u32)> {
        let t = self.tts_model()?;
        let mut all = Vec::new();
        for s in tts::split_sentences(text) {
            all.extend(t.synth(&s, voice, speed)?);
        }
        Ok((all, t.sample_rate()))
    }

    /// Starts the microphone. Blocking: loads Parakeet on first use.
    pub fn listen_start(&self, hands_free: bool, model: ListenModel) -> Result<()> {
        if lock(&self.inner).listen.is_some() {
            let _ = self.listen_stop();
        }
        if hands_free && !models::is_ready(&self.models, Kind::Vad) {
            bail!("Hands-free listening needs Silero VAD. Install it in Customize → Voice models.");
        }
        let recognizer = match model {
            ListenModel::Parakeet => Recognizer::Parakeet(self.stt_model()?),
            ListenModel::Whisper(w) => Recognizer::Whisper(w),
        };
        let vad = if hands_free { Some(self.vad_model()?) } else { None };
        let (tx, rx) = mpsc::channel();
        let capture = Capture::start(tx)?;
        let emit = self.emit.clone();
        let worker = thread::Builder::new()
            .name("duragon-listen".into())
            .spawn(move || run_listen(rx, recognizer, vad, emit))?;
        {
            let mut g = lock(&self.inner);
            g.listen = Some(Listen { capture, worker });
            g.status.listening = true;
        }
        self.emit_status();
        Ok(())
    }

    /// Ends capture, finishes transcribing, and returns everything recognised in the session.
    pub fn listen_stop(&self) -> Result<String> {
        let Some(mut l) = lock(&self.inner).listen.take() else {
            return Ok(String::new());
        };
        l.capture.stop();
        let text = l.worker.join().map_err(|_| anyhow!("listening thread panicked"))?;
        lock(&self.inner).status.listening = false;
        self.emit_status();
        Ok(text)
    }

    /// Speaks `text` sentence by sentence, playing the first one as soon as it is ready.
    pub fn speak(&self, message_id: Option<String>, text: &str, voice: &str, speed: f32) -> Result<()> {
        self.stop_speaking();
        let sentences = tts::split_sentences(text);
        if sentences.is_empty() {
            return Ok(());
        }
        let tts = self.tts_model()?;
        let player = Player::open()?;
        let player_cancel = player.cancel_handle();
        let cancel = Arc::new(AtomicBool::new(false));
        let (cancel2, emit, voice) = (cancel.clone(), self.emit.clone(), voice.to_string());
        let join = thread::Builder::new().name("duragon-speak".into()).spawn(move || {
            let event = |playing: bool| emit("voice:speaking", json!({ "messageId": message_id, "playing": playing }));
            event(true);
            let rate = tts.sample_rate();
            let max_buffered = player.rate() as usize * MAX_TTS_LOOKAHEAD_SECS;
            for s in &sentences {
                if cancel2.load(Ordering::Relaxed) || !player.wait_for_room(max_buffered) {
                    break;
                }
                match tts.synth(s, &voice, speed) {
                    Ok(audio) => {
                        if cancel2.load(Ordering::Relaxed) {
                            break;
                        }
                        player.push(&audio, rate);
                    }
                    Err(e) => {
                        eprintln!("duragon: speech failed: {e:#}");
                        break;
                    }
                }
            }
            if !cancel2.load(Ordering::Relaxed) && player.wait_until_drained() {
                player.wait_tail(Duration::from_millis(200));
            }
            drop(player);
            event(false);
        })?;
        lock(&self.inner).speak = Some(Speak { cancel, player: Some(player_cancel), join });
        Ok(())
    }

    pub fn stop_speaking(&self) {
        if let Some(s) = lock(&self.inner).speak.take() {
            s.cancel.store(true, Ordering::Relaxed);
            if let Some(p) = s.player {
                p.cancel();
            }
            let _ = s.join.join();
        }
    }
}

fn run_listen(
    rx: mpsc::Receiver<Vec<f32>>,
    stt: Recognizer,
    vad: Option<Arc<sherpa_onnx::VoiceActivityDetector>>,
    emit: Emit,
) -> String {
    let (seg_tx, seg_rx) = mpsc::channel::<Vec<f32>>();
    let emit2 = emit.clone();
    let transcriber = thread::spawn(move || {
        let mut parts: Vec<String> = Vec::new();
        for seg in seg_rx {
            match stt.transcribe(&seg) {
                Ok(t) if !t.is_empty() => {
                    emit2("voice:transcript", json!({ "text": t, "final": true }));
                    parts.push(t);
                }
                Ok(_) => {}
                Err(e) => eprintln!("duragon: transcription failed: {e:#}"),
            }
        }
        parts.join(" ")
    });
    let drain = |v: &sherpa_onnx::VoiceActivityDetector| {
        while let Some(seg) = v.front() {
            let samples = seg.samples().to_vec();
            drop(seg);
            v.pop();
            let _ = seg_tx.send(samples);
        }
    };
    let mut held: Vec<f32> = Vec::new();
    let mut meter_sum_sq: f64 = 0.0;
    let mut meter_count: usize = 0;
    let mut last_level = Instant::now();
    for chunk in rx {
        for &x in &chunk {
            let xf = x as f64;
            meter_sum_sq += xf * xf;
        }
        meter_count += chunk.len();
        if last_level.elapsed() >= Duration::from_millis(50) {
            let lvl = if meter_count == 0 {
                0.0f32
            } else {
                let rms = (meter_sum_sq / meter_count as f64).sqrt() as f32;
                (rms * 5.0).min(1.0)
            };
            emit("voice:level", json!(lvl));
            meter_sum_sq = 0.0;
            meter_count = 0;
            last_level = Instant::now();
        }
        match vad.as_deref() {
            Some(v) => {
                v.accept_waveform(&chunk);
                drain(v);
            }
            None if held.len() < MAX_HOLD_SECONDS * audio::STT_RATE as usize => held.extend_from_slice(&chunk),
            None => {}
        }
    }
    emit("voice:level", json!(0.0));
    match vad.as_deref() {
        Some(v) => {
            v.flush();
            drain(v);
        }
        None => {
            let _ = seg_tx.send(held);
        }
    }
    drop(seg_tx);
    transcriber.join().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_voice_that_reached_its_end_is_idle() {
        let voice = Voice::new(PathBuf::new(), Arc::new(|_, _| {}));
        let (end, ended) = mpsc::channel::<()>();
        let join = thread::spawn(move || {
            let _ = ended.recv();
        });
        lock(&voice.inner).speak = Some(Speak { cancel: Arc::default(), player: None, join });
        assert!(voice.is_busy(), "busy while it speaks");

        drop(end);
        let deadline = Instant::now() + Duration::from_secs(2);
        while voice.is_busy() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!voice.is_busy(), "still busy after it stopped speaking");
    }
}

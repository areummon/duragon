//! Installing and removing Duragon's voice models, and the local whisper.cpp setup (`VoicePage.svelte`).
use std::path::PathBuf;

use duragon_core::consent::{plain, Asks};
use duragon_core::voice::listen_models::{inspect_custom, validate_whisper_bin, validate_whisper_model, LocalWhisperState};
use duragon_core::voice::{ModelKind, ModelState};
use gpui_kit::Context;

use super::voice::Voice;
use crate::services::Services;

fn busy(v: &Voice) -> bool {
    v.status
        .as_ref()
        .is_some_and(|s| [s.stt, s.vad, s.tts].contains(&ModelState::Downloading))
}

impl Voice {
    /// A download or a removal is under way, so no other model can be installed or removed.
    pub fn models_busy(&self) -> bool {
        busy(self) || self.removing.is_some()
    }

    /// The error line under the model list: what the helper reported, or why a request failed.
    pub fn model_error(&self) -> Option<&str> {
        self.status.as_ref().and_then(|s| s.error.as_deref()).or(self.install_error.as_deref())
    }

    pub fn install_model(&mut self, kind: ModelKind, cx: &mut Context<Self>) {
        if self.models_busy() {
            return;
        }
        self.install_error = None;
        let task = Services::run_async(cx, move |s| Box::pin(async move { s.voice.install(kind).await }));
        cx.notify();
        cx.spawn(async move |this, cx| {
            if let Err(e) = task.await {
                let _ = this.update(cx, |v, cx| {
                    v.install_error = Some(e.to_string());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn remove_model(&mut self, kind: ModelKind, cx: &mut Context<Self>) {
        if self.models_busy() {
            return;
        }
        self.install_error = None;
        self.removing = Some(kind);
        let task = Services::query(cx, move |s| s.voice.remove_model(kind));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |v, cx| {
                v.removing = None;
                match res {
                    Ok(status) => {
                        v.status = Some(status);
                        v.refresh_voices(false, cx);
                    }
                    Err(e) => v.install_error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn load_local_whisper(&mut self, cx: &mut Context<Self>) {
        self.run_local_whisper(|s| {
            let config = s.db.get_local_whisper()?;
            Ok(inspect_custom(&config))
        }, cx);
    }

    pub fn add_whisper_model(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.run_local_whisper(move |s| {
            let canon = validate_whisper_model(&path)?.display().to_string();
            let mut config = s.db.get_local_whisper()?;
            if !config.models.contains(&canon) {
                config.models.push(canon);
                s.db.save_local_whisper(&config)?;
            }
            Ok(inspect_custom(&config))
        }, cx);
    }

    pub fn remove_whisper_model(&mut self, path: String, cx: &mut Context<Self>) {
        self.run_local_whisper(move |s| {
            let mut config = s.db.get_local_whisper()?;
            config.models.retain(|p| p != &path);
            s.db.save_local_whisper(&config)?;
            Ok(inspect_custom(&config))
        }, cx);
    }

    /// A new binary runs on this computer, so the writer is asked first. `None` goes back to the one on the PATH.
    pub fn set_whisper_bin(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.local_error = None;
        let validate = Services::query(cx, move |s| {
            let bin = match path {
                Some(p) => Some(validate_whisper_bin(&p)?.display().to_string()),
                None => None,
            };
            Ok((bin, s.db.get_local_whisper()?.bin))
        });
        cx.spawn(async move |this, cx| {
            let outcome: anyhow::Result<()> = async {
                let (bin, current) = validate.await?;
                if let Some(new) = bin.as_ref().filter(|b| current.as_deref() != Some(b.as_str())) {
                    let asks = Asks { programs: vec![plain(new)], addresses: vec![] };
                    let allowed = cx.update(|cx| crate::state::settings::ask_consent(&asks, cx)).await;
                    if !allowed {
                        anyhow::bail!("The change was not allowed");
                    }
                }
                let saved = cx.update(|cx| {
                    Services::query(cx, move |s| {
                        let mut config = s.db.get_local_whisper()?;
                        config.bin = bin;
                        s.db.save_local_whisper(&config)?;
                        Ok(inspect_custom(&config))
                    })
                });
                let state = saved.await?;
                let _ = this.update(cx, |v, cx| v.local_whisper_loaded(state, cx));
                Ok(())
            }
            .await;
            if let Err(e) = outcome {
                let _ = this.update(cx, |v, cx| {
                    v.local_error = Some(e.to_string());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn local_whisper_loaded(&mut self, state: LocalWhisperState, cx: &mut Context<Self>) {
        self.local_whisper = Some(state);
        self.refresh_voices(false, cx);
        cx.notify();
    }

    fn run_local_whisper(
        &mut self,
        work: impl FnOnce(&Services) -> anyhow::Result<LocalWhisperState> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.local_error = None;
        let task = Services::query(cx, move |s| work(s));
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |v, cx| match res {
                Ok(state) => v.local_whisper_loaded(state, cx),
                Err(e) => {
                    v.local_error = Some(e.to_string());
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

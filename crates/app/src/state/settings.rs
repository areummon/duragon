//! Saved settings with optimistic updates, a serial save lane, and consent gating
//! (design 3.3, spec 5.3, `src/lib/state/settings.svelte.ts`).
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use duragon_core::consent::Asks;
use duragon_core::credentials::{self, SaveError};
use duragon_core::model::{
    ProviderCredentialStatus, SearchEngine, SearchStatus, Settings, DEFAULT_PROVIDER_ID,
};
use gpui_kit::{App, Context, PromptLevel, Task};

use super::Models;
use crate::services::Services;
use crate::theme;

/// State of a local model server (Ollama, llama.cpp, vLLM).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerState {
    Checking,
    Running(Vec<String>),
    Stopped(String),
}

/// Async consent hook called when `plan_save` produces non-empty `Asks`.
/// Production prompts the user with a native window dialog; tests inject allow/refuse.
pub type ConsentPrompt = Arc<dyn Fn(&Asks, &mut App) -> Task<bool> + Send + Sync>;

/// A credential change that rides the settings save lane.
pub enum KeyOp {
    SetProvider { id: String, key: String },
    DeleteProvider { id: String },
    SetSearch { engine: SearchEngine, key: String },
    DeleteSearch { engine: SearchEngine },
}

impl KeyOp {
    fn provider_id(&self) -> Option<&str> {
        match self {
            Self::SetProvider { id, .. } | Self::DeleteProvider { id } => Some(id),
            _ => None,
        }
    }
}

/// Called once with the outcome of a [`KeyOp`]; the error is the core's reason.
pub type KeyDone = Box<dyn FnOnce(Result<(), String>, &mut App)>;

/// Called once the save that carried an edit has settled; the error is the core's reason it was not stored.
pub type SaveDone = Box<dyn FnOnce(Result<(), String>, &mut App)>;

/// What waits for the lane, in the order it was asked. Saves queued back to back coalesce into one.
enum Job {
    Save(Box<PendingSave>),
    Key(KeyOp, KeyDone),
    Probe(Option<String>),
}

struct PendingSave {
    done: Vec<SaveDone>,
    seq: u64,
    snapshot: Settings,
    providers_changed: bool,
    search_changed: bool,
    about_edits: usize,
}

#[derive(Default)]
pub struct SettingsStore {
    value: Settings,
    credential_statuses: Vec<ProviderCredentialStatus>,
    credential_error: Option<String>,
    search_status: Option<SearchStatus>,
    search_error: Option<String>,
    servers: HashMap<String, ServerState>,
    server_checks: HashMap<String, u64>,
    edit_seq: u64,
    in_flight: bool,
    lane: VecDeque<Job>,
    about_edits_in_flight: usize,
    consent_prompt: Option<ConsentPrompt>,
    key_running: bool,
}

impl SettingsStore {
    pub fn value(&self) -> &Settings {
        &self.value
    }

    pub fn credential_statuses(&self) -> &[ProviderCredentialStatus] {
        &self.credential_statuses
    }

    pub fn credential_error(&self) -> Option<&str> {
        self.credential_error.as_deref()
    }

    pub fn search_status(&self) -> Option<&SearchStatus> {
        self.search_status.as_ref()
    }

    pub fn search_error(&self) -> Option<&str> {
        self.search_error.as_deref()
    }

    pub fn servers(&self) -> &HashMap<String, ServerState> {
        &self.servers
    }

    pub fn save_in_flight(&self) -> bool {
        self.in_flight
    }

    pub fn about_edits_in_flight(&self) -> usize {
        self.about_edits_in_flight
    }

    /// Installs a consent prompt hook (used by tests to simulate Allow / Don't allow).
    pub fn set_consent_prompt(&mut self, prompt: ConsentPrompt) {
        self.consent_prompt = Some(prompt);
    }

    pub(super) fn load(&mut self, value: Settings, cx: &mut Context<Self>) {
        self.value = value;
        self.changed(cx);
        self.refresh_credentials(cx);
        self.refresh_search_status(cx);
    }

    /// Applies `patch` optimistically and queues a serialized consent-checked save.
    /// While one save is in flight, later edits coalesce so only the latest snapshot is saved next.
    pub fn update(&mut self, patch: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        self.update_then(patch, None, cx);
    }

    /// [`Self::update`] that also reports whether the change was stored, and why not.
    pub fn update_then(&mut self, patch: impl FnOnce(&mut Settings), done: Option<SaveDone>, cx: &mut Context<Self>) {
        let prev_providers = self.value.providers.clone();
        let prev_search = self.value.web_search_engine;
        let prev_about = self.value.about_you.clone();

        patch(&mut self.value);
        self.changed(cx);

        self.edit_seq = self.edit_seq.wrapping_add(1);
        let providers_changed = self.value.providers != prev_providers;
        let search_changed = self.value.web_search_engine != prev_search;
        let about_changed = self.value.about_you != prev_about;
        if about_changed {
            self.about_edits_in_flight += 1;
        }

        let prev = match self.lane.back() {
            Some(Job::Save(_)) => match self.lane.pop_back() {
                Some(Job::Save(prev)) => Some(*prev),
                _ => None,
            },
            _ => None,
        };
        let next = match prev {
            Some(mut prev) => PendingSave {
                done: {
                    prev.done.extend(done);
                    prev.done
                },
                seq: self.edit_seq,
                snapshot: self.value.clone(),
                providers_changed: prev.providers_changed || providers_changed,
                search_changed: prev.search_changed || search_changed,
                about_edits: prev.about_edits + usize::from(about_changed),
            },
            None => PendingSave {
                done: done.into_iter().collect(),
                seq: self.edit_seq,
                snapshot: self.value.clone(),
                providers_changed,
                search_changed,
                about_edits: usize::from(about_changed),
            },
        };
        self.lane.push_back(Job::Save(Box::new(next)));

        self.pump(cx);
    }

    fn drain_save_lane(&mut self, mut job: PendingSave, cx: &mut Context<Self>) {
        self.in_flight = true;

        cx.spawn(async move |this, cx| {
            let snap = job.snapshot.clone();
            let plan_task = cx.update(|cx| Services::query(cx, move |s| credentials::plan_save(&s.db, snap)));
            let plan_res = plan_task.await;

            let outcome: Result<(), SaveError> = match plan_res {
                Err(e) => Err(SaveError::Failed(anyhow::anyhow!("{e}"))),
                Ok(plan) => {
                    let allowed = if plan.asks().is_empty() {
                        true
                    } else {
                        let ask_task = cx.update(|cx| {
                            let hook = this.read_with(cx, |s, _| s.consent_prompt.clone()).ok().flatten();
                            match hook {
                                Some(f) => f(plan.asks(), cx),
                                None => default_consent_prompt(plan.asks(), cx),
                            }
                        });
                        ask_task.await
                    };
                    let commit_task = cx.update(|cx| {
                        Services::query(cx, move |s| Ok(plan.commit(&s.db, &s.credentials, allowed)))
                    });
                    match commit_task.await {
                        Ok(inner) => inner,
                        Err(e) => Err(SaveError::Failed(anyhow::anyhow!("{e}"))),
                    }
                }
            };

            let result = match &outcome {
                Ok(()) => Ok(()),
                Err(e) => Err(clean_reason(&e.to_string())),
            };
            match outcome {
                Ok(()) => {
                    let _ = this.update(cx, |store, cx| {
                        if job.about_edits > 0 {
                            store.about_edits_in_flight = store.about_edits_in_flight.saturating_sub(job.about_edits);
                        }
                        if job.providers_changed {
                            store.refresh_credentials(cx);
                            store.check_servers(None, cx);
                        }
                        if job.search_changed {
                            store.refresh_search_status(cx);
                        }
                    });
                }
                Err(err) => {
                    let toast_msg = match err {
                        SaveError::NotAllowed => "That wasn’t allowed, so it wasn’t saved.",
                        SaveError::Changed | SaveError::Failed(_) => "That change couldn’t be saved.",
                    };
                    let reload_task = cx.update(|cx| Services::query(cx, |s| s.db.get_settings()));
                    let reloaded = reload_task.await.ok();
                    let _ = this.update(cx, |store, cx| {
                        if job.about_edits > 0 {
                            store.about_edits_in_flight = store.about_edits_in_flight.saturating_sub(job.about_edits);
                        }
                        // Only revert & toast when no newer edit has superseded this one.
                        if store.edit_seq == job.seq {
                            if let Some(stored) = reloaded {
                                store.value = stored;
                                store.changed(cx);
                            }
                            Models::cloned(cx).toasts.update(cx, |t, cx| t.show(toast_msg, None, cx));
                        }
                    });
                }
            }

            let done = std::mem::take(&mut job.done);
            cx.update(|cx| {
                for d in done {
                    d(result.clone(), cx);
                }
            });

            let _ = this.update(cx, |store, cx| {
                store.in_flight = false;
                store.pump(cx);
            });
        })
        .detach();
    }

    pub fn about_updated(&mut self, about: String, cx: &mut Context<Self>) {
        if self.about_edits_in_flight > 0 {
            return;
        }
        self.value.about_you = about;
        cx.notify();
    }

    pub fn refresh_credentials(&mut self, cx: &mut Context<Self>) {
        let providers = self.value.resolved_providers();
        let task = Services::query(cx, move |s| Ok(s.credentials.statuses(&providers)));
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |store, cx| {
                match res {
                    Ok(statuses) => {
                        let err = statuses.iter().find_map(|c| c.error.clone()).map(|e| clean_reason(&e));
                        store.credential_statuses = statuses;
                        store.credential_error = err;
                    }
                    Err(e) => {
                        store.credential_error = Some(clean_reason(&e.to_string()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_search_status(&mut self, cx: &mut Context<Self>) {
        let task = Services::query(cx, |s| credentials::search_status(&s.db, &s.credentials));
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |store, cx| {
                match res {
                    Ok(status) => {
                        let err = status.engines.iter().find_map(|e| e.error.clone()).map(|e| clean_reason(&e));
                        store.search_status = Some(status);
                        store.search_error = err;
                    }
                    Err(e) => {
                        store.search_error = Some(clean_reason(&e.to_string()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Runs one key change on the same serial lane as settings saves, so a key and a save never interleave.
    /// `done` hears the outcome with the core's reason on failure.
    pub fn run_key_op(&mut self, op: KeyOp, done: KeyDone, cx: &mut Context<Self>) {
        self.lane.push_back(Job::Key(op, done));
        self.pump(cx);
    }

    fn lane_free(&self) -> bool {
        !self.in_flight && !self.key_running
    }

    /// Probes local servers once every save and key change asked before it has landed, so the probe sees the
    /// stored address (`checkServers` awaits `last`).
    pub fn check_servers(&mut self, only: Option<String>, cx: &mut Context<Self>) {
        if self.lane_free() && self.lane.is_empty() {
            self.probe_servers(only, cx);
        } else {
            self.lane.push_back(Job::Probe(only));
            self.pump(cx);
        }
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        if !self.lane_free() {
            return;
        }
        let Some(job) = self.lane.pop_front() else {
            return;
        };
        let (op, done) = match job {
            Job::Save(save) => return self.drain_save_lane(*save, cx),
            Job::Probe(only) => {
                self.probe_servers(only, cx);
                return self.pump(cx);
            }
            Job::Key(op, done) => (op, done),
        };
        self.key_running = true;
        let provider = op.provider_id().map(String::from);
        let task = Services::query(cx, move |s| match op {
            KeyOp::SetProvider { id, key } => credentials::set_provider_key(&s.db, &s.credentials, &id, &key).map(|_| None),
            KeyOp::DeleteProvider { id } => credentials::delete_provider_key(&s.db, &s.credentials, &id).map(|_| None),
            KeyOp::SetSearch { engine, key } => {
                credentials::set_search_key(&s.db, &s.credentials, engine, &key).map(Some)
            }
            KeyOp::DeleteSearch { engine } => credentials::delete_search_key(&s.db, &s.credentials, engine).map(Some),
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let outcome = this
                .update(cx, |store, cx| {
                    store.key_running = false;
                    let outcome = match res {
                        Ok(search) => {
                            if let Some(status) = search {
                                let err = status.engines.iter().find_map(|e| e.error.clone()).map(|e| clean_reason(&e));
                                store.search_status = Some(status);
                                store.search_error = err;
                                cx.notify();
                            } else {
                                store.refresh_credentials(cx);
                                store.check_servers(provider, cx);
                            }
                            Ok(())
                        }
                        Err(e) => Err(clean_reason(&e.to_string())),
                    };
                    store.pump(cx);
                    outcome
                })
                .unwrap_or(Ok(()));
            cx.update(|cx| done(outcome, cx));
        })
        .detach();
    }

    /// Removes a custom provider, falling back any jobs that used it to the default provider.
    pub fn remove_provider(&mut self, id: String, done: Option<SaveDone>, cx: &mut Context<Self>) {
        self.update_then(
            move |s| {
                s.providers.retain(|p| p.id != id);
                if s.read_provider == id {
                    s.read_provider = DEFAULT_PROVIDER_ID.into();
                    s.read_model = "sonnet".into();
                }
                if s.chat_provider == id {
                    s.chat_provider = DEFAULT_PROVIDER_ID.into();
                    s.chat_model = "sonnet".into();
                }
                if s.draw_provider == id {
                    s.draw_provider = DEFAULT_PROVIDER_ID.into();
                    s.draw_model = "opus".into();
                }
            },
            done,
            cx,
        );
    }

    /// Probes local model servers for available models. Latest check per server wins.
    fn probe_servers(&mut self, only: Option<String>, cx: &mut Context<Self>) {
        let targets: Vec<String> = self
            .value
            .resolved_providers()
            .into_iter()
            .filter(|p| p.kind.is_local_server() && only.as_deref().is_none_or(|o| o == p.id))
            .map(|p| p.id)
            .collect();
        for id in targets {
            let seq = {
                let entry = self.server_checks.entry(id.clone()).or_insert(0);
                *entry = entry.wrapping_add(1);
                *entry
            };
            self.servers.entry(id.clone()).or_insert(ServerState::Checking);
            let pid = id.clone();
            let task = Services::run_async(cx, move |s| {
                Box::pin(async move {
                    duragon_core::ai::local::local_models(&s.db, &s.credentials, &pid).await
                })
            });
            cx.spawn(async move |this, cx| {
                let res = task.await;
                let _ = this.update(cx, |store, cx| {
                    if store.server_checks.get(&id).copied() != Some(seq) {
                        return;
                    }
                    let state = match res {
                        Ok(mut models) => {
                            models.sort();
                            models.dedup();
                            ServerState::Running(models)
                        }
                        Err(e) => ServerState::Stopped(clean_reason(&e.to_string())),
                    };
                    store.servers.insert(id, state);
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn changed(&self, cx: &mut Context<Self>) {
        let s = &self.value;
        let inputs = (s.appearance, s.ink_colour, s.lettering, s.text_size);
        cx.defer(move |cx| {
            theme::update_inputs(cx, |i| {
                (i.appearance, i.ink, i.lettering, i.text_size) = inputs;
            })
        });
        cx.notify();
    }
}

fn clean_reason(raw: &str) -> String {
    raw.trim().trim_end_matches('.').to_string()
}

/// Title and body of the consent dialog, worded as master's `allowed` in `src-tauri/src/commands.rs`.
pub fn consent_text(asks: &Asks) -> (&'static str, String) {
    let mut message = String::new();
    if !asks.programs.is_empty() {
        message.push_str(&format!(
            "Duragon will run this on your computer when a job uses it:\n\n{}\n\n",
            asks.programs.join("\n")
        ));
    }
    if !asks.addresses.is_empty() {
        message.push_str(&format!(
            "Duragon will send what it reads, and the provider’s key, here:\n\n{}\n\n",
            asks.addresses.join("\n\n")
        ));
    }
    message.push_str("Allow it only if you just set it up yourself.");
    let title = if asks.programs.is_empty() { "Use this address?" } else { "Run this command?" };
    (title, message)
}

fn default_consent_prompt(asks: &Asks, cx: &mut App) -> Task<bool> {
    let (title, detail) = consent_text(asks);
    let Some(win) = cx.active_window() else {
        return Task::ready(false);
    };
    let rx = win
        .update(cx, |_, window, cx| {
            window.prompt(
                PromptLevel::Warning,
                title,
                Some(&detail),
                &["Allow", "Don’t allow"],
                cx,
            )
        })
        .ok();
    let Some(rx) = rx else {
        return Task::ready(false);
    };
    cx.spawn(async move |_| matches!(rx.await, Ok(0)))
}

/// Asks the writer (or the test hook) whether `asks` may go ahead.
pub fn ask_consent(asks: &Asks, cx: &mut App) -> Task<bool> {
    let hook = Models::get(cx).settings.read(cx).consent_prompt.clone();
    match hook {
        Some(f) => f(asks, cx),
        None => default_consent_prompt(asks, cx),
    }
}

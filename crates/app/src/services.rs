//! The core, as the views reach it. Blocking work goes through `Services::query` on gpui's background executor.
//! Core tasks that are tokio futures run on the runtime `Services` carries.
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use duragon_core::ai::notes_mcp::NotesSearch;
use duragon_core::ai::{self, Ai};
use duragon_core::credentials::CredentialsStore;
use duragon_core::db::Db;
use duragon_core::events::Events;
use duragon_core::model::AiTask;
use duragon_core::trash::{OsTrash, Trash};
use duragon_core::voice::VoiceClient;
use gpui_kit::{App, AppContext, Global, Task};

use crate::dirs::DataDirs;

/// Sentinel `ai.bin` path set by the headless test harness so non-AI UI tests never spawn the real
/// `claude` CLI or race background tokio AI tasks with `HeadlessAppContext` teardown.
pub const DISABLED_AI_BIN: &str = "/dev/null/duragon-ai-disabled";

/// Fire-and-forget AI work. Results arrive as `CoreEvent`s.
#[derive(Clone, Debug)]
pub enum AiJob {
    Read { note_id: String, target: String, nth: usize },
    Answer { note_id: String, target: String, nth: usize },
    Reply { thread_id: String, text: String },
    Ask { note_id: String, target: String, question: Option<String>, nth: usize },
    Visualize { note_id: String, target: String },
    CancelRead { note_id: String },
}

#[derive(Clone)]
pub struct Services {
    pub db: Db,
    pub trash: Trash,
    pub ai: Ai,
    pub credentials: CredentialsStore,
    pub voice: VoiceClient,
    pub dirs: DataDirs,
    rt: tokio::runtime::Handle,
}

impl Global for Services {}

/// What a failed core call says, in the text toasts show.
#[derive(Debug)]
pub struct Failure(anyhow::Error);

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:#}", self.0)
    }
}

impl std::error::Error for Failure {}

impl From<anyhow::Error> for Failure {
    fn from(e: anyhow::Error) -> Self {
        Self(e)
    }
}

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

impl Services {
    /// Opens the notebook in `dirs`. `rt` runs the core's async work (AI tasks, model downloads).
    pub fn open(dirs: &DataDirs, events: Arc<dyn Events>, rt: tokio::runtime::Handle) -> anyhow::Result<Self> {
        let db = Db::open(&dirs.db())?;
        let credentials = CredentialsStore::new(dirs.credentials());
        let mut ai = Ai::new(db.clone(), events.clone());
        ai.credentials = Some(credentials.clone());
        ai.root = dirs.root().to_path_buf();
        match std::env::current_exe() {
            Ok(exe) => ai.notes_search = Some(NotesSearch { exe, db: dirs.db() }),
            Err(e) => eprintln!("duragon: notes search unavailable: {e}"),
        }
        let voice = VoiceClient::new(dirs.models(), events);
        let trash = Trash::new(db.clone(), dirs.trash(), Arc::new(OsTrash));
        Ok(Self { db, trash, ai, credentials, voice, dirs: dirs.clone(), rt })
    }

    /// Blocking core work on the background executor. The one way views reach the database, trash, credentials and export.
    pub fn query<T: Send + 'static>(
        cx: &App,
        f: impl FnOnce(&Services) -> anyhow::Result<T> + Send + 'static,
    ) -> Task<Result<T, Failure>> {
        let services = cx.global::<Services>().clone();
        cx.background_spawn(async move { f(&services).map_err(Failure::from) })
    }

    /// Async core work on the tokio runtime, awaited from gpui.
    pub fn run_async<T: Send + 'static>(
        cx: &App,
        f: impl FnOnce(Services) -> BoxFuture<anyhow::Result<T>>,
    ) -> Task<Result<T, Failure>> {
        let services = cx.global::<Services>().clone();
        let joined = services.rt.spawn(f(services.clone()));
        cx.background_spawn(async move {
            match joined.await {
                Ok(done) => done.map_err(Failure::from),
                Err(e) => Err(Failure(anyhow::anyhow!("the task stopped: {e}"))),
            }
        })
    }

    /// Fire-and-forget AI work. `CancelRead` runs synchronously; all other jobs spawn on the tokio runtime.
    pub fn start_ai(cx: &App, job: AiJob) {
        if let AiJob::CancelRead { note_id } = job {
            ai::cancel(&note_id, AiTask::Read);
            return;
        }
        let services = cx.global::<Services>().clone();
        if services.ai.bin.as_deref() == Some(std::path::Path::new(DISABLED_AI_BIN)) {
            return;
        }
        services.rt.spawn(async move {
            let (note_id, task, res) = match job {
                AiJob::Read { note_id, target, nth } => {
                    let r = services.ai.read(&note_id, &target, nth).await;
                    (Some(note_id), AiTask::Read, r)
                }
                AiJob::Answer { note_id, target, nth } => {
                    let r = services.ai.answer(&note_id, &target, nth).await;
                    (Some(note_id), AiTask::Answer, r)
                }
                AiJob::Reply { thread_id, text } => {
                    let nid = services.db.get_thread(&thread_id).ok().map(|t| t.note_id);
                    let r = services.ai.reply(&thread_id, &text).await;
                    (nid, AiTask::Reply, r)
                }
                AiJob::Ask { note_id, target, question, nth } => {
                    let r = services.ai.ask_selection(&note_id, &target, question.as_deref(), nth).await;
                    (Some(note_id), AiTask::Ask, r)
                }
                AiJob::Visualize { note_id, target } => {
                    let r = services.ai.visualize(&note_id, &target).await;
                    (Some(note_id), AiTask::Visualize, r)
                }
                AiJob::CancelRead { .. } => (None, AiTask::Read, Ok(())),
            };
            if let Err(e) = res {
                let message = format!("{e:#}");
                eprintln!("duragon: ai task error ({}): {message}", task.as_str());
                if let Some(note_id) = note_id {
                    services.ai.events.emit(duragon_core::events::CoreEvent::AiError {
                        note_id,
                        task,
                        message,
                    });
                }
            }
        });
    }
}

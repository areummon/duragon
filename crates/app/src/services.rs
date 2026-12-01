//! The core, as the views reach it. Blocking work goes through `Services::query` on gpui's background executor.
//! Core tasks that are tokio futures run on the runtime `Services` carries.
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use duragon_core::ai::notes_mcp::NotesSearch;
use duragon_core::ai::Ai;
use duragon_core::credentials::CredentialsStore;
use duragon_core::db::Db;
use duragon_core::events::Events;
use duragon_core::trash::{OsTrash, Trash};
use duragon_core::voice::VoiceClient;
use gpui_kit::{App, AppContext, Global, Task};

use crate::dirs::DataDirs;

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
}

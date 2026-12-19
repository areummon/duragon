//! Spawns the `claude` CLI and returns its `structured_output`.
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::sync::Notify;

use super::acp::run_acp;
use super::codex::run_codex;
use super::http::{run_anthropic, run_gemini, run_openai};
use super::local::run_local_with_window;
use super::notes_mcp::{McpLaunch, NotesSearch};
use super::quiet::cli_command;
use super::search::SearchClient;
use super::veil::Veil;
use super::vision::{self, PreparedImage};
use crate::db::Db;
use crate::private::WorkDir;
use crate::model::{AiTask, ProviderConfig, ProviderKind, ThinkingLevel};

#[derive(Debug)]
pub enum AiError {
    Cancelled,
    Failed(String),
}

impl fmt::Display for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AiError::Cancelled => write!(f, "cancelled"),
            AiError::Failed(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for AiError {}

fn fail<T>(msg: impl Into<String>) -> Result<T, AiError> {
    Err(AiError::Failed(msg.into()))
}

/// Identifies an in-flight call so it can be cancelled.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CancelKey {
    pub note_id: String,
    pub task: AiTask,
}

/// How a call may access the web.
#[derive(Clone, Default)]
pub enum WebAccess {
    #[default]
    Off,
    /// Use the provider's own built-in web search/fetch capability.
    Builtin,
    /// Use Duragon's configured custom search provider (native tools on HTTP/local, MCP on CLI runners).
    Custom(SearchClient),
}

impl WebAccess {
    pub fn is_on(&self) -> bool {
        !matches!(self, WebAccess::Off)
    }

    pub fn is_builtin(&self) -> bool {
        matches!(self, WebAccess::Builtin)
    }

    pub fn custom(&self) -> Option<&SearchClient> {
        match self {
            WebAccess::Custom(client) => Some(client),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ClaudeRequest {
    pub model: String,
    pub system_prompt: String,
    pub schema: Value,
    pub payload: String,
    /// Enables Claude CLI's built-in `WebSearch,WebFetch` tools (ignored when `mcp` serves web tools).
    pub web: bool,
    pub timeout: Duration,
    pub cancel: Option<CancelKey>,
    /// Overrides `DURAGON_CLAUDE_BIN` / `claude`.
    pub bin: Option<PathBuf>,
    /// Optional MCP server launch for notes and/or custom web tools.
    pub mcp: Option<McpLaunch>,
    /// The note's pictures. With any, the call is made over stream-json, the only way the CLI takes an image.
    pub images: Vec<PreparedImage>,
}

/// Unified request dispatched across Claude CLI, ACP (`agy acp`), Codex CLI, and HTTP APIs.
#[derive(Clone)]
pub struct AiRequest {
    pub provider: ProviderConfig,
    pub model: String,
    pub thinking: ThinkingLevel,
    pub api_key: Option<String>,
    pub system_prompt: String,
    pub schema: Value,
    pub payload: String,
    pub web: WebAccess,
    pub timeout: Duration,
    pub cancel: Option<CancelKey>,
    /// Overrides `DURAGON_CLAUDE_BIN` / provider command (tests).
    pub bin: Option<PathBuf>,
    /// When `Some(open_note_id)`, notes search is enabled and excludes `open_note_id`.
    pub notes_exclude: Option<String>,
    /// App binary + db path for spawning `--notes-mcp` from CLI runners.
    pub mcp_server: Option<NotesSearch>,
    /// Database handle for in-process notes search in HTTP/local providers.
    pub db: Option<Db>,
    /// The note's pictures, for a model that can see them. Empty unless the writer turned images on.
    pub images: Vec<PreparedImage>,
}

impl AiRequest {
    pub(super) fn has_in_process_notes(&self) -> bool {
        self.notes_exclude.is_some() && self.db.is_some()
    }

    pub(super) fn mcp_launch(&self) -> Option<McpLaunch> {
        let web = self.web.custom().is_some();
        if self.notes_exclude.is_none() && !web {
            return None;
        }
        let server = self.mcp_server.clone()?;
        Some(McpLaunch {
            server,
            notes_exclude: self.notes_exclude.clone(),
            web,
        })
    }
}

static REGISTRY: LazyLock<Mutex<HashMap<CancelKey, Arc<Notify>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Kills the note's in-flight call for `task`, if any.
pub fn cancel(note_id: &str, task: AiTask) {
    let key = CancelKey { note_id: note_id.to_string(), task };
    let token = REGISTRY.lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned();
    if let Some(t) = token {
        t.notify_one();
    }
}

struct Registration {
    key: CancelKey,
    token: Arc<Notify>,
}

impl Registration {
    fn new(key: CancelKey) -> Self {
        let token = Arc::new(Notify::new());
        REGISTRY
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone(), token.clone());
        Self { key, token }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        let mut reg = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        if reg.get(&self.key).is_some_and(|t| Arc::ptr_eq(t, &self.token)) {
            reg.remove(&self.key);
        }
    }
}

fn args(
    req: &ClaudeRequest,
    thinking: ThinkingLevel,
    web_env_override: Option<&Option<(&'static str, String)>>,
) -> Vec<String> {
    let use_builtin_web = req.web && !req.mcp.as_ref().is_some_and(|m| m.web);
    let tools = if use_builtin_web { "WebSearch,WebFetch" } else { "" };
    let mut a: Vec<String> = [
        "-p",
        "--model",
        &req.model,
        "--output-format",
        "json",
        "--json-schema",
        &req.schema.to_string(),
        "--system-prompt",
        &req.system_prompt,
        "--tools",
        tools,
        "--setting-sources",
        "",
        "--strict-mcp-config",
        "--no-session-persistence",
        "--disable-slash-commands",
    ]
    .map(String::from)
    .into();
    if !req.images.is_empty() {
        let at = a.iter().position(|x| x == "--output-format").unwrap_or(0);
        a.splice(at..at + 2, ["--input-format", "stream-json", "--output-format", "stream-json", "--verbose"].map(String::from));
    }
    if thinking != ThinkingLevel::Default {
        a.push("--effort".into());
        a.push(thinking.as_str().into());
    }
    let mut allowed: Vec<&str> = Vec::new();
    if use_builtin_web {
        allowed.extend(["WebSearch", "WebFetch"]);
    }
    if let Some(mcp) = &req.mcp {
        a.push("--mcp-config".into());
        let cfg = match web_env_override {
            Some(env) => mcp.claude_mcp_config_with_env(env.clone()),
            None => mcp.claude_mcp_config(),
        };
        a.push(cfg);
        allowed.extend(mcp.allowed_tools());
    }
    // Print mode has no one to ask, so a tool that is not pre-approved is denied.
    if !allowed.is_empty() {
        a.push("--allowedTools".into());
        a.push(allowed.join(","));
    }
    a
}

/// Retries while the binary is briefly busy (it was just written or is being replaced by an update).
async fn spawn(
    bin: &Path,
    cwd: &Path,
    req: &ClaudeRequest,
    thinking: ThinkingLevel,
    web_env_override: Option<&Option<(&'static str, String)>>,
) -> Result<tokio::process::Child, AiError> {
    let mut attempts = 0;
    let cli_args = args(req, thinking, web_env_override);
    loop {
        let spawned = cli_command(bin, ProviderKind::ClaudeCli, cwd, &cli_args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        match spawned {
            Ok(child) => return Ok(child),
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && attempts < 20 => {
                attempts += 1;
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Err(e) => return fail(format!("could not start {}: {e}", bin.display())),
        }
    }
}

/// The one user turn Claude reads over stream-json: the text, then each picture. The CLI waits for stdin to close.
fn stream_json_turn(payload: &str, images: &[PreparedImage]) -> String {
    let mut content = vec![json!({ "type": "text", "text": vision::text_with_intro(payload, images) })];
    for image in images {
        content.push(json!({ "type": "image", "source": { "type": "base64", "media_type": image.mime, "data": vision::b64(image) } }));
    }
    let mut line = json!({ "type": "user", "message": { "role": "user", "content": content } }).to_string();
    line.push('\n');
    line
}

/// The last `result` event of a stream-json run. Other events, and lines that are not JSON, are skipped.
fn last_result(stdout: &str) -> Option<Value> {
    stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
        .filter(|v| v.get("type").and_then(Value::as_str) == Some("result"))
        .last()
}

fn tail(s: &str, n: usize) -> String {
    let t = s.trim();
    let start = t.char_indices().rev().nth(n).map(|(i, _)| i).unwrap_or(0);
    t[start..].to_string()
}

pub async fn run_claude(req: ClaudeRequest) -> Result<Value, AiError> {
    run_claude_with_thinking(req, ThinkingLevel::Default, None).await
}

async fn run_claude_with_thinking(
    req: ClaudeRequest,
    thinking: ThinkingLevel,
    web_env_override: Option<Option<(&'static str, String)>>,
) -> Result<Value, AiError> {
    let bin = req
        .bin
        .clone()
        .or_else(|| std::env::var_os("DURAGON_CLAUDE_BIN").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("claude"));
    // A path is from where Duragon runs, and Claude runs elsewhere.
    let bin = if bin.components().count() > 1 { std::path::absolute(&bin).unwrap_or(bin) } else { bin };
    let registration = req.cancel.clone().map(Registration::new);
    // Claude is told the folder it runs in, and the writer's own would name them.
    let cwd = WorkDir::new().map_err(|e| AiError::Failed(format!("could not make a folder for Claude: {e}")))?;

    let mut child = spawn(&bin, cwd.path(), &req, thinking, web_env_override.as_ref()).await?;

    let timeout = req.timeout;
    if let Some(mut stdin) = child.stdin.take() {
        let payload = if req.images.is_empty() { req.payload } else { stream_json_turn(&req.payload, &req.images) };
        tokio::spawn(async move {
            let _ = stdin.write_all(payload.as_bytes()).await;
            let _ = stdin.shutdown().await;
        });
    }

    let wait = child.wait_with_output();
    let cancelled = async {
        match &registration {
            Some(r) => r.token.notified().await,
            None => std::future::pending().await,
        }
    };
    let output = tokio::select! {
        out = wait => out.map_err(|e| AiError::Failed(format!("claude failed: {e}")))?,
        _ = cancelled => return Err(AiError::Cancelled),
        _ = tokio::time::sleep(timeout) => {
            return fail(format!("claude timed out after {}s", timeout.as_secs()));
        }
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return fail(format!("claude exited with {}: {}", output.status, tail(&stderr, 400)));
    }
    let mut parsed: Value = if req.images.is_empty() {
        serde_json::from_str(stdout.trim())
            .map_err(|e| AiError::Failed(format!("claude returned invalid JSON ({e}): {}", tail(&stdout, 200))))?
    } else {
        last_result(&stdout)
            .ok_or_else(|| AiError::Failed(format!("claude returned no result. stderr: {}", tail(&stderr, 400))))?
    };
    if parsed.get("is_error").and_then(Value::as_bool) == Some(true) {
        let msg = parsed.get("result").and_then(Value::as_str).unwrap_or("unknown error");
        return fail(format!("claude reported an error: {msg} {}", tail(&stderr, 200)));
    }
    match parsed.as_object_mut().and_then(|o| o.remove("structured_output")) {
        Some(v) if !v.is_null() => Ok(v),
        _ => fail(format!("claude returned no structured_output. stderr: {}", tail(&stderr, 400))),
    }
}

/// Runs until it is done, or the note's call for the task is cancelled.
pub(super) async fn cancellable<T>(key: Option<CancelKey>, call: impl Future<Output = Result<T, AiError>>) -> Result<T, AiError> {
    let registration = key.map(Registration::new);
    let cancelled = async {
        match &registration {
            Some(r) => r.token.notified().await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        result = call => result,
        _ = cancelled => Err(AiError::Cancelled),
    }
}

/// Runs an AI request against whichever provider is configured, with shared cancellation & timeout handling.
/// Emails and keys in what is sent are masked, and whole again in the answer.
pub async fn run_ai(req: AiRequest) -> Result<Value, AiError> {
    run_ai_with_window(req, None).await
}

pub(super) async fn run_ai_with_window(mut req: AiRequest, local_window: Option<usize>) -> Result<Value, AiError> {
    let mut veil = Veil::new(
        [req.api_key.as_deref(), req.web.custom().map(SearchClient::api_key)]
            .into_iter()
            .flatten(),
    );
    req.system_prompt = veil.cover_owned(req.system_prompt);
    req.payload = veil.cover_owned(req.payload);
    for image in &mut req.images {
        image.label = veil.cover_owned(std::mem::take(&mut image.label));
    }
    req.system_prompt.push_str(veil.note());
    run_provider(req, local_window).await.map(|answer| veil.uncover(answer))
}

async fn run_provider(req: AiRequest, local_window: Option<usize>) -> Result<Value, AiError> {
    if req.provider.kind == ProviderKind::ClaudeCli {
        let bin = req
            .bin
            .clone()
            .or_else(|| std::env::var_os("DURAGON_CLAUDE_BIN").map(PathBuf::from))
            .or_else(|| req.provider.command.as_deref().filter(|s| !s.trim().is_empty()).map(PathBuf::from));
        let mcp = req.mcp_launch();
        let web_env = req.web.custom().and_then(|c| McpLaunch::web_env_for_engine(c.engine()));
        return run_claude_with_thinking(
            ClaudeRequest {
                model: req.model,
                system_prompt: req.system_prompt,
                schema: req.schema,
                payload: req.payload,
                web: req.web.is_builtin(),
                timeout: req.timeout,
                cancel: req.cancel,
                bin,
                mcp,
                images: req.images,
            },
            req.thinking,
            Some(web_env),
        )
        .await;
    }

    let timeout = req.timeout;
    let provider_name = req.provider.name.clone();

    let call = async {
        match req.provider.kind {
            ProviderKind::ClaudeCli => unreachable!(),
            ProviderKind::AgyAcp | ProviderKind::Acp => run_acp(&req).await,
            ProviderKind::CodexCli => run_codex(&req).await,
            ProviderKind::OpenAi => run_openai(&req).await,
            ProviderKind::Anthropic => run_anthropic(&req).await,
            ProviderKind::Gemini => run_gemini(&req).await,
            ProviderKind::Ollama | ProviderKind::Local => run_local_with_window(&req, local_window).await,
        }
    };

    let timed = async {
        match tokio::time::timeout(timeout, call).await {
            Ok(result) => result,
            Err(_) => fail(format!("{provider_name} timed out after {}s", timeout.as_secs())),
        }
    };
    cancellable(req.cancel.clone(), timed).await
}

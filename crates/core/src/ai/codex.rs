//! OpenAI Codex CLI runner (`codex exec`) for OpenAI ChatGPT OAuth subscriptions.
use serde_json::Value;
use std::io::Write;
use std::process::Stdio;
use tokio::io::AsyncWriteExt;

use super::quiet::{cli_command, CODEX_OFF};
use super::runner::{AiError, AiRequest};
use super::schema_util::{extract_json, strict_schema};
use super::vision;
use crate::model::ThinkingLevel;
use crate::private::{self, WorkDir};

/// What lets Codex read any file the writer can. One it doesn't know stops it, so a renamed one is never let through.
const FILE_READERS: [&str; 3] = ["shell_tool", "unified_exec", "view_image"];
const OTHER_TOOLS: [&str; 7] = ["multi_agent", "goals", "apps", "plugins", "browser_use", "computer_use", "image_generation"];

fn tail(s: &str, n: usize) -> String {
    let t = s.trim();
    let start = t.char_indices().rev().nth(n).map(|(i, _)| i).unwrap_or(0);
    t[start..].to_string()
}

pub async fn run_codex(req: &AiRequest) -> Result<Value, AiError> {
    let command = req
        .provider
        .command
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("codex");

    // A folder each, so the one Codex works in starts empty.
    let folder = || WorkDir::new().map_err(|e| AiError::Failed(format!("could not make a folder for {command}: {e}")));
    let (cwd, schema_dir) = (folder()?, folder()?);
    let schema_path = schema_dir.path().join("schema.json");
    let schema_json = serde_json::to_string_pretty(&strict_schema(&req.schema))
        .map_err(|e| AiError::Failed(format!("codex schema error: {e}")))?;
    let schema_error = |e| AiError::Failed(format!("could not write codex schema file: {e}"));
    let mut schema_file = private::options().create_new(true).open(&schema_path).map_err(schema_error)?;
    schema_file.write_all(schema_json.as_bytes()).map_err(schema_error)?;

    let mut args: Vec<String> = vec![
        "exec".into(),
        "--sandbox".into(),
        "read-only".into(),
        "--ephemeral".into(),
        "--skip-git-repo-check".into(),
        // Their own servers and settings, as Claude is run without its own.
        "--ignore-user-config".into(),
        "--output-schema".into(),
        schema_path.to_string_lossy().into_owned(),
    ];
    args.extend(FILE_READERS.iter().flat_map(|tool| ["--disable".into(), tool.to_string()]));
    args.extend(OTHER_TOOLS.iter().flat_map(|tool| ["-c".into(), format!("features.{tool}=false")]));
    args.extend(CODEX_OFF.iter().flat_map(|off| ["-c".into(), off.to_string()]));
    let model = req.model.trim();
    if !model.is_empty() && !model.eq_ignore_ascii_case("default") {
        args.push("-m".into());
        args.push(model.to_string());
    }
    if req.thinking != ThinkingLevel::Default {
        args.push("-c".into());
        args.push(format!("model_reasoning_effort={}", req.thinking.as_str()));
    }
    args.extend(req.provider.args.iter().cloned());
    // One argument: the flag takes a list, so a space before the paths would let it swallow the `-` that follows.
    if let Some(images) = image_files(req, cwd.path()).map_err(|e| AiError::Failed(format!("could not write the note's images for {command}: {e}")))? {
        args.push(format!("--image={images}"));
    }
    // Last, so the note's Web switch outranks the writer's own arguments.
    args.extend(["-c".into(), format!("web_search={}", if req.web.is_builtin() { "live" } else { "disabled" })]);
    args.push("-".into());

    let mut child = cli_command(command, req.provider.kind, cwd.path(), &args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| AiError::Failed(format!("could not start {command}: {e}")))?;

    let payload = if req.images.is_empty() { req.payload.clone() } else { vision::text_with_intro(&req.payload, &req.images) };
    let prompt = format!("{}\n\n---\n\n{payload}", req.system_prompt);
    if let Some(mut stdin) = child.stdin.take() {
        tokio::spawn(async move {
            let _ = stdin.write_all(prompt.as_bytes()).await;
            let _ = stdin.shutdown().await;
        });
    }

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| AiError::Failed(format!("codex failed: {e}")))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(AiError::Failed(format!(
            "codex exited with {}: {}",
            output.status,
            tail(&stderr, 400)
        )));
    }

    extract_json(&stdout).map_err(|e| {
        AiError::Failed(format!(
            "codex returned invalid JSON ({e}). stderr: {}",
            tail(&stderr, 300)
        ))
    })
}

/// Writes the note's pictures into `dir`, which goes with the call, and names them for `--image`.
fn image_files(req: &AiRequest, dir: &std::path::Path) -> std::io::Result<Option<String>> {
    let mut paths = Vec::new();
    for (i, image) in req.images.iter().enumerate() {
        let ext = if image.mime == "image/png" { "png" } else { "jpg" };
        let path = dir.join(format!("image-{}.{ext}", i + 1));
        private::options().create_new(true).open(&path)?.write_all(&image.bytes)?;
        paths.push(path.to_string_lossy().into_owned());
    }
    Ok((!paths.is_empty()).then(|| paths.join(",")))
}

#![cfg(unix)]
mod common;
use common::fixture;
use duragon_core::ai::vision::PreparedImage;
use duragon_core::ai::{run_ai, AiError, AiRequest, WebAccess};
use duragon_core::model::{ProviderConfig, ProviderKind, ThinkingLevel};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn request(dir: &Path) -> AiRequest {
    AiRequest {
        provider: ProviderConfig {
            id: "codex-cli".into(),
            name: "Codex".into(),
            kind: ProviderKind::CodexCli,
            base_url: None,
            command: Some(fixture("codex.sh").to_string_lossy().into()),
            args: vec!["--record".into(), dir.to_string_lossy().into()],
            env_var: None,
            models: vec![],
            builtin: false,
        },
        model: "default".into(),
        thinking: ThinkingLevel::Default,
        api_key: None,
        system_prompt: "SYS".into(),
        schema: json!({"type":"object","properties":{"said":{"type":"boolean"}}}),
        payload: "hello".into(),
        web: WebAccess::Off,
        timeout: Duration::from_secs(20),
        cancel: None,
        bin: None,
        notes_exclude: None,
        mcp_server: None,
        db: None,
        images: vec![],
    }
}

fn recorded(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap().trim().to_string()
}

#[tokio::test]
async fn codex_runs_read_only_outside_a_repository() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(run_ai(request(dir.path())).await.unwrap(), json!({"said": true}));
    let args = recorded(dir.path(), "args");
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(args[0], "exec");
    assert_eq!(args.last(), Some(&"-"));
    assert!(args.windows(2).any(|w| w == ["--sandbox", "read-only"]), "{args:?}");
    assert!(args.contains(&"--ephemeral"), "{args:?}");
    assert!(recorded(dir.path(), "stdin").ends_with("hello"));
}

#[tokio::test]
async fn each_call_works_in_its_own_empty_private_folder() {
    let mut seen: Vec<PathBuf> = vec![];
    for _ in 0..2 {
        let dir = tempfile::tempdir().unwrap();
        let _ = run_ai(request(dir.path())).await;
        let cwd = PathBuf::from(recorded(dir.path(), "cwd"));
        assert_eq!(recorded(dir.path(), "ls"), "");
        assert_eq!(recorded(dir.path(), "mode"), "700");
        assert!(!cwd.exists(), "{} was left", cwd.display());
        for above in cwd.ancestors().skip(1) {
            let mode = std::fs::metadata(above).unwrap().permissions().mode();
            assert_eq!(mode & 0o002, 0, "other accounts can plant files in {}", above.display());
        }
        seen.push(cwd);
    }
    assert_ne!(seen[0], seen[1]);
}

#[tokio::test]
async fn the_schema_file_is_the_owners_alone_and_removed() {
    let dir = tempfile::tempdir().unwrap();
    let _ = run_ai(request(dir.path())).await;
    assert_eq!(recorded(dir.path(), "schema-mode"), "600");
    let schema: Value = serde_json::from_str(&recorded(dir.path(), "schema")).unwrap();
    assert!(schema["properties"]["said"].is_object(), "{schema}");
    let args = recorded(dir.path(), "args");
    let path = args.lines().skip_while(|a| *a != "--output-schema").nth(1).unwrap();
    assert!(!Path::new(path).exists(), "{path} was left");
}

#[tokio::test]
async fn the_folder_is_removed_when_the_call_times_out() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("hang"), "").unwrap();
    let mut req = request(dir.path());
    req.timeout = Duration::from_secs(2);
    assert!(matches!(run_ai(req).await, Err(AiError::Failed(m)) if m.contains("timed out")));
    let cwd = PathBuf::from(recorded(dir.path(), "cwd"));
    assert_ne!(cwd, std::env::current_dir().unwrap());
    assert!(!cwd.exists(), "{} was left", cwd.display());
}

/// Codex searches a cached web unless it is told not to.
#[tokio::test]
async fn codex_searches_only_when_the_note_allows_the_web() {
    use duragon_core::ai::search::SearchClient;
    use duragon_core::model::SearchEngine;
    for (web, mode) in [
        (WebAccess::Off, "web_search=disabled"),
        (WebAccess::Builtin, "web_search=live"),
        (WebAccess::Custom(SearchClient::new(SearchEngine::Tavily, "tvly-12345678901234567890".into())), "web_search=disabled"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut req = request(dir.path());
        req.web = web;
        run_ai(req).await.unwrap();
        let args = recorded(dir.path(), "args");
        assert_eq!(args.lines().filter(|a| a.starts_with("web_search")).collect::<Vec<_>>(), [mode]);
    }
}

/// Its sandbox stops writing, and a note can talk it into reading.
#[tokio::test]
async fn codex_is_given_nothing_that_reads_files_and_no_servers_of_the_writers() {
    let dir = tempfile::tempdir().unwrap();
    run_ai(request(dir.path())).await.unwrap();
    let args = recorded(dir.path(), "args");
    let args: Vec<&str> = args.lines().collect();
    assert!(args.contains(&"--ignore-user-config"), "{args:?}");
    for tool in ["shell_tool", "unified_exec", "view_image"] {
        assert!(args.windows(2).any(|w| w == ["--disable", tool]), "{tool}: {args:?}");
    }
}

fn picture(label: &str, mime: &'static str, bytes: &[u8]) -> PreparedImage {
    PreparedImage { bytes: bytes.to_vec(), mime, label: label.into() }
}

#[tokio::test]
async fn codex_gets_the_pictures_as_one_image_argument_and_files_that_go_with_the_call() {
    let dir = tempfile::tempdir().unwrap();
    let mut req = request(dir.path());
    req.images = vec![
        picture("Image 1, shown as [image: cat]", "image/jpeg", b"JPEG-BYTES"),
        picture("Image 2, shown as [image: chart]", "image/png", b"PNG-BYTES"),
    ];
    run_ai(req).await.unwrap();
    let args = recorded(dir.path(), "args");
    let args: Vec<&str> = args.lines().collect();
    let flags: Vec<&&str> = args.iter().filter(|a| a.starts_with("--image")).collect();
    assert_eq!(flags.len(), 1, "{args:?}");
    assert_eq!(args.last(), Some(&"-"), "{args:?}");
    let named = flags[0].strip_prefix("--image=").expect("the paths follow an equals sign");
    let paths: Vec<&str> = named.split(',').collect();
    assert_eq!(paths.len(), 2);
    let cwd = PathBuf::from(recorded(dir.path(), "cwd"));
    assert!(paths.iter().all(|p| Path::new(p).starts_with(&cwd)), "{paths:?} in {cwd:?}");
    assert!(paths[0].ends_with(".jpg") && paths[1].ends_with(".png"), "{paths:?}");
    assert_eq!(std::fs::read(dir.path().join("got-image-1.jpg")).unwrap(), b"JPEG-BYTES");
    assert_eq!(std::fs::read(dir.path().join("got-image-2.png")).unwrap(), b"PNG-BYTES");
    let stdin = recorded(dir.path(), "stdin");
    assert!(stdin.contains("Image 1, shown as [image: cat]") && stdin.contains("Image 2, shown as [image: chart]"), "{stdin}");
    assert!(stdin.ends_with("hello"));
    for p in paths {
        assert!(!Path::new(p).exists(), "{p} was left");
    }
}

#[tokio::test]
async fn codex_without_pictures_gets_no_image_argument_and_the_plain_prompt() {
    let dir = tempfile::tempdir().unwrap();
    run_ai(request(dir.path())).await.unwrap();
    assert!(!recorded(dir.path(), "args").contains("--image"));
    assert_eq!(recorded(dir.path(), "stdin"), "SYS\n\n---\n\nhello");
}

#[tokio::test]
async fn a_picture_label_is_veiled_like_the_note() {
    let dir = tempfile::tempdir().unwrap();
    let mut req = request(dir.path());
    req.images = vec![picture("Image 1, shown as [image: mail ana@example.com]", "image/png", b"P")];
    run_ai(req).await.unwrap();
    assert!(!recorded(dir.path(), "stdin").contains("ana@example.com"));
}

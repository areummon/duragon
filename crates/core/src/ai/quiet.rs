//! Runs the CLIs without the telemetry of their own, and without keys that aren't theirs.
use std::ffi::OsStr;
use std::path::Path;
use tokio::process::Command;

use crate::host::{plan, EnvChange, Launch, Sandbox};
use crate::model::{default_providers_ref, ProviderKind, SearchEngine};
use crate::process::{effective_path, no_window, resolve_windows_program, unwrap_npm_cmd};

pub(super) const AGY_OFF: &str = "--disable-telemetry";
pub(super) const CODEX_OFF: [&str; 3] = ["analytics.enabled=false", "feedback.enabled=false", "check_for_update_on_startup=false"];

/// A command for an agent CLI, started where the agent is: on this computer, or the host of a Flatpak.
pub(super) fn cli_command<A: AsRef<OsStr>>(
    program: impl AsRef<OsStr>,
    kind: ProviderKind,
    cwd: &Path,
    args: impl IntoIterator<Item = A>,
) -> Command {
    let program = program.as_ref();
    let sandbox = Sandbox::current();
    let mut launch = Launch { cwd: Some(cwd.to_path_buf()), ..Launch::default() };
    if cfg!(windows) && !sandbox.is_flatpak() {
        let resolved = resolve_windows_program(
            Path::new(program),
            std::env::var_os("PATH").as_deref(),
            std::env::var_os("PATHEXT").as_deref(),
        );
        if let Some((node, script)) = unwrap_npm_cmd(&resolved) {
            launch.program = node.into();
            launch.args.push(script.into());
        } else {
            launch.program = resolved.into();
        }
    } else {
        launch.program = program.to_owned();
    }
    launch.args.extend(args.into_iter().map(|a| a.as_ref().to_owned()));
    if cfg!(target_os = "macos") {
        launch.env.push(EnvChange::Set("PATH".into(), effective_path().to_string_lossy().into_owned()));
    }
    launch.env.extend(quiet(kind));
    let mut command = plan(sandbox, launch).into_command();
    no_window(&mut command);
    command
}

fn quiet(kind: ProviderKind) -> Vec<EnvChange> {
    let mut env = vec![EnvChange::Set("DO_NOT_TRACK".into(), "1".into())];
    env.extend(SearchEngine::ALL.into_iter().map(|e| EnvChange::Remove(e.env_var().into())));
    let own = match kind {
        ProviderKind::ClaudeCli => {
            for off in ["CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "DISABLE_TELEMETRY", "DISABLE_ERROR_REPORTING"] {
                env.push(EnvChange::Set(off.into(), "1".into()));
            }
            "ANTHROPIC_API_KEY"
        }
        ProviderKind::CodexCli => "OPENAI_API_KEY",
        ProviderKind::AgyAcp => "GEMINI_API_KEY",
        // Whose agent it is isn't known, so neither is which key it needs.
        _ => return env,
    };
    env.extend(
        default_providers_ref()
            .iter()
            .filter_map(|p| p.env_var.as_deref())
            .filter(|&v| v != own)
            .map(|v| EnvChange::Remove(v.into())),
    );
    env
}

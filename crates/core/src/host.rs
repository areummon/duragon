//! Where external programs run. Inside a Flatpak the agent CLIs live on the host, so every launch goes through
//! `flatpak-spawn --host`. This is the one place that knows it.
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The desktop identity: Flatpak id, `.desktop` basename and the window app id the compositor matches to it.
pub const DEFAULT_APP_ID: &str = "io.github.areummon.Duragon";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sandbox {
    None,
    Flatpak { app_id: String },
}

impl Sandbox {
    pub fn current() -> &'static Sandbox {
        static CURRENT: OnceLock<Sandbox> = OnceLock::new();
        CURRENT.get_or_init(|| {
            if cfg!(target_os = "linux") && Path::new("/.flatpak-info").exists() {
                let app_id = std::env::var("FLATPAK_ID").ok().filter(|s| !s.is_empty());
                Sandbox::Flatpak { app_id: app_id.unwrap_or_else(|| DEFAULT_APP_ID.to_string()) }
            } else {
                Sandbox::None
            }
        })
    }

    pub fn is_flatpak(&self) -> bool {
        matches!(self, Sandbox::Flatpak { .. })
    }
}

/// A change to the environment the program starts with: set, or removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvChange {
    Set(String, String),
    Remove(String),
}

/// What to run, as the app means it.
#[derive(Debug, Clone, Default)]
pub struct Launch {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub env: Vec<EnvChange>,
    pub cwd: Option<PathBuf>,
}

/// What to hand the operating system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub env: Vec<EnvChange>,
    pub cwd: Option<PathBuf>,
}

/// `flatpak-spawn` does not carry the sandbox's environment or folder to the host, so both become arguments.
/// `--watch-bus` makes the host process exit with this one, which `kill_on_drop`'s SIGKILL cannot otherwise reach.
pub fn plan(sandbox: &Sandbox, launch: Launch) -> Plan {
    if !sandbox.is_flatpak() {
        return Plan { program: launch.program, args: launch.args, env: launch.env, cwd: launch.cwd };
    }
    let mut args: Vec<OsString> = vec!["--host".into(), "--watch-bus".into()];
    if let Some(cwd) = &launch.cwd {
        let mut dir = OsString::from("--directory=");
        dir.push(cwd);
        args.push(dir);
    }
    let mut removed = Vec::new();
    for change in &launch.env {
        match change {
            EnvChange::Set(k, v) => args.push(format!("--env={k}={v}").into()),
            EnvChange::Remove(k) => removed.push(k.as_str()),
        }
    }
    // The host process starts from the user's session environment, so a key to drop has to be unset there.
    if !removed.is_empty() {
        args.push("env".into());
        for k in removed {
            args.push("-u".into());
            args.push(k.into());
        }
    }
    args.push(launch.program);
    args.extend(launch.args);
    Plan { program: "flatpak-spawn".into(), args, env: Vec::new(), cwd: None }
}

impl Plan {
    pub fn into_command(self) -> tokio::process::Command {
        let mut command = tokio::process::Command::new(&self.program);
        command.args(&self.args);
        for change in self.env {
            match change {
                EnvChange::Set(k, v) => command.env(k, v),
                EnvChange::Remove(k) => command.env_remove(k),
            };
        }
        if let Some(cwd) = self.cwd {
            command.current_dir(cwd);
        }
        command
    }
}

/// The program and arguments a CLI on the host runs to start `duragon` with `args`. The sandbox's own executable
/// is not on the host, so there the app is started through `flatpak run`.
pub fn mcp_command(sandbox: &Sandbox, exe: &Path, args: Vec<String>) -> (OsString, Vec<String>) {
    match sandbox {
        Sandbox::None => (exe.as_os_str().to_owned(), args),
        Sandbox::Flatpak { app_id } => {
            let mut all = vec!["run".to_string(), "--command=duragon".to_string(), app_id.clone()];
            all.extend(args);
            ("flatpak".into(), all)
        }
    }
}

/// Where a file the host CLI must read goes. The sandbox's `/tmp` and `/run/user` are private to it.
pub fn shared_root(sandbox: &Sandbox, cache_home: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    if !sandbox.is_flatpak() {
        return None;
    }
    let abs = |p: &OsStr| Some(PathBuf::from(p)).filter(|p| p.is_absolute());
    cache_home
        .and_then(abs)
        .or_else(|| home.and_then(abs).map(|h| h.join(".cache")))
        .map(|c| c.join("duragon"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flatpak() -> Sandbox {
        Sandbox::Flatpak { app_id: "io.github.areummon.Duragon".into() }
    }

    fn launch() -> Launch {
        Launch {
            program: "claude".into(),
            args: vec!["-p".into(), "hi there".into()],
            env: vec![
                EnvChange::Set("DO_NOT_TRACK".into(), "1".into()),
                EnvChange::Remove("OPENAI_API_KEY".into()),
            ],
            cwd: Some("/home/u/.var/app/io.github.areummon.Duragon/cache/duragon/w".into()),
        }
    }

    fn strings(plan: &Plan) -> Vec<String> {
        plan.args.iter().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn outside_a_sandbox_the_program_runs_as_asked() {
        let plan = plan(&Sandbox::None, launch());
        assert_eq!(plan.program, "claude");
        assert_eq!(strings(&plan), ["-p", "hi there"]);
        assert_eq!(plan.env.len(), 2);
        assert_eq!(plan.cwd.as_deref(), Some(Path::new("/home/u/.var/app/io.github.areummon.Duragon/cache/duragon/w")));
    }

    #[test]
    fn in_a_flatpak_the_host_runs_it_with_the_folder_and_environment_as_arguments() {
        let plan = plan(&flatpak(), launch());
        assert_eq!(plan.program, "flatpak-spawn");
        assert_eq!(
            strings(&plan),
            [
                "--host",
                "--watch-bus",
                "--directory=/home/u/.var/app/io.github.areummon.Duragon/cache/duragon/w",
                "--env=DO_NOT_TRACK=1",
                "env",
                "-u",
                "OPENAI_API_KEY",
                "claude",
                "-p",
                "hi there"
            ]
        );
        assert!(plan.env.is_empty(), "the sandbox environment must not be the host's");
        assert_eq!(plan.cwd, None);
    }

    #[test]
    fn nothing_is_wrapped_in_env_when_no_variable_is_removed() {
        let mut l = launch();
        l.env.pop();
        l.cwd = None;
        let plan = plan(&flatpak(), l);
        assert_eq!(strings(&plan), ["--host", "--watch-bus", "--env=DO_NOT_TRACK=1", "claude", "-p", "hi there"]);
    }

    #[test]
    fn the_notes_server_starts_from_the_exe_outside_and_through_flatpak_inside() {
        let args = vec!["--notes-mcp".to_string(), "/db".to_string()];
        assert_eq!(mcp_command(&Sandbox::None, Path::new("/opt/duragon"), args.clone()), ("/opt/duragon".into(), args.clone()));
        let (program, all) = mcp_command(&flatpak(), Path::new("/app/bin/duragon"), args);
        assert_eq!(program, "flatpak");
        assert_eq!(all, ["run", "--command=duragon", "io.github.areummon.Duragon", "--notes-mcp", "/db"]);
    }

    #[test]
    fn nothing_is_shared_with_the_host_outside_a_flatpak() {
        let cache = OsStr::new("/home/u/.var/app/io.github.areummon.Duragon/cache");
        assert_eq!(shared_root(&Sandbox::None, Some(cache), None), None);
    }

    // Flatpak is Linux-only, and these paths are not absolute on Windows.
    #[cfg(unix)]
    #[test]
    fn files_for_the_host_go_under_the_app_cache_in_a_flatpak() {
        let cache = OsStr::new("/home/u/.var/app/io.github.areummon.Duragon/cache");
        assert_eq!(shared_root(&flatpak(), Some(cache), None), Some(PathBuf::from("/home/u/.var/app/io.github.areummon.Duragon/cache/duragon")));
        assert_eq!(shared_root(&flatpak(), None, Some(OsStr::new("/home/u"))), Some(PathBuf::from("/home/u/.cache/duragon")));
        assert_eq!(shared_root(&flatpak(), Some(OsStr::new("rel")), None), None);
    }
}

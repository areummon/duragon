//! Talks to a running `duragon-gpui` started with `--features driver` and `DURAGON_DRIVER=<socket>`.
//!
//!   duragon-drive snapshot
//!   duragon-drive keys "ctrl-k enter"
//!   duragon-drive type "hello"
//!   duragon-drive wait ready [timeout_ms]
//!   duragon-drive click '{"NoteRow":"<id>"}'
use std::io::{BufRead, BufReader, Write};

use duragon_app::verify::drive::DriveCommand;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (socket, args) = match args.as_slice() {
        [flag, path, rest @ ..] if flag == "--socket" => (Some(path.clone()), rest.to_vec()),
        _ => (None, args),
    };
    let Some(socket) = socket.or_else(|| std::env::var("DURAGON_DRIVER").ok()) else {
        fail("set DURAGON_DRIVER or pass --socket <path>");
    };
    let cmd = match command(&args) {
        Ok(cmd) => {
            debug_assert_eq!(args[0], word(&cmd));
            cmd
        }
        Err(e) => fail(&e),
    };
    #[cfg(unix)]
    {
        let stream = std::os::unix::net::UnixStream::connect(&socket).unwrap_or_else(|e| fail(&format!("{socket}: {e}")));
        let mut writer = stream.try_clone().unwrap();
        writeln!(writer, "{}", serde_json::to_string(&cmd).unwrap()).unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        let value: serde_json::Value = serde_json::from_str(&line).unwrap_or_else(|e| fail(&format!("bad reply: {e}")));
        println!("{}", serde_json::to_string_pretty(&value).unwrap());
        if value.get("error").is_some() {
            std::process::exit(1);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (socket, cmd, BufReader::new(std::io::empty()).lines());
        fail("the driver needs unix sockets");
    }
}

/// The word that spells each command. A new `DriveCommand` variant fails the build here until it has one, and `command`
/// must then parse it, unless the live app cannot run it (`Advance` needs the harness clock).
fn word(cmd: &DriveCommand) -> &'static str {
    match cmd {
        DriveCommand::Snapshot => "snapshot",
        DriveCommand::Keys(_) => "keys",
        DriveCommand::Type(_) => "type",
        DriveCommand::Click(_) => "click",
        DriveCommand::Hover(_) => "hover",
        DriveCommand::Wait { .. } => "wait",
        DriveCommand::Action { .. } => "action",
        DriveCommand::Advance { .. } => "advance",
    }
}

fn command(args: &[String]) -> Result<DriveCommand, String> {
    let arg = |i: usize| args.get(i).cloned().ok_or_else(|| "missing argument".to_string());
    let json = |s: String| serde_json::from_str(&s).map_err(|e| format!("bad json: {e}"));
    Ok(match args.first().map(String::as_str) {
        Some("snapshot") => DriveCommand::Snapshot,
        Some("keys") => DriveCommand::Keys(arg(1)?),
        Some("type") => DriveCommand::Type(arg(1)?),
        Some("click") => DriveCommand::Click(json(arg(1)?)?),
        Some("hover") => DriveCommand::Hover(json(arg(1)?)?),
        Some("wait") => DriveCommand::Wait {
            predicate: arg(1)?,
            timeout_ms: args.get(2).and_then(|t| t.parse().ok()).unwrap_or(5000),
        },
        Some("action") => DriveCommand::Action { name: arg(1)?, data: args.get(2).map(|d| serde_json::from_str(d).map_err(|e| format!("bad json: {e}"))).transpose()? },
        _ => return Err("usage: duragon-drive snapshot | keys <k> | type <t> | wait <p> [ms] | click <id> | hover <id> | action <name> [json]".into()),
    })
}

fn fail(message: &str) -> ! {
    eprintln!("duragon-drive: {message}");
    std::process::exit(2);
}

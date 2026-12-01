//! The debug-only socket driver. `DURAGON_DRIVER=<socket>` makes the app listen; `duragon-drive` speaks to it.
//! One JSON `DriveCommand` per line in, one JSON reply per line out.
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use futures::channel::mpsc as fmpsc;
use futures::StreamExt;
use gpui_kit::{AnyWindowHandle, App};
use serde_json::{json, Value};

use super::drive::{execute, holds, DriveCommand};

type Request = (DriveCommand, mpsc::Sender<Value>);

pub fn start(window: AnyWindowHandle, path: &Path, cx: &mut App) -> std::io::Result<()> {
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    let (tx, mut rx) = fmpsc::unbounded::<Request>();
    std::thread::Builder::new().name("duragon-driver".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            std::thread::spawn(move || serve(stream, tx));
        }
    })?;
    cx.spawn(async move |cx| {
        while let Some((cmd, reply)) = rx.next().await {
            let answer = run(&cmd, window, cx).await;
            let _ = reply.send(answer);
        }
    })
    .detach();
    Ok(())
}

fn serve(stream: std::os::unix::net::UnixStream, requests: fmpsc::UnboundedSender<Request>) {
    let Ok(mut out) = stream.try_clone() else { return };
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        let answer = match serde_json::from_str::<DriveCommand>(&line) {
            Err(e) => json!({ "error": format!("not a command: {e}") }),
            Ok(cmd) => {
                let (reply, wait) = mpsc::channel();
                if requests.unbounded_send((cmd, reply)).is_err() {
                    return;
                }
                wait.recv().unwrap_or(json!({ "error": "the app closed" }))
            }
        };
        if writeln!(out, "{answer}").is_err() {
            return;
        }
    }
}

async fn run(cmd: &DriveCommand, window: AnyWindowHandle, cx: &mut gpui_kit::AsyncApp) -> Value {
    match cmd {
        DriveCommand::Wait { predicate, timeout_ms } => {
            let deadline = Instant::now() + Duration::from_millis(*timeout_ms);
            loop {
                match Ok::<_, ()>(cx.update(|cx| holds(predicate, cx))) {
                    Ok(Ok(true)) => return json!({ "held": true }),
                    Ok(Ok(false)) if Instant::now() < deadline => {
                        cx.background_executor().timer(Duration::from_millis(50)).await
                    }
                    Ok(Ok(false)) => return json!({ "held": false }),
                    Ok(Err(e)) => return json!({ "error": e }),
                    Err(_) => return json!({ "error": "the app closed" }),
                }
            }
        }
        DriveCommand::Advance { .. } => json!({ "error": "the live app has no test clock" }),
        other => cx
            .update(|cx| window.update(cx, |_, window, cx| execute(other, window, cx)))
            .unwrap_or(json!({ "error": "the window closed" })),
    }
}

---
name: verify
description: Verify Duragon's native GPUI app (`duragon`), Rust core, editor, and voice crates with tests, clippy, `duragon-drive`, and headless `parity` rendering.
---

# Verify Duragon

All commands run inside `nix develop` (pins Rust `1.100.1` and the GPUI system libraries). Never write to the user's live database at `~/.local/share/dev.duragon.app/duragon.db`; copy it to a temporary directory first.

## 1. Workspace tests and lints

```sh
nix develop --command cargo test --workspace -- --test-threads=1
nix develop --command cargo test -p duragon-app --features test-support -- --test-threads=1
nix develop --command cargo clippy --workspace --all-targets -- -D warnings
nix develop --command cargo clippy -p duragon-app --all-targets --features test-support -- -D warnings
```

- `duragon-core`: SQLite persistence, note revisions, trash, AI tasks (fake `claude` CLI), MCP server, credentials.
- `duragon-editor`: ProseMirror document model, schema DFAs, editing commands, Vim state machine, LaTeX math scanner, oracle fixtures.
- `duragon-voice`: STT/VAD/TTS helper.
- `duragon-app`: GPUI views, state, editor integration, animations, and headless `test-support` visual/behavioral tests.

## 2. Headless visual parity (`parity`)

Render named UI states offscreen with the wgpu headless renderer and diff against reference baselines:

```sh
nix develop --command cargo run -p duragon-app --features test-support --bin parity -- --list
nix develop --command cargo run -p duragon-app --features test-support --bin parity -- --self-test --out /tmp/parity-selftest
nix develop --command cargo run -p duragon-app --features test-support --bin parity -- --gallery --out /tmp/parity-gallery
nix develop --command cargo run -p duragon-app --features test-support --bin parity -- --baseline <dir> --out /tmp/parity-out <state>...
```

## 3. Live UI driver (`duragon-drive`)

Build and start `duragon` with the debug-only Unix socket driver against a temporary data directory:

```sh
TMPDIR=$(mktemp -d)
SOCK="$TMPDIR/driver.sock"
nix develop --command cargo build -p duragon-app --features driver --bin duragon --bin duragon-drive
DURAGON_DRIVER="$SOCK" ./target/debug/duragon --data-dir "$TMPDIR/data" &
APP_PID=$!

./target/debug/duragon-drive --socket "$SOCK" wait ready 5000
./target/debug/duragon-drive --socket "$SOCK" snapshot
./target/debug/duragon-drive --socket "$SOCK" keys "ctrl-k enter"
./target/debug/duragon-drive --socket "$SOCK" type "hello"
./target/debug/duragon-drive --socket "$SOCK" click '{"NoteRow":"<id>"}'

kill "$APP_PID"
rm -rf "$TMPDIR"
```

## 4. Release binary smoke checks (`--notes-mcp` and idle CPU)

```sh
nix develop --command cargo build --release -p duragon-app --bin duragon
```

Verify the embedded MCP stdio server:

```sh
TMPDIR=$(mktemp -d)
cp ~/.local/share/dev.duragon.app/duragon.db "$TMPDIR/duragon.db"
printf '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"verify","version":"0.1"}}}\n{"jsonrpc":"2.0","method":"notifications/initialized"}\n{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}\n' \
  | ./target/release/duragon --notes-mcp "$TMPDIR/duragon.db" none
rm -rf "$TMPDIR"
```

Verify idle CPU on a live Wayland window: launch `./target/release/duragon --data-dir "$TMPDIR/data"`, sample `/proc/$PID/stat` utime+stime over 5s (expect ~0 ticks while idle), then kill the process cleanly and confirm no preview process remains.

## 5. Real `claude` CLI smoke tests (optional, manual)

```sh
nix develop --command cargo test -p duragon-core --test real_cli -- --ignored --nocapture <test_name>
```

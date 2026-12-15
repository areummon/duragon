# Architecture & Components

Duragon is a native desktop application written in Rust. A GPUI interface sits on top of a Rust workspace of four crates.

## Repository Layout

```text
duragon/
├── crates/
│   ├── app/                 # The `duragon` GPUI app
│   │   ├── src/views/       # Page, sidebar, margin, thread cards, chat, drawings, dialogs, Customize
│   │   ├── src/state/       # Per-note and app-wide state: session, library, threads, chat,
│   │   │                    # settings, keymap, voice, layers
│   │   ├── src/editor/      # Note editor view, math and code rendering, widgets, selection toolbar, find bar
│   │   ├── src/motion/      # Animation tokens and keyed motion
│   │   ├── src/effects/     # Reading pencil, ink blots, margin tether
│   │   ├── src/theme/       # Palette and light/dark roles
│   │   ├── src/ui/          # Shared controls and the component gallery
│   │   ├── src/verify/      # Headless harness, parity states, socket driver, demo journeys
│   │   └── tests/           # Headless UI tests and goldens
│   ├── editor/              # Editor model, a Rust port of ProseMirror's: documents, transforms,
│   │                        # commands, input rules, find, math scanner, Vim, history
│   ├── core/                # Domain, SQLite DB, AI runners, web search/fetch, export/import
│   │   ├── src/
│   │   │   ├── ai/          # runner.rs, http.rs, local.rs, acp.rs, codex.rs, tools.rs,
│   │   │   │                # search.rs, web_fetch.rs, notes_mcp.rs, tasks.rs, prompts.rs,
│   │   │   │                # veil.rs, quiet.rs, budget.rs, svg.rs
│   │   │   ├── db/          # mod.rs (migrations), notes.rs, revisions.rs, threads.rs,
│   │   │   │                # folders and settings in misc.rs, bundle.rs
│   │   │   ├── export/      # markdown.rs, docx.rs, import.rs, bulk.rs
│   │   │   ├── voice/       # Client for the voice helper, listening models, Speech Dispatcher
│   │   │   ├── credentials.rs
│   │   │   ├── doc.rs
│   │   │   ├── model.rs
│   │   │   └── trash.rs
│   │   └── tests/           # Offline integration tests
│   └── voice/               # Offline STT (Parakeet/Whisper) & TTS (Kokoro) helper
├── third_party/             # Vendored GPUI and cosmic-text with the patches the app needs
├── packaging/               # Desktop entry and AppStream metadata
└── docs/
    ├── demos/               # README GIFs and the script that renders them
    └── wiki/                # Documentation wiki
```

## SQLite Schema & Migrations

All database migrations live in `crates/core/src/db/mod.rs` using SQLite `PRAGMA user_version` with `PRAGMA foreign_keys = ON`:

- `notes` — note metadata, ProseMirror JSON (`doc`), plain text (`plain`), folder, Mind, mode, Voice/Web flags, and brief.
- `folders` — nested folder hierarchy (`parent_id`).
- `threads` & `messages` — margin threads, inline replies, chat messages, SVG sketches, web sources, and math symbols.
- `chat_summaries` — rolling chat compression watermarks.
- `riddlers` — built-in and custom Minds.
- `note_revisions` — throttled per-note snapshots (`(note_id, created_at DESC)` index, 20-item cap, transactional restore).
- `note_links` — indexed `(from_note_id, to_note_id)` join table powering fast backlinks.
- `kv` — persisted app settings.

## Key Invariants

- **Off-thread storage:** SQLite, export/import, and trash I/O never run on the UI thread. The app hands them to the core and applies the result as an event.
- **Headless testing:** The app builds with a `test-support` feature that swaps the window for a headless renderer and a test clock, so the UI is driven and checked in tests without a display or live LLM calls.
- **Security boundaries:** SVG output is allowlist-sanitized before storage; `web_fetch` enforces DNS-pinned public-IP allowlists and `.no_proxy()`; bulk export rejects symlinks and avoids overwrites with `create_new`; `Veil` masks secrets and PII before outbound requests; CLI runners run with unrelated API keys stripped (`quiet.rs`).

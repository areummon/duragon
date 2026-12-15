# Side chat

A panel on the right where the user talks to Duragon about the open note. It shows which note it is reading and how many threads are open, keeps the conversation, and can copy, clear, pin or close it.

## Sub-features

- `chat-toggle` open and close the panel.
- `chat-send` send a message and get an answer.
- `chat-actions` Copy, Clear, Pin, Close in the header.
- `chat-voice` spoken replies (not mapped live).

## How to get to it (user POV)

- `Ctrl+J` or the Chat button top right.
- `Escape` in the composer returns to the note.

## Driving it with duragon-drive

Preconditions: `launch.sh --fake-claude`, `doctor.sh` exit 0.

- **Open.** `drive.sh keys ctrl-j`, wait 0.6 s. `snapshot.layers` is `["chat"]`.
- **Send.** `drive.sh type "what is a monad"`, `drive.sh keys enter`. The composer already has focus when the panel opens.
- **Answer.** Wait 2 to 3 s. `shot.sh chat` shows the user's bubble `what is a monad`, then "A monad sequences computations that carry context." The header reads `On "<note title>". Reading this note: 0 threads (0 open).`
- **Side effect.** `$RUN/claude.calls` gained a line.
- **Close.** `drive.sh keys escape`. `snapshot.layers` is `[]`.

Proven live 2026-12-15 with the fake CLI: open, send, canned answer rendered, close.

## Gotchas

- With no `claude` CLI and no fake, the send does nothing visible. Check `app.log`.
- Copy, Clear, Pin and the chat chips are mouse targets. Cover them with `tests/p7_chat_drawings.rs` headless.
- The fake answer proves wiring only.

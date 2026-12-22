# Side chat

A panel on the right where the user talks to Duragon about the open note. It shows which note it is reading and how many threads are open, keeps the conversation, and can copy, clear, pin or close it.

## Sub-features

- `chat-toggle` open and close the panel.
- `chat-send` send a message and get an answer.
- `chat-actions` Copy, Clear, Pin, Close in the header.
- `chat-drawing` a reply that comes with a drawing (not live).
- `chat-voice` spoken replies (not mapped live: needs a microphone and a voice setup).

## How to get to it (user POV)

- `Ctrl+J` or the Chat button top right. `Ctrl+J` again closes it.
- `Escape` closes the panel and returns focus to the note.

## Driving it with duragon-drive

Preconditions: `launch.sh --fake-claude`, `doctor.sh` exit 0.

- **Open.** `drive.sh keys ctrl-j`, wait 0.6 s. `snapshot.layers` is `["chat"]`. The composer has focus.
- **Send.** `drive.sh type "what is a monad"`, `drive.sh keys enter`.
- **Answer.** Wait 2 to 3 s. `shot.sh chat` shows the user's bubble `what is a monad`, then "A monad sequences computations that carry context." The header reads `On “<note title>”. Reading this note: N threads (M open)`, with curly quotes, no closing period, and `thread` when N is 1.
- **Side effect.** `$RUN/claude.calls` gained at least one line (a chat send can also start a summary or about-you call).
- **Close.** `drive.sh keys escape`. `snapshot.layers` is `[]`. `ctrl-j` reopens it with the conversation kept, and `ctrl-j` again closes it.

Proven live 2026-12-22 with the fake CLI: open, send, canned answer rendered, escape, reopen with history, toggle closed.

## Gotchas

- With no `claude` CLI and no fake, the send fails: a toast `Couldn’t reach the model: …` (`--test f3_dogfood_fixes`) and `duragon: ai error (chat): …` in `app.log`. Without `--fake-claude` the app runs the real `claude` on PATH if there is one.
- Copy, Clear, Pin and Close are mouse targets (Copy and Clear appear once there are messages), and no test clicks them. What exists: clearing in core (`cargo test -p duragon-core --test chat_summary`), and seeded pictures of a reply and of the pinned panel (`parity` states `chat-reply-*`, `chat-pinned-*`). Report the clicks as unverified.
- `--test p7_chat_drawings` covers send, waiting and reply, SVG theming and the drawing dialog.
- `Ctrl+J` does nothing while a dialog is open.
- A send carries the note's images only when "Show images to AI" is on (off by default).
- The fake answer proves wiring only.

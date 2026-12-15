# Inline replies and margin threads

Duragon reads along. When a user addresses it in a line ("Hey Duragon, what is a monad?") and presses Enter, it answers inline under the line. When Mind has a question about a passage it raises a thread in the margin.

## Sub-features

- `reply-addressed` an addressed line gets an inline answer.
- `reply-thread` the answer is stored as a thread on the note.
- `margin-question` Mind's question on a passage appears in the margin and marks the note `has_open_question`.
- `margin-selection` `Ctrl+Enter` on a selection asks Mind about it.

## How to get to it (user POV)

- Write a line that talks to Duragon, then press `Enter`.
- Select text and press `Ctrl+Enter`.
- Open the note's threads from the margin marks. Reading pace and margin layout live in Settings, General.

## Driving it with duragon-drive

Preconditions: `launch.sh --fake-claude` (see Gotchas), `doctor.sh` exit 0, a blank open note with the caret in the body. Create one with `keys ctrl-n`, wait 0.8 s, `type "Plan"`, `keys enter`.

- **Ask.** `drive.sh type "Hey Duragon, what is a monad?"`, then `drive.sh keys enter`.
- **Answer arrives.** Poll `drive.sh snapshot` until `threads.count` is `1` and `editor.widgets` contains `inline-answer:<id>`. It takes about a second with the fake CLI.
- **Side effect.** `$RUN/claude.calls` has one or more `call` lines and `$RUN/claude.stdin` holds the request, which contains the addressed line.
- **Proof.** `shot.sh reply-addressed` shows the line and the answer "A monad sequences computations that carry context." with the Duragon mark beside it. Save the snapshot JSON.

Proven live 2026-12-15 with the fake CLI: the addressed line produced `threads.count: 1`, an `inline-answer:<id>` widget, and the screenshot above.

## Gotchas

- Needs a `claude` CLI. Under `--fake-claude` every call returns one canned answer in the reply shape, so this proves the wiring (trigger, process spawn, thread stored, inline render), not answer quality. A margin question needs another JSON shape (`said`, `kind: "question"`, `quote`, `message`), so `margin-question` and `margin-selection` are not provable live with the fake. Use the real CLI or `tests/e7_riddle.rs`, `tests/p8_margin.rs` headless.
- If the note's mode is "When you ask" the line may not trigger on its own. The default mode, "Thinks with you", does.
- The fake logs every call, including background reads. `calls` count is at least 1, not exactly 1.

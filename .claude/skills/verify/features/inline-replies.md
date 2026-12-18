# Inline replies and margin threads

Duragon reads along. When a user addresses it in a line ("Hey Duragon, what is a monad?") and presses Enter, it answers inline under the line. When Mind has a question about a passage it raises a thread in the margin.

## Sub-features

- `reply-addressed` an addressed line gets an inline answer.
- `reply-thread` the answer is stored as a thread on the note.
- `margin-question` Mind's question on a passage appears in the margin and marks the note `has_open_question`.
- `margin-selection` `Ctrl+Enter` on a selection asks Mind about it.

## How to get to it (user POV)

- Write a line that talks to Duragon (`[hey ]Duragon,` or `Duragon:` or `@Duragon`, any case), then press `Enter`.
- Keep writing in a "Thinks with you" note: after the reading pace settles, a changed line of 12 or more characters is read.
- Select text and press `Ctrl+Enter` while the selection toolbar shows.
- Open the note's threads from the margin marks. Reading pace and where questions appear live in Settings, General.

## Driving it with duragon-drive

Preconditions: `launch.sh --fake-claude` (see Gotchas), `doctor.sh` exit 0, a blank open note with the caret in the body. Create one with `keys ctrl-n`, wait 0.8 s, `type "Plan"`, `keys enter`.

- **Ask.** `drive.sh type "Hey Duragon, what is a monad?"`, then `drive.sh keys enter`.
- **Answer arrives.** Poll `drive.sh snapshot` until `threads.count` is `1` and `editor.widgets` contains `inline-answer:<id>`. It takes about 0.5 s with the fake CLI.
- **Side effect.** `$RUN/claude.calls` has one or more `call` lines and `$RUN/claude.stdin` holds the request, with `TARGET (the line addressed to you)` naming the line.
- **Margin question.** `drive.sh type "A monad wraps values in context"` (no Enter). Within about 1 s `threads.count` grows by one and the note's `notes[].has_open_question` is `true`. `claude.stdin` gains a request with `TARGET (the passage just written)`.
- **Selection.** `drive.sh keys shift-home` selects the line and raises the toolbar. `drive.sh keys ctrl-enter`. `last_action` is `riddle-selection` and `threads.count` grows by one within 0.5 s. The request says `TARGET (the selected passage)`.
- **Proof.** `shot.sh reply-addressed` shows the line and the answer "A monad sequences computations that carry context." with the ink-drop mark beside it. `shot.sh margin-question` shows the question mark after the quoted word. Save the snapshot JSON.

Proven live 2026-12-17 with the fake CLI: addressed answer, read-along margin question, `Ctrl+Enter` selection question.

## Gotchas

- Needs a `claude` CLI. Under `--fake-claude` every call returns one canned answer that parses as a reply and as a question quoting "monad", so this proves the wiring (trigger, process spawn, thread stored, render), not answer quality.
- A thread is anchored at the first place its quote text appears in the whole note, not in the passage it was about. With the fake's quote "monad", the questions above mark the "monad" in the addressed line. Start a fresh note and put the read line first if the mark's position matters.
- The note mode does not gate addressed lines: "When you ask" still answers them. It only stops read-along questions. "Just my words" stops both.
- The window here is narrow enough that questions show as marks, not margin cards.
- The fake logs every call, including background reads. `calls` count is at least 1, not exactly 1.

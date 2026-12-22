# Inline replies and margin threads

Duragon reads along. When a user addresses it in a line ("Hey Duragon, what is a monad?") and presses Enter, it answers inline under the line. When Mind has a question about a passage it raises a thread in the margin.

## Sub-features

- `reply-addressed` an addressed line gets an inline answer.
- `reply-thread` the answer is stored as a thread on the note.
- `margin-question` Mind's question on a passage appears in the margin, or as a mark after the quoted words.
- `margin-selection` `Ctrl+Enter` on a selection asks Mind about it.

## How to get to it (user POV)

- Write a line that talks to Duragon (`[hey ]Duragon,` or `Duragon:` or `@Duragon`, any case; the active Mind's name and `Riddled` work too), then press `Enter` or pause.
- Keep writing in a "Thinks with you" note: after the reading pace settles (0.9 s Regular, 1.8 s Slow), a changed line of 12 or more characters is read, or 6 or more if it is a question or request.
- Select text and press `Ctrl+Enter` while the selection toolbar shows.
- Open the note's threads from the margin marks. Reading pace and where questions appear live in Settings, General.

## Driving it with duragon-drive

Preconditions: `launch.sh --fake-claude` (see Gotchas), `doctor.sh` exit 0, a blank open note with the caret in the body. Create one with `keys ctrl-n`, wait 0.8 s, `type "Plan"`, `keys enter`.

- **Ask.** `drive.sh type "Hey Duragon, what is a monad?"`, then `drive.sh keys enter`.
- **Answer arrives.** Poll `drive.sh snapshot` until `threads.count` is `1` and `editor.widgets` contains `inline-answer:<id>`. It takes about 0.5 s with the fake CLI. The note's `has_open_question` is now `true`: it means any open thread, replies included.
- **Side effect.** `$RUN/claude.calls` has one or more `call` lines and `$RUN/claude.stdin` holds the request, with `TARGET (the line addressed to you)` naming the line.
- **Margin question.** `drive.sh type "A monad wraps values in context"` (no Enter). Within about 2 s `threads.count` grows by one and `editor.widgets` gains a `q-mark:<id>`. `claude.stdin` gains a request with `TARGET (the passage just written)`. Do not use `has_open_question` as proof here, since the answer above already set it.
- **Selection.** `drive.sh keys shift-home` selects the line and raises the toolbar. `drive.sh keys ctrl-enter`. `last_action` is `riddle-selection`, and within 1.5 s `threads.count` grows by one with a second `q-mark:<id>`. The request says `TARGET (the selected passage)`.
- **Proof.** `shot.sh reply-addressed` shows the line and the answer "A monad sequences computations that carry context." with the ink-drop mark beside it. `shot.sh margin-selection` shows both marks after "monad" in the second line, not in the addressed line. The snapshot has no mark position, so only the screenshot proves it. Save the snapshot JSON.

Proven live 2026-12-22 with the fake CLI: addressed answer with and without Enter, read-along margin question, `Ctrl+Enter` selection question, both marks in the passage they were raised on.

## Gotchas

- Needs a `claude` CLI. Under `--fake-claude` every call returns one canned answer that parses as a reply and as a question quoting "monad", so this proves the wiring (trigger, process spawn, thread stored, render), not answer quality.
- A question is anchored inside the passage it was raised on. It falls back to the first place its quote appears in the note only when that passage or the quote in it is gone. If the same passage appears twice, the first copy wins.
- The note mode does not gate addressed lines: "When you ask" still answers them. It only stops read-along questions. "Just my words" stops both and hides every mark, but `Ctrl+Enter` still asks: `threads.count` grows and the mark shows once just my words is off.
- The window here is narrow enough that questions show as marks, not margin cards. `q-mark:` widgets exist only in that mode.
- Images in a note reach the model only when "Show images to AI" (Settings, General) is on, and it is off by default. The switch cannot be pressed live. Prove it with `cargo test -p duragon-core --test vision --test runner`.
- The fake logs every call, including background reads. `calls` count is at least 1, not exactly 1.

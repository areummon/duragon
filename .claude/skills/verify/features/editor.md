# Editor

The editor is the page: a title line, then body text, with an inline find bar and a "just my words" toggle. Typing saves to the notebook on its own.

## Sub-features

- `editor-new` creates and opens a blank note.
- `editor-type` types a title and body.
- `editor-find` opens and closes the find-in-note bar.
- `editor-words` toggles "just my words" (hides Mind's marks).
- `editor-persist` the typed text is stored in the notebook.

## How to get to it (user POV)

- Press `Ctrl+N` for a new note, `Ctrl+F` for find, `Ctrl+Shift+.` for just my words.
- The first line of a note is its title.

## Driving it with duragon-drive

Preconditions: `launch.sh` run, `doctor.sh` exit 0, baseline notebook.

- **New note.** `drive.sh keys ctrl-n`, wait 0.8 s. `snapshot.last_action` is `new-note`, `notes` has two rows, the new one titled empty or `Untitled`.
- **Title and body.** `drive.sh type "Second note"`, `drive.sh keys enter`, `drive.sh type "body words here"`. Poll `snapshot` until `open_note_title` reads `Second note` (it lags the keystrokes by the save debounce) and `editor.blocks` is at least 2.
- **Find.** `drive.sh keys ctrl-f`. `snapshot.layers` contains `find-bar`. `drive.sh keys escape` empties `layers`.
- **Just my words.** `drive.sh keys "ctrl-shift-."`. `snapshot.just_my_words` is `true`. Press again for `false`.
- **Persist.** Read-only second view: `sqlite3 "$RUN/data/duragon.db" "select title from notes"` lists `Second note` (needs `sqlite3`; else rely on `snapshot.notes[].title`, which is read from the library model).
- **Proof.** `shot.sh editor-typed` shows the title in the heading style and the body below. Save the before and after `snapshot` JSON next to it.

Proven live 2026-12-15: new note, type into title, find bar open and close, just my words toggle.

## Gotchas

- Typing straight after `ctrl-n` drops the text. Wait first.
- `open_note_title` is `""` until the save debounce fires.
- `ctrl-k` then typing a title and `enter` starts a note when nothing matches, and opens the match when one exists. See [notes sidebar](./notes-sidebar.md).
- Vim mode, math, code blocks and lists have headless tests only (`crates/editor`, `tests/e4_editor_rules.rs`, `tests/e6_vim.rs`). They are not mapped for live driving.

# Editor

The editor is the page: a title line, then body text, with an inline find bar and a "just my words" toggle. Typing saves to the notebook on its own. The note can also be copied as Markdown-flavoured text or exported.

## Sub-features

- `editor-new` creates and opens a blank note.
- `editor-type` types a title and body.
- `editor-find` opens and closes the find-in-note bar.
- `editor-words` toggles "just my words" (hides Mind's marks).
- `editor-persist` the typed text is stored in the notebook.
- `editor-copy-export` copies the note (`Ctrl+Shift+C`) or exports it (`Ctrl+Shift+E`, Markdown through a native save dialog). Headless only.

## How to get to it (user POV)

- Press `Ctrl+N` for a new note, `Ctrl+F` for find, `Ctrl+Shift+.` for just my words.
- The first line of a note is its title.
- Copy and Export are also in the sidebar's Settings menu, and Export is in the note header.

## Driving it with duragon-drive

Preconditions: `launch.sh` run, `doctor.sh` exit 0, baseline notebook. Read snapshot fields with `grep` (see SKILL.md, Drive limits).

- **New note.** `drive.sh keys ctrl-n`, wait 0.8 s. `snapshot.last_action` is `new-note`, `notes` has two rows, `open_note_title` is `""`, and `editor.blocks` is already 2 (title plus an empty paragraph).
- **Title and body.** `drive.sh type "Second note"`, `drive.sh keys enter`, `drive.sh type "body words here"`. Poll `snapshot` until `open_note_title` reads `Second note`. The save fires 600 ms after the last edit and writes off-thread, so it lands in about 750 ms. `editor.blocks` is then 3.
- **Find.** `drive.sh keys ctrl-f`. `snapshot.layers` is `["find-bar"]` and `last_action` is `find-in-note`. `drive.sh keys escape` empties `layers`.
- **Just my words.** `drive.sh keys "ctrl-shift-."`. `snapshot.just_my_words` is `true` and `last_action` is `just-my-words`. Press again for `false`.
- **Persist.** `snapshot.notes[].title` is read from the library model after the write lands. `sqlite3` is not installed; if it is, `sqlite3 "$RUN/data/duragon.db" "select title from notes"` is a second view.
- **Copy and export.** Not driven live: copy overwrites the user's system clipboard and export stops in a native save dialog. Prove headless with `--test lifecycle` (`export_markdown_is_byte_equal_to_core_to_markdown`, `header_meta_updates_copy_note_and_import_markdown_work`) and `--test lifecycle_races` (`copy_holds_the_words_just_typed_as_markdownish_text`).
- **Proof.** `shot.sh editor-typed` shows the title in the heading style and the body below. Save the before and after `snapshot` JSON next to it.

Proven live 2026-12-17: new note, title and body landing in 750 ms, find bar open and close, just my words toggle.

## Gotchas

- Typing straight after `ctrl-n` drops the text. Wait first.
- The stored title of a new note is `""`. "Untitled" is only a display fallback.
- `ctrl-k` then typing a title and `enter` starts a note when nothing matches, and opens the match when one exists. See [notes sidebar](./notes-sidebar.md).
- Vim mode, math, code blocks, lists and the formatting chords (`editor/bindings.rs`) have headless tests only (`crates/app/tests/e4_editor_rules.rs`, `crates/app/tests/e6_vim.rs`, `crates/editor/tests/`). They are not mapped for live driving.

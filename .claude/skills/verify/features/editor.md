# Editor

The editor is the page: a title line, then body text and images, with an inline find bar and a "just my words" toggle. Typing saves to the notebook on its own. The note can also be copied as Markdown-flavoured text or exported.

## Sub-features

- `editor-new` creates and opens a blank note.
- `editor-type` types a title and body.
- `editor-find` opens and closes the find-in-note bar.
- `editor-words` toggles "just my words" (hides Mind's marks).
- `editor-persist` the typed text is stored in the notebook.
- `editor-image` puts an image in the note, selects it and deletes it.
- `editor-copy-export` copies the note (`Ctrl+Shift+C`) or exports it (`Ctrl+Shift+E`, Markdown through a native save dialog). Headless only.

## How to get to it (user POV)

- Press `Ctrl+N` for a new note, `Ctrl+F` for find, `Ctrl+Shift+.` for just my words.
- The first line of a note is its title.
- Copy and Export are also in the sidebar's Settings menu. Export in the note header offers Markdown, Word and PDF.
- Add an image with `/image` (opens a file picker), by pasting a picture or an image path, or by dropping image files on the note. `Ctrl+Shift+V` pastes plain text and never makes an image.
- `Backspace` below an image selects it, and a second press deletes it. Left and Right step onto and off it.

## Driving it with duragon-drive

Preconditions: `launch.sh` run, `doctor.sh` exit 0, baseline notebook. Read snapshot fields with `grep` (see SKILL.md, Drive limits).

- **New note.** `drive.sh keys ctrl-n`, wait 0.8 s. `snapshot.last_action` is `new-note`, `notes` has two rows, `open_note_title` is `""`, and `editor.blocks` is already 2 (title plus an empty paragraph).
- **Title and body.** `drive.sh type "Second note"`, `drive.sh keys enter`, `drive.sh type "body words here"`. Poll `snapshot` until `open_note_title` reads `Second note`. The save fires 600 ms after the last edit and writes off-thread, so it lands in about 750 ms. `editor.blocks` is then 3.
- **Find.** `drive.sh keys ctrl-f`. `snapshot.layers` is `["find-bar"]` and `last_action` is `find-in-note`. `drive.sh keys escape` empties `layers`.
- **Just my words.** `drive.sh keys "ctrl-shift-."`. `snapshot.just_my_words` is `true` and `last_action` is `just-my-words`. Press again for `false`.
- **Image.** With the caret in the body, `drive.sh action insert_image_file '{"path":"<repo>/packaging/icons/128x128.png"}'`. Within 1.5 s `editor.images` has one entry: `alt` `128x128`, 128 by 128, `pixels` `ready`, `selected` `false`. `editor.blocks` grows by one and `$RUN/data/attachments/<id>.png` exists. The action joins the path after the file picker, so it does not prove `/image`, paste or drop.
- **Image keys.** From there, `left` makes `selected` `true`, `left` again `false`, then `right` `true` and `right` `false`. `backspace` selects it, and `backspace` again empties `editor.images`.
- **Image refused.** `drive.sh keys ctrl-home` puts the caret in the title. The same action then gives `toast` `Move the caret into the note's body to add an image`. A file that is not an image gives `that file is not a supported image`.
- **Image entry points.** Not driven live: `/image` stops in a native file picker, paste reads the user's clipboard, and drop needs a mouse. Prove paste, drop, the size cap and a missing file with `--test images --test images_paste_drop`, and images in Markdown, Word, PDF and copy with `--test image_export` (all `-p duragon-app --features test-support`). Markdown import of images is `cargo test -p duragon-core --test export_images`. No test picks `/image` from the menu.
- **Persist.** `snapshot.notes[].title` is read from the library model after the write lands. `sqlite3` is not installed; if it is, `sqlite3 "$RUN/data/duragon.db" "select title from notes"` is a second view.
- **Copy and export.** Not driven live: copy overwrites the user's system clipboard and export stops in a native save dialog. Prove headless with `--test lifecycle` (`export_markdown_is_byte_equal_to_core_to_markdown`, `header_meta_updates_copy_note_and_import_markdown_work`) and `--test lifecycle_races` (`copy_holds_the_words_just_typed_as_markdownish_text`).
- **Proof.** `shot.sh editor-typed` shows the title in the heading style and the body below. `shot.sh editor-image-selected` shows the image with a ring around it. Save the before and after `snapshot` JSON next to it.

Proven live 2026-12-22: new note, title and body, image insert, select, step and delete, both image refusals, find bar open and close, just my words toggle. The headless suites above passed the same day.

## Gotchas

- Typing straight after `ctrl-n` drops the text. Wait first.
- The stored title of a new note is `""`. "Untitled" is only a display fallback.
- `ctrl-k` then typing a title and `enter` starts a note when nothing matches, and opens the match when one exists. See [notes sidebar](./notes-sidebar.md).
- Vim mode, math, code blocks, lists and the formatting chords (`editor/bindings.rs`) have headless tests only (`crates/app/tests/e4_editor_rules.rs`, `crates/app/tests/e6_vim.rs`, `crates/editor/tests/`). They are not mapped for live driving.

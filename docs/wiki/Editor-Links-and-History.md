# Editor, Links & History

## Rich-Text Editor

Duragon's editor (`crates/editor`) follows the ProseMirror document model with a calm, paper-like typography:

- **Slash commands (`/`)**: Type `/` at the start of a line to switch the block to text, a heading (levels 1 to 4), a bulleted or numbered list, a quote, a code block, or a divider.
- **Math (RaTeX)**: Write inline `$...$` or `\(...\)` and display `$$...$$` or `\[...\]` LaTeX. The editor renders it with RaTeX, and invalid LaTeX stays as red source text. Prices such as `$5 and $10` stay plain text. When *Explain symbols in formulas* is enabled, hover symbols in AI replies to see what they mean.
- **Code blocks**: Syntax-highlighted with syntect, with 37 common languages, auto-detection for unlabeled blocks, a language picker, and one-click copy.
- **Page width**: Drag the subtle handles on the left or right edge of the page to resize the writing column (double-click to reset).

## Note-to-Note `[[Links]]` & Backlinks

- Type `[[` anywhere in a note to open the inline note picker, filter by title, and press `Enter` or `Tab` to insert a quiet inline link.
- Clicking a link opens the target note.
- Target notes automatically display a **Mentioned in** footer listing every note that links to them, backed by an indexed `note_links` SQLite join table (`idx_note_links_to`) so lookups stay fast without scanning note bodies.
- **Token-efficient AI context:** When *Search my other notes in chat* is enabled, Duragon does **not** dump full linked notes into the prompt. Instead, it includes a compact index of up to 12 linked note titles and IDs so the AI can call `read_note(id)` only when it actually needs one.

## In-Note Find (`Ctrl+F`)

- Press `Ctrl+F` (`⌘F` on macOS) or `/` in Vim mode to open the floating find bar.
- Matches highlight in the page, with the active match marked and a counter (`1 / 4`).
- Press `Enter` / `Shift+Enter` (or `n` / `N` in Vim mode) to step through matches, and `Escape` to return focus to the editor.

## Per-Note Revision History

- Duragon automatically saves throttled snapshots (at most once every 3 minutes, deduplicated by `(title, doc_json)`, capped at 20 snapshots per note) in SQLite's `note_revisions` table.
- Click the **History** icon in the note header row to inspect earlier drafts side by side.
- Restoring any snapshot atomically snapshots your current draft first inside a single SQLite transaction, so every restore is reversible — even when restoring the 20th oldest snapshot at cap.
- Moving a note to Duragon's Trash and restoring it preserves its revision history.

## Markdown Import & Export

- **Single note export:** Click **Export** in the note header row to export as Markdown (preserving `[[Title]]` links), Word (`.docx`), or PDF (the PDF option opens the note in your browser's print dialog).
- **Folder export:** Open a folder's menu in the sidebar and choose **Export folder…** to export that folder and its subfolders as a directory tree of `.md` files.
- **Full notebook export & Markdown import:** Open the sidebar **Settings** menu for **Import Markdown…** (up to 5 MB UTF-8 files, safe link sanitization, round-trip formatting) and **Export all notes…**.
- Bulk export enforces canonical root containment, rejects symlinks, never overwrites pre-existing `.md` files (`create_new`), caps filenames to 180 UTF-8 bytes, and escapes Windows reserved device names.

### Images

Images in a note come along on every export and import.

- **Markdown export:** an image becomes `![alt](attachments/<hash>.<ext>)` and its file is copied into an `attachments/` folder next to the `.md` (made only when the note has images). **Export folder…** and **Export all notes…** write one `attachments/` folder at the top of the export, and each note links to it with a relative path (`../attachments/…` from a subfolder), so the links work wherever the note sits. A folder of yours named `attachments` is renamed to `attachments (2)`. An image whose file is missing is written as `[image: alt]` text instead of a dead link.
- **Markdown import:** a line that is only `![alt](path)` (or `![alt](<path with spaces>)`) becomes an image block when the path is a local PNG, JPEG, WebP or GIF, relative to the `.md` file or absolute, up to 20 MB. Remote (`http`, `https`, `data:`) images are never fetched, and a missing, unsupported or oversize file keeps the original Markdown line as text. An image in the middle of a paragraph also stays as text.
- **Word (`.docx`):** the picture is embedded, scaled to fit the page width. A missing file becomes an `[image: alt]` line.
- **PDF:** the print page shows the image at most as wide as the page. A missing file becomes `[image: alt]`.
- **Copy note, and the AI:** the clipboard text and everything the AI reads show an image as `[image: alt]`, because a link to a file on your disk would be dead elsewhere and not every model can see images. Write a useful alt text so the AI knows what the image shows.

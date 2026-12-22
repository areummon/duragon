# Duragon verification map

The maintained source for what to verify in Duragon and how. Read this, then the feature file. See `../SKILL.md` for launch, doctor, evidence and cleanup.

## Baseline preconditions

- Run `scripts/launch.sh` (add `--fake-claude` for AI features). It starts one instance on a fresh `/tmp/duragon-verify/<run>/data` dir.
- A fresh notebook holds one note, "Welcome to Duragon", with it open. One Mind, "Duragon".
- Run `scripts/doctor.sh` and require exit 0.
- Never drive an instance this run did not start, and never touch `~/.local/share/dev.duragon.app/`.

## Driving conventions

- Start each recipe from the baseline unless it says otherwise.
- `scripts/drive.sh` is `duragon-drive`. Prefer `keys` and `type`. `click` and `hover` do not work live yet, and `enter` or `space` cannot press a focused button (key-down only).
- Read state with `snapshot` fields, not pixels, then confirm with a screenshot.
- After a key that opens a surface or a note, wait about 0.5 s before typing.
- Check `layers` before each recipe. The desktop pointer can open the sidebar or a dialog in this window.
- Reset with `scripts/cleanup.sh` then `scripts/launch.sh` when a recipe needs the baseline again.

## Proof and skip reporting

- Evidence goes in `$RUN/evidence/` as `<feature-id>-<step>.png` and `.json`. Cleanup keeps it.
- Proof is the keystrokes sent, the `snapshot` fields before and after, and a `shot.sh` screenshot.
- Report an unreachable path with the attempted command and the unmet precondition. Do not call a skipped entry point verified through another path.
- Mouse-only entry points are verified headless, and the report says so.

## Feature entry contract

Each file has an H1, one paragraph, then the H2s `Sub-features`, `How to get to it (user POV)`, `Driving it with duragon-drive`, `Gotchas`.

## Features

- [Editor](./editor.md) covers new notes, titles, typing, images, find in note, just my words, copy and export.
- [Notes sidebar, find palette and trash](./notes-sidebar.md) covers the library, switching notes, the palette, delete and restore, history.
- [Inline replies and margin threads](./inline-replies.md) covers addressing Duragon in a line and Mind's margin questions.
- [Side chat](./side-chat.md) covers the chat panel.
- [Customize (settings)](./customize.md) covers the settings dialog and key rebinding.

# Notes sidebar, find palette and trash

The notebook is a list of notes and folders. A user switches notes from the left sidebar or the `Ctrl+K` find palette, deletes a note to the trash, restores it, and opens a note's history to restore an older revision.

## Sub-features

- `library-palette` find or start a note from `Ctrl+K`.
- `library-switch` open another note.
- `library-sidebar` the sidebar rows, folders, Trash and Settings entries.
- `library-trash` delete, then restore or permanently delete from Trash.
- `library-history` list and restore note revisions.

## How to get to it (user POV)

- `Ctrl+K`, then type to filter or start a note, arrows to move, `Enter` to pick.
- The hamburger at the top left opens the sidebar. It has Find, New note, All notes, New folder, Trash, Settings.
- The clock icon in the note header opens History.

## Driving it with duragon-drive

Preconditions: `launch.sh` run, `doctor.sh` exit 0, a second note exists (`keys ctrl-n`, wait, `type "Second note"`).

- **Palette switch.** `drive.sh keys ctrl-k`, wait 0.5 s, `drive.sh keys "down enter"`. `snapshot.open_note_title` changes to the other note.
- **Palette open by name.** `drive.sh keys ctrl-k`, `drive.sh type "Welcome"`, `drive.sh keys enter`. The existing note opens, `notes` stays at the same length.
- **Palette start.** `drive.sh keys ctrl-k`, `drive.sh type "Brand new"`, `drive.sh keys enter` with no match creates a note with that title. `notes` grows by one.
- **Switch by id.** `drive.sh action open_note '{"id":"<id from snapshot.notes>"}'`. This skips the UI, so use it only to set up state.
- **Sidebar, trash, history.** Mouse only. No live path. Prove them headless:
  `nix develop --command cargo test -p duragon-app --features test-support --test lifecycle -- --test-threads=1` (delete then restore from the trash dialog, history restore against a real database), plus `--test lifecycle_races` and `--test shell_polish`. Report them as headless-verified.
- **Proof.** Snapshots before and after, and `shot.sh library-palette` with the palette open.

Proven live 2026-12-15: palette switch by arrows and enter, palette open by name.

## Gotchas

- `click` is not wired in the live driver, so `SidebarTrash`, `SidebarRow(id)` and every `TestId` are headless-only.
- Palette `enter` with typed text and no match creates a note. A mistyped command like `trash` or `settings` becomes a note titled that. Delete it with a fresh run, not by hand.
- Deleting a note under test also writes `$RUN/data/.trash`. That is inside the temp dir and goes with cleanup.

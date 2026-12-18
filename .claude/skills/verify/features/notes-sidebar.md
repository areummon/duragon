# Notes sidebar, find palette and trash

The notebook is a list of notes and folders. A user switches notes from the left sidebar or the `Ctrl+K` find palette, deletes a note to the trash, restores it, and opens a note's history to restore an older revision.

## Sub-features

- `library-palette` find or start a note from `Ctrl+K`.
- `library-switch` open another note.
- `library-sidebar` the sidebar rows, folders, Trash and Settings entries.
- `library-trash` delete, then restore or permanently delete from Trash.
- `library-history` list and restore note revisions.

## How to get to it (user POV)

- `Ctrl+K`, then type to filter or start a note, arrows to move (they wrap), `Enter` to pick.
- The hamburger at the top left opens the sidebar. It has Find, New note, All notes, New folder, Trash, Settings.
- The clock icon in the note header opens History.

## Driving it with duragon-drive

Preconditions: `launch.sh` run, `doctor.sh` exit 0, a second note exists (`keys ctrl-n`, wait, `type "Second note"`).

- **Palette switch.** `drive.sh keys ctrl-k`, wait 0.5 s. `snapshot.layers` is `["modal:palette"]`. `drive.sh keys "down enter"`. `snapshot.open_note_title` changes to the other note.
- **Palette open by name.** `drive.sh keys ctrl-k`, `drive.sh type "Welcome"`, `drive.sh keys enter`. "Welcome to Duragon" opens (the match sits above the create row), and `notes` stays at the same length.
- **Palette start.** `drive.sh keys ctrl-k`, `drive.sh type "Brand new"`, `drive.sh keys enter` with no exact title match creates and opens a note with that title. `notes` grows by one and `layers` is `[]`.
- **Switch by id.** `drive.sh action open_note '{"id":"<id from snapshot.notes>"}'`. This skips the UI, so use it only to set up state.
- **Sidebar, trash, history.** Mouse only, with no chord and no palette command. No live path. Prove them headless:
  `nix develop --command cargo test -p duragon-app --features test-support --test lifecycle --test lifecycle_races --test shell --test shell_polish --test p2_focusnav -- --test-threads=1` (delete and restore from the trash dialog, history restore, folders, sidebar focus), and `nix develop --command cargo test -p duragon-core --test trash --test revisions` (permanent delete, revisions). Report them as headless-verified.
- **Proof.** Snapshots before and after, and `shot.sh library-palette` with the palette open.

Proven live 2026-12-17: palette switch by arrows and enter, open by name, start a new note. Headless suites above passed the same day.

## Gotchas

- `click` is not wired in the live driver, so `SidebarTrash`, `SidebarRow(id)` and every `TestId` are headless-only.
- The palette has no commands. `enter` with typed text and no match creates a note, so a mistyped `trash` or `settings` becomes a note titled that. Delete it with a fresh run, not by hand.
- Deleting a note writes `$RUN/data/.trash` only when the delete mode (Settings, General, Deleted notes) is Duragon's trash. The other mode sends it to the system trash, outside the temp dir.

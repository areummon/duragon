# Notes sidebar, find palette and trash

The notebook is a list of notes and folders. A user switches notes from the left sidebar or the `Ctrl+K` find palette, deletes a note to the trash, restores it, and opens a note's history to restore an older revision.

## Sub-features

- `library-palette` find or start a note from `Ctrl+K`.
- `library-switch` open another note.
- `library-sidebar` the sidebar rows, folders, Trash and Settings entries.
- `library-trash` delete, then restore or permanently delete from Trash.
- `library-history` list and restore note revisions.

## How to get to it (user POV)

- `Ctrl+K`, then type to filter or start a note, arrows to move (they wrap), `Enter` to pick. Matches come first and "New note: <text>" is the last row.
- The hamburger at the top left opens the sidebar, and the pointer at the left edge peeks it. It has Find, New note, All notes, New folder, Trash, Settings. Settings is a menu with Import Markdown, Export all notes, Customize, Providers and Minds among its items.
- The clock icon in the note header opens History.

## Driving it with duragon-drive

Preconditions: `launch.sh` run, `doctor.sh` exit 0, a second note exists (`keys ctrl-n`, wait, `type "Second note"`).

- **Palette switch.** `drive.sh keys ctrl-k`, wait 0.5 s. `snapshot.layers` is `["modal:palette"]`. `drive.sh keys "down enter"`. `snapshot.open_note_title` changes to the other note.
- **Palette open by name.** `drive.sh keys ctrl-k`, `drive.sh type "Welcome"`, `drive.sh keys enter`. "Welcome to Duragon" opens (the match sits above the create row), and `notes` stays at the same length.
- **Palette start.** `drive.sh keys ctrl-k`, wait, `drive.sh type "Zqx plan"`, wait 0.6 s for the search, `drive.sh keys enter`. With no match at all it creates and opens a note with that title. `notes` grows by one and `layers` is `[]`.
- **Palette match in the body.** Search covers body text too. Typing `body words` when "Second note" contains them, then `enter`, opens "Second note" and creates nothing.
- **Palette start despite a match.** Type `Second`, then `drive.sh keys "up enter"`. `up` wraps to the "New note" row, so a note titled `Second` is created.
- **Switch by id.** `drive.sh action open_note '{"id":"<id from snapshot.notes>"}'`. This skips the UI, so use it only to set up state.
- **Sidebar, trash, history.** No chord and no palette command. A user can also Tab to these controls and press Enter, but the driver sends no key-up, so there is no live path. Prove them headless:
  `nix develop --command cargo test -p duragon-app --features test-support --test lifecycle --test lifecycle_races --test shell --test shell_polish --test p2_focusnav -- --test-threads=1` (delete and restore from the trash dialog, history restore, folders, sidebar focus), and `nix develop --command cargo test -p duragon-core --test trash --test revisions` (permanent delete, revisions). Report them as headless-verified.
- **Proof.** Snapshots before and after, and `shot.sh library-palette` with the palette open.

Proven live 2026-12-22: palette switch by arrows and enter, body match, start a new note, `up` to the create row. Headless suites above passed the same day.

## Gotchas

- `click` is not wired in the live driver, so `SidebarTrash`, `SidebarRow(id)` and every `TestId` are headless-only.
- The palette has no commands. `enter` opens the first match, or creates a note when nothing matches, so a mistyped `trash` or `settings` can become a note titled that. Delete it with a fresh run, not by hand.
- Settings, General, Deleted notes has three modes. "Duragon's trash" (default) writes `$RUN/data/.trash`. "System trash" hands the file to the desktop's trash, outside the temp dir. "Delete for good" asks first and keeps nothing.
- Image files stay in `$RUN/data/attachments` after their note is deleted, even for good.

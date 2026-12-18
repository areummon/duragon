# Customize (settings)

The settings dialog has General (reading mode and pace, where questions appear, web search, deleted notes), Appearance, Keyboard (rebind any app chord), Providers, Minds, About you, Voice and Help.

## Sub-features

- `customize-open` open and close the dialog.
- `customize-general` reading mode, pace, where questions appear (Both margins, Right margin, Marks only), web search, deleted notes.
- `customize-keyboard` rebind, reset, conflict refusal.
- `customize-minds` create, edit, delete a Mind (in its own Mind dialog).
- `customize-providers` add and probe AI providers.

## How to get to it (user POV)

- `Ctrl+,` (it toggles), or Settings in the sidebar.
- Nav entries on the left of the dialog, by mouse or by `Tab` and Enter/Space.

## Driving it with duragon-drive

Preconditions: `launch.sh`, `doctor.sh` exit 0. No AI backend needed.

- **Open.** `drive.sh keys "ctrl-,"`, wait 0.6 s. `snapshot.layers` is `["modal:customize:general"]`. It always opens on General. Other pages show as `modal:customize:<appearance|keyboard|providers|minds|about|voice|help>`.
- **Proof.** `shot.sh customize-general` shows the dialog with the sidebar nav General, Appearance, Keyboard, Providers, Minds, About you, Voice, Help, and the Reading section.
- **Close.** `drive.sh keys escape`, or `drive.sh keys "ctrl-,"` again. `layers` is `[]`.
- **Focus.** `drive.sh keys tab` moves the focus ring through the dialog (six Tabs from open reach About you). Enter or Space does not press the focused item live: the driver sends key-down and GPUI presses on key-up. So the page stays General.
- **Section changes, toggles, rebinding.** Prove them headless with `nix develop --command cargo test -p duragon-app --features test-support --test settings_customize --test p2_customize -- --test-threads=1`, and Tab cycling with `--test p2_focusnav tab_goes_round_inside_customize`. A rebound chord is stored at `<data dir>/keymap.json`. Other settings are in the notebook database (`kv` table, key `settings`).

Proven live 2026-12-17: open with `ctrl-,`, toggle closed with `ctrl-,`, Tab focus ring, close with escape. Headless suites passed the same day.

## Gotchas

- `ctrl-,` is the default chord and is rebindable. Read the live chord in Keyboard settings.
- Escape works in steps: it first cancels a chord capture, the new-provider form, or an open picker, then closes the dialog.
- Live driving covers open, close and focus only. Pressing anything inside the dialog is headless.
- Settings persist in the temp data dir. A fresh run starts at defaults.

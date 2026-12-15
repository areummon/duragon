# Customize (settings)

The settings dialog has General (reading mode and pace, where questions appear, web search), Appearance, Keyboard (rebind any app chord), Providers, Minds, About you and Voice.

## Sub-features

- `customize-open` open and close the dialog.
- `customize-general` reading mode, pace, margin layout.
- `customize-keyboard` rebind, reset, conflict refusal.
- `customize-minds` create, edit, delete a Mind.
- `customize-providers` add and probe AI providers.

## How to get to it (user POV)

- `Ctrl+,`, or Settings in the sidebar.
- Nav entries on the left of the dialog.

## Driving it with duragon-drive

Preconditions: `launch.sh`, `doctor.sh` exit 0. No AI backend needed.

- **Open.** `drive.sh keys "ctrl-,"`, wait 0.6 s. `snapshot.layers` is `["modal:customize:general"]`.
- **Proof.** `shot.sh customize-general` shows the dialog with the sidebar nav General, Appearance, Keyboard, Providers, Minds, About you, Voice, Help, and the Reading section.
- **Close.** `drive.sh keys escape`. `layers` is `[]`.
- **Section changes, toggles, rebinding.** Mouse driven. Prove them headless with `cargo test -p duragon-app --features test-support --test settings_customize -- --test-threads=1` and `--test p2_customize`. A rebound chord is readable at `$RUN/data/keymap.json` after a headless run.

Proven live 2026-12-15: open with `ctrl-,`, screenshot, close with escape.

## Gotchas

- `ctrl-,` is the default chord and is rebindable. Read the live chord in Keyboard settings.
- Live driving covers only open and close. Everything inside the dialog needs a click.
- Settings persist in the notebook database in the temp data dir. A fresh run starts at defaults.

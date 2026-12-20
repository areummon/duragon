<div align="center">

# Duragon

**A quiet, local-first notebook where an AI mind reads along.**

[![Release](https://img.shields.io/github/v/release/areummon/duragon?style=flat-square)](https://github.com/areummon/duragon/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](LICENSE)
[![Platform: Linux | Windows | macOS](https://img.shields.io/badge/platform-Linux%20%7C%20Windows%20%7C%20macOS-lightgrey?style=flat-square)](#installation)

[Installation](#installation) · [Features](#features) · [Documentation](docs/wiki/Home.md) · [Building from source](#building-from-source) · [Contributing](#contributing)

![Duragon asking questions in the margin while you write](docs/demos/writing-and-margin.gif)

</div>

## About

Duragon is a distraction-free writing app with an AI companion that stays out of the way. While you write, it reads along in the background and leaves questions in the margin when a passage deserves a second look. Address it by name (`Duragon, …`) and it answers inline, or sketches a step-by-step diagram when a picture explains faster than prose.

Your notes stay on your machine in SQLite. Duragon works with the AI tools you already have: a logged-in CLI (Claude, Codex, Antigravity), an HTTP API key, or a local model through Ollama or llama.cpp. Speech-to-text and text-to-speech run fully offline.

## Features

- **Margin questions.** With *Thinks with you* on, Duragon reads each paragraph after you pause and surfaces questions beside the text without interrupting you.
- **Inline answers and sketches.** Write `Duragon, …` to get an answer or a hand-drawn diagram right under your line. A side chat is one keystroke away (`Ctrl+J`).
- **Custom Minds.** Give each note a brief (*Tell Duragon*) and create your own Minds.
- **Any model, per job.** Choose the model and thinking effort for each task across CLIs, HTTP APIs and local servers. Optional web search (Tavily, Brave, Exa, Firecrawl, Ollama) with an SSRF-safe fetcher.
- **A real editor.** Rich text, LaTeX math (rendered with RaTeX), highlighted code blocks, `[[note links]]` with backlinks, in-note find, revision history, and Markdown import and export.
- **Keyboard first.** Every shortcut can be rebound, and an optional Vim mode covers motions, operators, search and `g` chords.
- **Offline voice.** Local CPU transcription (NVIDIA Parakeet TDT 0.6B v2 or Whisper) and speech (Kokoro or speech-dispatcher).
- **Private by default.** Local SQLite storage, atomic writes, and *Veil*, which masks emails and API keys before anything leaves your machine.

<table>
<tr>
<td width="50%"><img src="docs/demos/links-and-find.gif" alt="Note links, backlinks and in-note find"><br><sub>Note links, backlinks and in-note find</sub></td>
<td width="50%"><img src="docs/demos/customize-and-history.gif" alt="Revision history and settings"><br><sub>Revision history, providers and keyboard settings</sub></td>
</tr>
</table>

## Installation

Download an archive from the [latest release](https://github.com/areummon/duragon/releases/latest). Each holds the `duragon` app and the `duragon-voice` helper.

| Platform | Archive |
| :--- | :--- |
| Linux (x86_64) | `duragon-<tag>-x86_64-unknown-linux-gnu.tar.gz` |
| Linux (ARM64) | `duragon-<tag>-aarch64-unknown-linux-gnu.tar.gz` |
| Linux (x86_64) | `Duragon-<tag>-x86_64.AppImage` |
| Linux (x86_64) | `Duragon-<tag>-x86_64.flatpak` |
| Windows (x64) | `duragon-<tag>-x86_64-pc-windows-msvc.zip` |
| macOS (Apple Silicon) | `duragon-<tag>-aarch64-apple-darwin.tar.gz` |
| macOS (Intel) | `duragon-<tag>-x86_64-apple-darwin.tar.gz` |

Unpack it and run `duragon`.

Coming soon: these commands will work once each package is published (see [`packaging/`](packaging/README.md)). None is published yet.

- Arch Linux (AUR): `yay -S duragon-bin`
- macOS (Homebrew): `brew install --cask areummon/tap/duragon`
- Windows (Scoop): `scoop bucket add areummon https://github.com/areummon/scoop-bucket`, then `scoop install duragon`
- Windows (winget): `winget install areummon.Duragon`

For the AppImage, run `chmod +x Duragon-<tag>-x86_64.AppImage`, then run it. For the Flatpak, run `flatpak install --user Duragon-<tag>-x86_64.flatpak`, then `flatpak run io.github.areummon.Duragon`. The Flatpak runs the `claude`, `codex` and `agy` CLIs, and a custom ACP command, on the host through `flatpak-spawn --host`, so they must be installed on the host and signed in there. This needs the `org.freedesktop.Flatpak` bus name, which the manifest grants and which Flatseal can revoke. Its data lives under `~/.var/app/io.github.areummon.Duragon/data/dev.duragon.app/`. Release 0.5.0 changed the Flatpak id from `dev.duragon.app` to `io.github.areummon.Duragon`. To keep notes from earlier Flatpaks, run `mkdir -p ~/.var/app/io.github.areummon.Duragon/data && mv ~/.var/app/dev.duragon.app/data/dev.duragon.app ~/.var/app/io.github.areummon.Duragon/data/` once, before the first launch of the new Flatpak. Notes with images open fine in 0.4.x but may show empty in the old 0.3.x (Tauri) builds, so do not downgrade past 0.4. The builds are unsigned, so Windows SmartScreen and macOS Gatekeeper warn on the first launch. On macOS, run `xattr -cr` on the unpacked files, or select **Open Anyway** in **System Settings**, **Privacy & Security**.

### AI backends and data

You need at least one AI backend:

- a logged-in CLI on your `PATH`: `claude`, `codex`, or `agy`;
- an HTTP API key, set in **Customize**, then **Providers**; or
- a local Ollama or llama.cpp server with an OpenAI-compatible API.

Duragon stores notes in `duragon.db` and voice models in `models/` next to it.

| Platform | Database path |
| :--- | :--- |
| Linux | `~/.local/share/dev.duragon.app/duragon.db` (set `XDG_DATA_HOME` to override) |
| macOS | `~/Library/Application Support/dev.duragon.app/duragon.db` |
| Windows | `%APPDATA%\dev.duragon.app\duragon.db` |

## Documentation

The [wiki](docs/wiki/Home.md) covers each part of the app in depth:

- [Minds and Reading](docs/wiki/Minds-and-Reading.md)
- [Providers and Web Search](docs/wiki/Providers-and-Web-Search.md)
- [Editor, Links and History](docs/wiki/Editor-Links-and-History.md)
- [Keyboard and Vim](docs/wiki/Keyboard-and-Vim.md)
- [Offline Voice](docs/wiki/Voice.md)
- [Architecture and Components](docs/wiki/Architecture-and-Components.md)

## Building from source

**Stack:** Rust, with a native [GPUI](https://www.gpui.rs) interface and SQLite storage.

Nix is the easiest path on Linux. You need [Nix](https://nixos.org/download) with flakes enabled. The dev shell provides Rust, the audio libraries and the Wayland, X11 and Vulkan libraries GPUI needs.

```sh
git clone https://github.com/areummon/duragon.git
cd duragon

# Build and run the app
nix develop -c cargo run -p duragon-app --bin duragon

# Build a release binary
nix develop -c cargo build --release -p duragon-app --bin duragon
./target/release/duragon
```

### Without Nix

Install [rustup](https://rustup.rs). `rust-toolchain.toml` pins the Rust version, and rustup installs it on the first build. Then install the system packages for your platform.

**Debian and Ubuntu** (CI's list, plus a C toolchain):

```sh
sudo apt-get install -y build-essential libasound2-dev libssl-dev pkg-config libwayland-dev libxkbcommon-x11-dev libxcb1-dev libx11-xcb-dev libvulkan-dev mesa-vulkan-drivers libfontconfig-dev
```

**Fedora:**

```sh
sudo dnf install gcc pkgconf-pkg-config alsa-lib-devel openssl-devel wayland-devel libxkbcommon-x11-devel libxcb-devel libX11-devel vulkan-loader-devel mesa-vulkan-drivers fontconfig-devel
```

**Arch:**

```sh
sudo pacman -S --needed base-devel pkgconf alsa-lib openssl wayland libxkbcommon-x11 libxcb libx11 vulkan-icd-loader fontconfig
```

On Arch, also install the Vulkan driver for your GPU (for example `vulkan-radeon`, `vulkan-intel` or `nvidia-utils`).

**macOS:** install the Xcode command line tools with `xcode-select --install`. Nothing else is needed.

**Windows:** install [Visual Studio Build Tools](https://visualstudio.microsoft.com/downloads/) with the "Desktop development with C++" workload. Nothing else is needed.

Then build and run:

```sh
cargo run -p duragon-app --bin duragon

# Release binary
cargo build --release -p duragon-app --bin duragon
./target/release/duragon
```

The voice helper is a separate binary. To build it, run `cargo build --release -p duragon-voice --bin duragon-voice`.

### Project layout

```
crates/app       The GPUI app: views, state, motion, theme
crates/core      Storage, AI providers, prompts, Minds
crates/editor    The note editor model: documents, commands, Vim
crates/voice     Offline speech-to-text and text-to-speech
packaging        Desktop entry and AppStream metadata
docs             Wiki and demo media
```

### Tests and checks

These are the commands CI runs:

```sh
cargo clippy --workspace --all-targets --features duragon-app/test-support -- -D warnings
cargo test --workspace --features duragon-app/test-support -- --test-threads=1
```

With Nix, prefix each with `nix develop -c`. The headless UI tests only run on Linux. On Windows and macOS, CI runs `cargo test -p duragon-core -p duragon-editor -p duragon-voice`.

- `cargo test -p duragon-voice --test real_models -- --ignored` downloads the voice models and runs a speak-then-transcribe round trip.
- `docs/demos/render.sh` rebuilds the README GIFs: the `demos` binary drives the app headless and a script assembles the frames with `gifski`.

## Contributing

Bug reports, ideas and pull requests are welcome. For anything larger than a small fix, please [open an issue](https://github.com/areummon/duragon/issues) first. See [CONTRIBUTING.md](CONTRIBUTING.md) for setup, checks and commit style. Report security problems as described in [SECURITY.md](SECURITY.md).

## Acknowledgments

Duragon is inspired by [Riddled](https://www.riddled.ai/). All code, art and copy are original.

## License

Released under the [MIT License](LICENSE).

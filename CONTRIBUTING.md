# Contributing to Duragon

Thanks for helping. Duragon is a one-person project, so small, focused changes are easiest to review.

## Reporting bugs and proposing features

Use the [issue forms](https://github.com/areummon/duragon/issues/new/choose). For a bug, include your version, install method and OS. For a feature, describe the problem first.

For anything bigger than a small fix, open an issue before you write code. We can agree on the approach, and you avoid work that does not fit.

Report security problems privately. See [SECURITY.md](SECURITY.md).

## Development setup

Follow [Building from source](README.md#building-from-source). It covers Nix and a plain Cargo setup on Linux, macOS and Windows.

## Checks before a pull request

Run what CI runs:

```sh
cargo clippy --workspace --all-targets --features duragon-app/test-support -- -D warnings
cargo test --workspace --features duragon-app/test-support -- --test-threads=1
cargo build --release -p duragon-app --bin duragon
```

With Nix, prefix each with `nix develop -c`. The headless UI tests only run on Linux. On Windows and macOS, CI runs `cargo test -p duragon-core -p duragon-editor -p duragon-voice`.

The voice tests that need real models are ignored by default. To run them, use `cargo test -p duragon-voice --test real_models -- --ignored`. This downloads the models.

## Commit messages

Use `type(scope): summary`: lowercase, no trailing period.

- Types: `fix`, `feat`, `perf`, `chore`, `test`, `docs`, `build`, `ci`.
- Scopes: `app`, `core`, `editor`, `voice`, `ui`, `ci`, or the area you touched.

Examples from the history:

```
fix(threads): anchor a question in the passage it was raised on
perf(voice): replace sleep loops with Condvar, bound TTS buffer, and cache VAD
docs(demos): show a real Opus drawing in the README GIFs
```

## Pull requests

- Keep one focused change per pull request.
- Say what changed and why.
- Link the issue if there is one.
- Update the docs if behavior changed.
- CI must pass.

## Where the code lives

```
crates/app       The GPUI app: views, state, motion, theme
crates/core      Storage, AI providers, prompts, Minds
crates/editor    The note editor model: documents, commands, Vim
crates/voice     Offline speech-to-text and text-to-speech
```

See [Architecture and Components](docs/wiki/Architecture-and-Components.md) for the full layout.

## License

By contributing, you agree that your contributions are licensed under the [MIT License](LICENSE).

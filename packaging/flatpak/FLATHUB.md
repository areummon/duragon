# Submitting to Flathub

The app id is `io.github.areummon.Duragon`. Flathub verifies `io.github.<user>` ids through the GitHub account, so no domain is needed.

## Why `--talk-name=org.freedesktop.Flatpak`

Duragon's AI backends are the `claude`, `codex` and `agy` command line tools, or a custom ACP command, which the user installs and signs in on the host. Inside the sandbox they do not exist, and they hold the user's logins, so Duragon cannot bundle them. `crates/core/src/host.rs` is the one place that launches an external program. In a Flatpak it runs the program on the host with `flatpak-spawn --host`, and that needs this bus permission. It also starts `duragon --notes-mcp` through `flatpak run` for the CLI to read notes.

The permission is the reason for the linter warning `finish-args-flatpak-spawn-access`. Request an exception in the submission PR with this text. The app works without it, but the AI backends other than HTTP APIs and a local Ollama server stop working. Flatseal can revoke it.

Other permissions: `--share=network` for HTTP providers, Ollama and model downloads, `--socket=pulseaudio` for dictation, `--device=dri` for the GPU renderer, `--filesystem=xdg-documents` for files the user opens or exports from Documents.

## Build-time downloads

The build is offline. Every download is a declared source with a checksum.

- Crates: `cargo-sources.json`, generated from `Cargo.lock` by `flatpak-cargo-generator.py`.
- The `sherpa-onnx-sys` build script downloads the prebuilt static libraries of sherpa-onnx. The manifest fetches the archive per architecture and points `SHERPA_ONNX_ARCHIVE_DIR` at it. Update both archives and checksums when the `sherpa-onnx` crate version changes.
- `gpui-pre` and `cosmic-text` are vendored under `third_party/`, and `Cargo.lock` has no git dependencies.

Regenerate the crate sources after any dependency change:

```sh
curl -fsSLO https://raw.githubusercontent.com/flatpak/flatpak-builder-tools/master/cargo/flatpak-cargo-generator.py
python3 flatpak-cargo-generator.py Cargo.lock -o packaging/flatpak/cargo-sources.json
```

The script needs `aiohttp` and `tomlkit`.

## Steps

1. Release a version that contains `packaging/flatpak/`, `packaging/linux/io.github.areummon.Duragon.*` and the screenshots. Tag `vX.Y.Z` is the first release with these files. Releases up to 0.4.1 do not have them.
2. In the metainfo, point the three screenshot URLs at the tag instead of `master`, and add the release entry.
3. Copy `io.github.areummon.Duragon.yml` and `cargo-sources.json` to a new directory. In the manifest, replace the `type: dir` source with:

   ```yaml
   - type: git
     url: https://github.com/areummon/duragon.git
     tag: vX.Y.Z
     commit: <full commit sha of the tag>
   ```

4. Test locally: `flatpak-builder --user --install --force-clean build-dir io.github.areummon.Duragon.yml`, then `flatpak run io.github.areummon.Duragon`.
5. Lint: `flatpak run --command=flatpak-builder-lint org.flatpak.Builder manifest io.github.areummon.Duragon.yml` and `... appstream <metainfo file>`. Expect only the `finish-args-flatpak-spawn-access` finding.
6. Fork `github.com/flathub/flathub`, branch from `new-pr`, add the manifest and `cargo-sources.json` at the repo root, and open a PR against `new-pr` titled `Add io.github.areummon.Duragon`. Fill in the PR template and explain the `flatpak-spawn` permission as above.
7. After approval, Flathub creates `github.com/flathub/io.github.areummon.Duragon`. Later releases are PRs there that bump the tag, commit and `cargo-sources.json`.

## Data

Native installs keep notes in `~/.local/share/dev.duragon.app/`, a directory name that is independent of the desktop id. The Flatpak keeps them in `~/.var/app/io.github.areummon.Duragon/data/dev.duragon.app/`. Earlier Flatpak builds used the id `dev.duragon.app`, and the new sandbox cannot read the old directory. The README gives the one-line move.

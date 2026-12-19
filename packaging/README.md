# Package manager manifests

Each manifest installs the binaries from a GitHub release archive. `update-manifests.sh` rewrites the version and checksums, and you then publish each result to its own index.

## After each release

1. Wait for the release workflow to finish, so all archives exist.
2. Run `packaging/update-manifests.sh vX.Y.Z`. It needs `gh`, `curl`, `perl` and `sha256sum`. It is safe to rerun. An archive missing from the release keeps `PLACEHOLDER_SHA256`.
3. Commit the changes, then publish each manifest as below.

## Publishing

| Manager | Manifest | Where it goes |
| :--- | :--- | :--- |
| AUR | `aur/PKGBUILD`, `aur/.SRCINFO` | Push both files to `ssh://aur@aur.archlinux.org/duragon-bin.git`. Needs an AUR account with your SSH key. |
| Homebrew | `homebrew/duragon.rb` | Copy to `Casks/duragon.rb` in your tap `areummon/homebrew-tap`. Users run `brew install --cask areummon/tap/duragon`. The main homebrew-cask repo rejects unsigned apps. |
| Scoop | `scoop/duragon.json` | Copy to `bucket/duragon.json` in a bucket repo such as `areummon/scoop-bucket`. Users run `scoop bucket add areummon https://github.com/areummon/scoop-bucket`, then `scoop install duragon`. |
| winget | `winget/*.yaml` | Copy to `manifests/a/areummon/Duragon/X.Y.Z/` in a fork of `microsoft/winget-pkgs` and open a PR. Check it first with `winget validate`. |
| Flatpak / Flathub | `flatpak/io.github.areummon.Duragon.yml`, `flatpak/cargo-sources.json` | Built from source. See `flatpak/FLATHUB.md`. |

## Notes

- `flatpak/cargo-sources.json` is generated from `Cargo.lock`. Regenerate it whenever dependencies change (see `flatpak/FLATHUB.md`).
- The release archives hold only `duragon` and `duragon-voice`. The AUR package fetches the desktop file and icons from the tagged source.
- Release builds are unsigned. The cask clears the macOS quarantine flag after install. Scoop and winget installs still trigger SmartScreen on first launch.
- The AUR package depends on the shared libraries the binary links at run time. The release workflow builds on Ubuntu 22.04, so the binaries need glibc 2.35 or newer.
- The macOS Intel and Linux ARM archives first appear in the next release. Until then their checksums are placeholders. Do not publish the AUR `aarch64` source or the cask before that release exists.

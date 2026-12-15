#!/usr/bin/env bash
# Re-vendor the pristine gpui-pre crates from the cargo registry, strip
# examples/tests/benches, then apply third_party/patches/*.patch in order.
# Run from anywhere. Needs `cargo` (run inside `nix develop`) and `patch`.
#
# Bumping gpui-pre: change VERSION, run this script, fix patches that no longer
# apply, and regenerate them with:  third_party/reapply.sh --pristine DIR
# then `diff -ruN DIR/<crate> third_party/<crate>` per crate (paths a/ b/ relative to the crate dir).
set -euo pipefail
VERSION=0.3.15
CRATES="gpui-pre gpui-pre-wgpu gpui-pre-linux gpui-pre-macos gpui-pre-windows"
COSMIC_VERSION=0.19.0
HERE="$(cd "$(dirname "$0")" && pwd)"

registry_src() {
  local d
  d=$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/gpui-pre-$VERSION 2>/dev/null | head -1 || true)
  if [ -z "$d" ] || [ ! -d "$(dirname "$d")/cosmic-text-$COSMIC_VERSION" ]; then
    (cd "$HERE/.." && cargo fetch --locked >&2)
    d=$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/gpui-pre-$VERSION | head -1)
  fi
  dirname "$d"
}

strip_crate_toml() {
  # drop the [[example]]/[[test]]/[[bench]] tables whose files were stripped
  awk '/^\[\[(example|test|bench)\]\]/{skip=1;next} /^\[/{skip=0} !skip' \
    "$1/Cargo.toml" > "$1/Cargo.toml.new" && mv "$1/Cargo.toml.new" "$1/Cargo.toml"
  rm -f "$1/Cargo.toml.orig" "$1/Cargo.lock"
}

vendor_pristine() { # $1 = destination dir
  local dest=$1 src c
  src=$(registry_src)
  mkdir -p "$dest"
  for c in $CRATES; do
    rm -rf "$dest/$c"
    cp -r "$src/$c-$VERSION" "$dest/$c"
    rm -rf "$dest/$c"/{examples,tests,benches,docs,.cargo-ok,.cargo_vcs_info.json}
    strip_crate_toml "$dest/$c"
  done
  rm -rf "$dest/cosmic-text"
  cp -r "$src/cosmic-text-$COSMIC_VERSION" "$dest/cosmic-text"
  rm -rf "$dest/cosmic-text"/{examples,tests,benches,docs,fonts,sample,screenshots,.github,.gitattributes,.gitignore,deny.toml,.cargo-ok,.cargo_vcs_info.json}
  rm -f "$dest/cosmic-text"/*.sh
  strip_crate_toml "$dest/cosmic-text"
}

if [ "${1:-}" = "--pristine" ]; then vendor_pristine "$2"; exit 0; fi

for c in $CRATES cosmic-text; do rm -rf "$HERE/$c"; done
vendor_pristine "$HERE"
for p in "$HERE"/patches/*.patch; do
  echo "apply $(basename "$p")" >&2
  # each patch is rooted at the repo's third_party/ directory
  (cd "$HERE" && patch -p1 --no-backup-if-mismatch -s < "$p")
done

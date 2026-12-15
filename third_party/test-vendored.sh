#!/usr/bin/env bash
# Compiles and runs the vendored crates' own unit tests, which reapply.sh strips the inputs for.
# Usage: nix develop -c third_party/test-vendored.sh [cargo test filter...]
# Works in a scratch dir, so third_party stays untouched. Sets up the stubs the pristine tests need:
# examples/image, two placeholder fonts, no #[perf] macro, no property_test.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/.." && pwd)"
W="${TEST_VENDORED_DIR:-$(mktemp -d)/w}"  # assets/ sits beside it: svg_renderer includes ../../../assets
mkdir -p "$W"
for c in gpui-pre gpui-pre-linux gpui-pre-macos gpui-pre-wgpu gpui-pre-windows cosmic-text; do
  rm -rf "$W/$c"; cp -r "$HERE/$c" "$W/$c"
done
cp "$ROOT/Cargo.lock" "$W/Cargo.lock"
awk '/^\[dev-dependencies/{skip=1;next} /^\[/{skip=0} !skip' "$W/cosmic-text/Cargo.toml" > "$W/ct.new" && mv "$W/ct.new" "$W/cosmic-text/Cargo.toml"
cat > "$W/Cargo.toml" <<'TOML'
[workspace]
resolver = "2"
members = ["gpui-pre", "cosmic-text"]

[patch.crates-io]
gpui-pre = { path = "gpui-pre" }
gpui-pre-wgpu = { path = "gpui-pre-wgpu" }
gpui-pre-linux = { path = "gpui-pre-linux" }
gpui-pre-macos = { path = "gpui-pre-macos" }
gpui-pre-windows = { path = "gpui-pre-windows" }
TOML
SRC=$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/gpui-pre-0.3.15 | head -1)
mkdir -p "$W/gpui-pre/examples" "$W/../assets/fonts/ibm-plex-sans" "$W/../assets/fonts/lilex"
cp -r "$SRC/examples/image" "$W/gpui-pre/examples/"
FONT=$(ls "$ROOT"/crates/app/assets/fonts/static/*.ttf | head -1)
cp "$FONT" "$W/../assets/fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf"
cp "$FONT" "$W/../assets/fonts/lilex/Lilex-Regular.ttf"
sed -i '/use util_macros::perf;/d; /^ *#\[perf\]$/d' "$W/gpui-pre/src/style.rs"
perl -0pi -e 's/#\[gpui::property_test\(config = ProptestConfig \{.*?\}\)\]/#[allow(dead_code)]/s' "$W/gpui-pre/src/randomized_element_tree.rs"
cd "$W"
cargo test -p gpui-pre --features test-support --lib -- "${@:-text_system::}"
cargo test -p cosmic-text --lib --offline

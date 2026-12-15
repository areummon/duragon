#!/usr/bin/env bash
# Rebuilds the README demo GIFs from the headless app. No window opens and no model is called:
# `demos` drives the real app on a test clock, seeds the AI side (margin question, inline answer,
# sketch) into state, and writes one PNG per 1/15 s; gifski assembles them.
#
#   docs/demos/render.sh [journey]     journey: writing-and-margin | links-and-find | customize-and-history
set -euo pipefail
cd "$(dirname "$0")/../.."
frames="${FRAMES_DIR:-$(mktemp -d)}"
nix develop --command cargo run -p duragon-app --features test-support --bin demos -- --out "$frames" ${1:+"$1"}
for dir in "$frames"/*/; do
  name=$(basename "$dir")
  nix shell nixpkgs#gifski --command gifski --fps 15 --quality 90 --width 1024 --output "docs/demos/$name.gif" "$dir"*.png
  echo "docs/demos/$name.gif $(du -h "docs/demos/$name.gif" | cut -f1)"
done

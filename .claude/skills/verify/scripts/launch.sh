#!/usr/bin/env bash
# Build and start a driver-enabled duragon on a fresh data dir. Prints the run dir; state lands in $RUN/env.
# Usage: launch.sh [--fake-claude] [RUN_DIR]
set -euo pipefail
FAKE=0
if [ "${1:-}" = "--fake-claude" ]; then FAKE=1; shift; fi
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(git -C "$HERE" rev-parse --show-toplevel)
RUN=${1:-/tmp/duragon-verify/$(date +%Y%m%d-%H%M%S)-$$}
mkdir -p "$RUN/evidence" "$RUN/data"
cd "$ROOT"
nix develop --command cargo build -p duragon-app --features driver --bin duragon --bin duragon-drive >"$RUN/build.log" 2>&1 \
  || { tail -20 "$RUN/build.log"; exit 1; }
LD=$(nix develop --command sh -c 'echo $LD_LIBRARY_PATH')
CLAUDE_ENV=()
if [ "$FAKE" = 1 ]; then
  cp "$HERE/fake-claude.sh" "$RUN/claude" && chmod +x "$RUN/claude"
  CLAUDE_ENV=(DURAGON_CLAUDE_BIN="$RUN/claude")
fi
SOCK="$RUN/driver.sock"
env LD_LIBRARY_PATH="$LD" DURAGON_DRIVER="$SOCK" "${CLAUDE_ENV[@]}" \
  setsid "$ROOT/target/debug/duragon" --data-dir "$RUN/data" >"$RUN/app.log" 2>&1 &
PID=$!
printf 'RUN=%s\nSOCK=%s\nPID=%s\nROOT=%s\n' "$RUN" "$SOCK" "$PID" "$ROOT" >"$RUN/env"
ln -sfn "$RUN" /tmp/duragon-verify/current 2>/dev/null || { mkdir -p /tmp/duragon-verify; ln -sfn "$RUN" /tmp/duragon-verify/current; }
for _ in $(seq 40); do [ -S "$SOCK" ] && break; sleep 0.25; done
# A timed-out wait prints "held": false and still exits 0, so read the answer.
READY=$(timeout 20 "$ROOT/target/debug/duragon-drive" --socket "$SOCK" wait ready 15000 2>&1 || true)
[[ "$READY" == *'"held": true'* ]] \
  || { echo "not ready; see $RUN/app.log" >&2; bash "$HERE/cleanup.sh" "$RUN" >&2; exit 1; }
echo "$RUN"

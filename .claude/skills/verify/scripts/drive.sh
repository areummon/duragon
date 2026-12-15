#!/usr/bin/env bash
# duragon-drive against the current run: drive.sh snapshot | keys "ctrl-n" | type "text" | wait ready 5000 | action open_note '{"id":"..."}'
set -euo pipefail
RUN_LINK=${DURAGON_VERIFY_RUN:-/tmp/duragon-verify/current}
. "$RUN_LINK/env"
exec "$ROOT/target/debug/duragon-drive" --socket "$SOCK" "$@"

#!/usr/bin/env bash
# Stop only the instance this run started, delete its data dir and socket. Keeps $RUN/evidence and logs.
set -uo pipefail
RUN_LINK=${1:-${DURAGON_VERIFY_RUN:-/tmp/duragon-verify/current}}
[ -f "$RUN_LINK/env" ] || exit 0
. "$RUN_LINK/env"
EXE=$(readlink "/proc/$PID/exe" 2>/dev/null || true)
EXE=${EXE% (deleted)}  # a later cargo build replaces the file; the process is still ours
STATE="pid $PID was not running as this checkout's duragon"
if [ "$EXE" = "$ROOT/target/debug/duragon" ]; then
  kill "$PID" 2>/dev/null
  for _ in $(seq 20); do kill -0 "$PID" 2>/dev/null || break; sleep 0.25; done
  STATE="stopped pid $PID"
fi
case "$RUN" in /tmp/duragon-verify/*) rm -rf "$RUN/data" "$SOCK";; esac
kill -0 "$PID" 2>/dev/null && [ "$EXE" = "$ROOT/target/debug/duragon" ] && { echo "FAIL pid $PID is still running" >&2; exit 1; }
echo "$STATE; evidence kept in $RUN/evidence"

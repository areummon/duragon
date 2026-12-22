#!/usr/bin/env bash
# Read-only: is this run's instance alive, ours, on a fresh data dir, and ready? Exit 0 only if all hold.
set -uo pipefail
RUN_LINK=${DURAGON_VERIFY_RUN:-/tmp/duragon-verify/current}
[ -f "$RUN_LINK/env" ] || { echo "FAIL no run at $RUN_LINK (run launch.sh)"; exit 1; }
. "$RUN_LINK/env"
fail=0
if kill -0 "$PID" 2>/dev/null; then echo "ok   pid $PID alive"; else echo "FAIL pid $PID not running"; fail=1; fi
EXE=$(readlink "/proc/$PID/exe" 2>/dev/null || true)
EXE=${EXE% (deleted)}  # a later cargo build replaces the file; the process is still ours
[ "$EXE" = "$ROOT/target/debug/duragon" ] && echo "ok   binary $EXE" || { echo "FAIL binary is '$EXE', want $ROOT/target/debug/duragon"; fail=1; }
case "$RUN" in /tmp/duragon-verify/*) echo "ok   data dir $RUN/data (temp)";; *) echo "FAIL run dir outside /tmp/duragon-verify"; fail=1;; esac
[ -S "$SOCK" ] && echo "ok   socket $SOCK" || { echo "FAIL no socket"; fail=1; }
# A timed-out wait prints "held": false and still exits 0, so read the answer. `timeout` covers a wedged app that never answers.
OUT=$(timeout 10 "$ROOT/target/debug/duragon-drive" --socket "$SOCK" wait ready 3000 2>&1)
case "$OUT" in *'"held": true'*) echo "ok   ready";; *) echo "FAIL not ready: ${OUT:-no answer in 10 s}"; fail=1;; esac
DB=$(timeout 10 "$ROOT/target/debug/duragon-drive" --socket "$SOCK" snapshot 2>/dev/null | grep -m1 '"failure"' || true)
echo "info $DB"
exit $fail

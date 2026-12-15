#!/usr/bin/env bash
# Read-only: is this run's instance alive, ours, on a fresh data dir, and ready? Exit 0 only if all hold.
set -uo pipefail
RUN_LINK=${DURAGON_VERIFY_RUN:-/tmp/duragon-verify/current}
[ -f "$RUN_LINK/env" ] || { echo "FAIL no run at $RUN_LINK (run launch.sh)"; exit 1; }
. "$RUN_LINK/env"
fail=0
if kill -0 "$PID" 2>/dev/null; then echo "ok   pid $PID alive"; else echo "FAIL pid $PID not running"; fail=1; fi
EXE=$(readlink "/proc/$PID/exe" 2>/dev/null || true)
[ "$EXE" = "$ROOT/target/debug/duragon" ] && echo "ok   binary $EXE" || { echo "FAIL binary is '$EXE', want $ROOT/target/debug/duragon"; fail=1; }
case "$RUN" in /tmp/duragon-verify/*) echo "ok   data dir $RUN/data (temp)";; *) echo "FAIL run dir outside /tmp/duragon-verify"; fail=1;; esac
[ -S "$SOCK" ] && echo "ok   socket $SOCK" || { echo "FAIL no socket"; fail=1; }
OUT=$("$ROOT/target/debug/duragon-drive" --socket "$SOCK" wait ready 3000 2>&1) && echo "ok   ready: $(echo $OUT | tr -d '\n ')" || { echo "FAIL not ready: $OUT"; fail=1; }
DB=$("$ROOT/target/debug/duragon-drive" --socket "$SOCK" snapshot 2>/dev/null | grep -m1 '"failure"' || true)
echo "info $DB"
exit $fail

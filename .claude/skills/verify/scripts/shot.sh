#!/usr/bin/env bash
# Screenshot only this run's window (found by PID via hyprctl) into $RUN/evidence/<name>.png. Prints the path.
# Needs Hyprland and the window visible on the active workspace. Usage: shot.sh <name>
set -euo pipefail
NAME=${1:?name}
RUN_LINK=${DURAGON_VERIFY_RUN:-/tmp/duragon-verify/current}
. "$RUN_LINK/env"
GEO=$(hyprctl clients | awk -v pid="$PID" 'function flush(){ if (p == pid && a != "") { split(a,A,","); split(s,S,","); printf "%s,%s %sx%s", A[1],A[2],S[1],S[2] } } /^Window/ { flush(); p=""; a=""; s="" } /^\tat:/ { a=$2 } /^\tsize:/ { s=$2 } /^\tpid:/ { p=$2 } END { flush() }')
[ -n "$GEO" ] || { echo "window of pid $PID not found by hyprctl" >&2; exit 1; }
GRIM=$(command -v grim || ls -d /nix/store/*-grim-*/bin/grim | head -1)
OUT="$RUN/evidence/$NAME.png"
sleep 0.4
"$GRIM" -g "$GEO" "$OUT"
echo "$OUT"

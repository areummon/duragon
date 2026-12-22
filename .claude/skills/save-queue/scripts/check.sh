#!/usr/bin/env bash
# Model-checks the save queue with everystate (pinned; no Java).
#   check.sh                 the code as it is (model/SaveQueue.cfg)
#   check.sh mutations       each deliberate break must be caught (model/SaveQueue.<mutation>.cfg)
#   check.sh <file.cfg>      one config, from model/ or a path
# Prints the verdict and, on a failure, the shortest trace with only the variables that change per step.
# Exit: 0 nothing found, 12 an invariant broke, 13 a property broke, 1 a mutation went uncaught, other: tool error.
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
MODEL="$HERE/../model"
# --prefer-offline: once downloaded, a run needs no network. Without it npx asks the registry every time and can hang.
ES=(npx -y --prefer-offline everystate@0.4.13)

run() {
  local cfg=$1
  echo "== $(basename "$cfg")"
  (cd "$MODEL" && "${ES[@]}" -workers auto -json -config "$cfg" SaveQueue.tla) | node "$HERE/trace.mjs"
  return "${PIPESTATUS[0]}"
}

case "${1:-}" in
  "") run "$MODEL/SaveQueue.cfg" ;;
  mutations)
    bad=0
    for cfg in "$MODEL"/SaveQueue.*.cfg; do
      run "$cfg"; code=$?
      if [ "$code" -eq 12 ] || [ "$code" -eq 13 ]; then echo "caught"; else echo "NOT CAUGHT (exit $code)"; bad=1; fi
    done
    exit $bad ;;
  *) cfg=$1; [ -f "$cfg" ] || cfg="$MODEL/$1"; run "$(cd "$(dirname "$cfg")" && pwd)/$(basename "$cfg")" ;;
esac

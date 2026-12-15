#!/bin/sh
# Stand-in for the `claude` CLI (DURAGON_CLAUDE_BIN). Reads stdin, logs the call, answers the canned
# "reply" shape the addressed-line path expects. Not a model: every AI call gets this one answer.
cat >> "$0.stdin"
echo call >> "$0.calls"
cat <<'JSON'
{"type":"result","is_error":false,"result":"","structured_output":{"message":"A monad sequences computations that carry context.","draw":false,"sources":[],"symbols":[]}}
JSON

#!/bin/sh
# Stand-in for the `claude` CLI (DURAGON_CLAUDE_BIN). Reads stdin, logs the call, and answers one canned
# structured_output that parses as every shape core reads: SayOut (addressed line, chat), ReadOut (margin
# question: said, kind, quote) and AskOut (Ctrl+Enter on a selection: quote). The quote is "monad", so a
# margin question only lands on a line that contains that word. Not a model: every AI call gets this one answer.
cat >> "$0.stdin"
echo call >> "$0.calls"
cat <<'JSON'
{"type":"result","is_error":false,"result":"","structured_output":{"said":true,"kind":"question","quote":"monad","message":"A monad sequences computations that carry context.","drawing":false,"sources":[],"symbols":[]}}
JSON

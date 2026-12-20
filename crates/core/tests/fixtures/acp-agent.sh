#!/bin/sh
# A fake ACP agent: `acp-agent.sh <dir>`. Sends each line of <dir>/asks during the prompt, keeps the replies.
out=$1
read -r first; printf '%s\n' "$first" > "$1/initialize"
if [ -f "$out/image" ]; then
  printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{\"promptCapabilities\":{\"image\":$(cat "$out/image")}}}}"
else
  printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
fi
read -r line
printf '%s\n' "$line" > "$out/session-new"
pwd > "$out/cwd"
ls -A > "$out/ls"
(stat -c %a . 2>/dev/null || stat -f %Lp .) > "$out/mode"
[ -f .agents/hooks.json ] && cp .agents/hooks.json "$out/hooks"
[ -f "$out/linger" ] && sleep 30 > /dev/null &
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s1"}}'
read -r prompt
printf '%s\n' "$prompt" > "$out/prompt"
touch "$out/left-behind" left-behind
[ -f "$out/hang" ] && exec sleep 30
while read -r ask <&3; do
  printf '%s\n' "$ask"
  read -r reply
  printf '%s\n' "$reply" >> "$out/replies"
done 3< "$out/asks"
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"{\"said\":true}"}}}}'
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'

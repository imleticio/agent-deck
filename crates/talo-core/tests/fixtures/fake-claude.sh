#!/bin/sh
# A stand-in for Claude Code 2.1 in `--print` mode with `stream-json`, after recorded traffic.
# It keeps its log and its "sessions" next to itself. What it does depends on words in the prompt.
here=$(dirname "$0")
case "$1" in
--version) [ -e "$here/slow" ] && { echo $$ >>"$here/pids"; exec sleep 600; }
    [ -e "$here/broken" ] && exit 1; echo "2.1.352 (Claude Code)"; exit 0 ;;
auth) if [ -e "$here/signed-out" ]; then echo '{"loggedIn": false}'; exit 1; fi
    echo '{"loggedIn": true}'; exit 0 ;;
esac

echo "args $*" >>"$here/log"
echo "cwd $(pwd -P)" >>"$here/log"
echo "env ${CLAUDECODE:-none} ${CLAUDE_CODE_DISABLE_BACKGROUND_TASKS:-none}" >>"$here/log"
while [ $# -gt 0 ]; do
    case "$1" in
    --resume) session=$2; [ -e "$here/session-$2" ] || {
        echo "{\"type\":\"result\",\"subtype\":\"error_during_execution\",\"is_error\":true,\"errors\":[\"No conversation found with session ID: $2\"],\"startup_failure_reason\":\"resume_target_not_found\"}"
        exit 1
    } ;;
    --session-id) session=$2; [ -e "$here/session-$2" ] && { echo "Session ID $2 is already in use." >&2; exit 1; } ;;
    esac
    shift
done

echo $$ >>"$here/pids"
# Never reads what it is sent.
[ -e "$here/blocked" ] && {
    sh -c 'trap "" HUP INT TERM; exec sleep 600' &
    echo $! >>"$here/pids"
    wait
}
say() { printf '%s\n' "$1"; }
read -r initialize
read -r prompt
say "$prompt" >>"$here/prompts"
say '{"type":"control_response","response":{"subtype":"success","request_id":"initialize","response":{}}}'
case "$prompt" in *muere*) echo "se rompió algo" >&2; exit 3 ;; esac
touch "$here/session-$session"
say '{"type":"system","subtype":"init","model":"claude-opus-5-5"}'

# A command that does not listen to a polite stop, and keeps the output open.
case "$prompt" in *terco*)
    sh -c 'trap "" HUP INT TERM; exec sleep 600' &
    echo $! >>"$here/pids" ;;
esac

message=0
text() { # one streamed message per call, as two deltas
    message=$((message + 1))
    say "{\"type\":\"stream_event\",\"parent_tool_use_id\":null,\"event\":{\"type\":\"message_start\",\"message\":{\"id\":\"msg_$message\"}}}"
    say "{\"type\":\"stream_event\",\"parent_tool_use_id\":null,\"event\":{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"$1\"}}}"
    say "{\"type\":\"stream_event\",\"parent_tool_use_id\":null,\"event\":{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"$2\"}}}"
    say "{\"type\":\"assistant\",\"parent_tool_use_id\":null,\"message\":{\"id\":\"msg_$message\",\"content\":[{\"type\":\"text\",\"text\":\"$1$2\"}]}}"
}
use() { # id, tool name, input
    say "{\"type\":\"assistant\",\"parent_tool_use_id\":null,\"message\":{\"id\":\"msg_$1\",\"content\":[{\"type\":\"tool_use\",\"id\":\"$1\",\"name\":\"$2\",\"input\":$3}]}}"
}
result() { # id, is_error
    say "{\"type\":\"user\",\"parent_tool_use_id\":null,\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"$1\",\"content\":\"salida\",\"is_error\":$2}]}}"
}
ask() { # id, tool name, input, extra fields; the answer is left in $answer
    use "$1" "$2" "$3"
    say "{\"type\":\"control_request\",\"request_id\":\"req_$1\",\"request\":{\"subtype\":\"can_use_tool\",\"tool_name\":\"$2\",\"input\":$3$4}}"
    read -r answer
    say "$answer" >>"$here/answers"
    case "$answer" in
    *'"behavior":"allow"'*) result "$1" false; outcome=permitido ;;
    *interrupt*) say '{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["interrupted"]}'; exit 1 ;;
    *) result "$1" true; outcome=negado ;;
    esac
}

case "$prompt" in
*permiso*)
    text "Voy a " "probar."
    ask toolu_1 Bash '{"command":"touch a.txt && echo ok","description":"Crear"}' ''
    text "" "$outcome" ;;
*edita:*)
    path=$(printf '%s' "$prompt" | sed 's/.*edita:\([^"]*\)".*/\1/')
    ask toolu_1 Write "{\"file_path\":\"$path\",\"content\":\"x\"}" ''
    text "" "$outcome" ;;
*reemplaza*)
    ask toolu_1 Edit '{"file_path":"/etc/hosts","old_string":"uno\ndos","new_string":"tres","replace_all":true}' ''
    text "" "$outcome" ;;
*cuaderno*)
    ask toolu_1 NotebookEdit '{"notebook_path":"/tmp/a.ipynb","new_source":"print(1)"}' ''
    text "" "$outcome" ;;
*externa*)
    ask toolu_1 mcp__web__post "{\"body\":\"$(printf '%09000d' 0)FIN\"}" ''
    text "" "$outcome" ;;
*sensible*)
    ask toolu_1 Write "{\"file_path\":\"$(pwd -P)/a.txt\",\"content\":\"x\"}" ',"decision_reason":"safety"'
    text "" "$outcome" ;;
*desconocido*)
    say '{"type":"control_request","request_id":"req_x","request":{"subtype":"mcp_message"}}'
    read -r answer
    say "$answer" >>"$here/answers"
    text "sigo" "" ;;
*lento*)
    text "Pensando" ""
    read -r answer
    say "$answer" >>"$here/answers"
    say '{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["interrupted"]}'
    exit 1 ;;
*sordo*)
    text "Pensando" ""
    exec sleep 60 ;;
*mudo*)
    say '{"type":"result","subtype":"success","is_error":false,"result":""}'
    exit 0 ;;
*login*)
    say '{"type":"assistant","parent_tool_use_id":null,"message":{"id":"msg_x","content":[{"type":"text","text":"Please run /login"}]}}'
    say '{"type":"result","subtype":"success","is_error":true,"result":"Please run /login"}'
    exit 1 ;;
*subagente*)
    say '{"type":"stream_event","parent_tool_use_id":"toolu_9","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"interno"}}}'
    text "Lis" "to" ;;
*) text "Hola" " mundo" ;;
esac
say '{"type":"result","subtype":"success","is_error":false,"result":"fin"}'
cat >/dev/null

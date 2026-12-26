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

# Only asked for its models: after recorded traffic too.
case "$*" in *disableAllHooks*)
    echo "$*" >>"$here/asked"
    [ -e "$here/no-models" ] && exit 1
    read -r initialize
    echo '{"type":"system","subtype":"status"}'
    if [ -e "$here/models" ]; then models=$(cat "$here/models"); else
        levels='"supportsEffort":true,"supportedEffortLevels":["low","medium","high"]'
        models="{\"value\":\"default\",\"displayName\":\"Default (recommended)\",$levels},"
        models="$models{\"value\":\"sonnet\",\"displayName\":\"Sonnet\",$levels},"
        models="$models{\"value\":\"opus\",\"displayName\":\"Opus\",\"supportsEffort\":true,\"supportedEffortLevels\":[\"low\",\"xhigh\",\"turbo\"]},"
        models="$models{\"value\":\"claude-haiku-4-5\",\"displayName\":\"Haiku 4.5\"}"
    fi
    echo "{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":\"initialize\",\"response\":{\"commands\":[],\"models\":[$models]}}}"
    exit 0 ;;
esac

echo "args $*" >>"$here/log"
echo "cwd $(pwd -P)" >>"$here/log"
echo "env ${CLAUDECODE:-none} ${CLAUDE_CODE_DISABLE_BACKGROUND_TASKS:-none} ${CLAUDE_CODE_TASK_LIST_ID:-none} ${CLAUDE_CODE_DISABLE_CRON:-none}" >>"$here/log"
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
say '{"type":"control_response","response":{"subtype":"success","request_id":"initialize","response":{}}}'
echo $$ >>"$here/ready"
# A turn per message, until its input is closed.
while read -r prompt; do
# Only with full access. The file `rules` has the user's `ask` rules.
case "$prompt" in *get_settings*)
    if [ -e "$here/no-settings" ]; then
        say '{"type":"control_response","response":{"subtype":"error","request_id":"settings","error":"Unknown"}}'
    elif [ -e "$here/rules" ]; then
        say "{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":\"settings\",\"response\":{\"effective\":{\"permissions\":{\"ask\":[$(cat "$here/rules")]}}}}}"
    else
        say '{"type":"control_response","response":{"subtype":"success","request_id":"settings","response":{"effective":{"permissions":{"deny":["Read(.env)"]}}}}}'
    fi
    read -r prompt ;;
esac
say "$prompt" >>"$here/prompts"
case "$prompt" in *muere*) echo "se rompió algo" >&2; exit 3 ;; esac
touch "$here/session-$session"
say '{"type":"system","subtype":"init","model":"'$(cat "$here/model" 2>/dev/null || echo claude-opus-5-5)'"}'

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
    say "{\"type\":\"control_request\",\"request_id\":\"req_$1\",\"request\":{\"subtype\":\"can_use_tool\",\"tool_name\":\"$2\",\"input\":$3,\"tool_use_id\":\"$1\"$4}}"
    read -r answer
    say "$answer" >>"$here/answers"
    case "$answer" in
    *'"behavior":"allow"'*) result "$1" false; outcome=permitido ;;
    *interrupt*) say '{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["interrupted"]}'; exit 1 ;;
    *) result "$1" true; outcome=negado ;;
    esac
}

# What follows is recorded from Claude Code 2.1.352, without what the app does not read.
answered() { # id of a tool, its text, is_error, what the tool itself gives
    say "{\"type\":\"user\",\"parent_tool_use_id\":null,\"message\":{\"role\":\"user\",\"content\":[{\"tool_use_id\":\"$1\",\"type\":\"tool_result\",\"content\":\"$2\",\"is_error\":$3}]},\"tool_use_result\":$4}"
}
create() { # id of the tool, id of the task, subject
    use "$1" TaskCreate "{\"subject\":\"$3\",\"description\":\"$3\"}"
    answered "$1" "Task #$2 created successfully: $3" false "{\"task\":{\"id\":\"$2\",\"subject\":\"$3\",\"description\":\"$3\"}}"
}
update() { # id of the tool, id of the task, field, value
    use "$1" TaskUpdate "{\"taskId\":\"$2\",\"$3\":\"$4\"}"
    answered "$1" "Updated task #$2 $3" false "{\"success\":true,\"taskId\":\"$2\",\"updatedFields\":[\"$3\"]}"
}
delegate() { # id of the tool, description
    use "$1" Agent "{\"description\":\"$2\",\"prompt\":\"Do it.\",\"subagent_type\":\"general-purpose\"}"
    say "{\"type\":\"system\",\"subtype\":\"task_started\",\"task_id\":\"a1\",\"tool_use_id\":\"$1\",\"description\":\"$2\",\"subagent_type\":\"general-purpose\",\"is_backgrounded\":false,\"spawn_depth\":1,\"task_type\":\"local_agent\",\"prompt\":\"Do it.\"}"
    say "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"Do it.\"}]},\"parent_tool_use_id\":\"$1\",\"agent_id\":\"a1\"}"
}
nested() { # id of the subagent's tool, id, tool name, input, is_error
    say "{\"type\":\"system\",\"subtype\":\"task_progress\",\"task_id\":\"a1\",\"tool_use_id\":\"$1\",\"description\":\"Running it\",\"last_tool_name\":\"$3\"}"
    say "{\"type\":\"assistant\",\"message\":{\"id\":\"msg_$2\",\"content\":[{\"type\":\"text\",\"text\":\"interno\"},{\"type\":\"tool_use\",\"id\":\"$2\",\"name\":\"$3\",\"input\":$4}]},\"parent_tool_use_id\":\"$1\",\"agent_id\":\"a1\"}"
    say "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"tool_use_id\":\"$2\",\"type\":\"tool_result\",\"content\":\"interno\",\"is_error\":$5}]},\"parent_tool_use_id\":\"$1\",\"agent_id\":\"a1\"}"
}

question() { # id of the tool, its input; then as recorded with an answer, or without
    use "$1" AskUserQuestion "$2"
    say "{\"type\":\"control_request\",\"request_id\":\"req_$1\",\"request\":{\"subtype\":\"can_use_tool\",\"tool_name\":\"AskUserQuestion\",\"display_name\":\"AskUserQuestion\",\"input\":$2,\"tool_use_id\":\"$1\",\"requires_user_interaction\":true}}"
    read -r answer
    say "$answer" >>"$here/answers"
    case "$answer" in
    *'"behavior":"allow"'*)
        answered "$1" "Your questions have been answered. You can now continue with these answers in mind." false '{}'
        outcome=respondida ;;
    *interrupt*) say '{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["interrupted"]}'; exit 1 ;;
    *) answered "$1" "The user skipped this question." true '"Error: The user skipped this question."'; outcome=omitida ;;
    esac
}
wait_for() { while [ ! -e "$here/$1" ]; do sleep 0.02; done; }
DATABASE='{"question":"Which database should I use?","header":"Database","options":[{"label":"SQLite","description":"One file."},{"label":"PostgreSQL","description":"A server."}],"multiSelect":false}'
CHECKS='{"question":"Which checks?","header":"Checks","options":[{"label":"Lint","description":"Run lint."},{"label":"Test","description":"Run tests."},{"label":"Build","description":""}],"multiSelect":true}'

case "$prompt" in
*varias*)
    question q1 "{\"questions\":[$DATABASE,$CHECKS]}"
    text "" "$outcome" ;;
*vacia*)
    question q1 '{"questions":[]}'
    text "" "$outcome" ;;
*rechazada*)
    use q1 AskUserQuestion '{"questions":"no"}'
    answered q1 "InputValidationError" true '"Error"'
    text "Lis" "to" ;;
*pregunta*)
    question q1 "{\"questions\":[$DATABASE]}"
    text "" "$outcome" ;;
*encarga*)
    delegate a1 "Review the tests"
    # The subagent asks; the second request is from one that was never announced, and the third says
    # nothing about who makes it.
    for agent in a1 unknown ""; do
        say "{\"type\":\"assistant\",\"message\":{\"id\":\"msg_n$agent\",\"content\":[{\"type\":\"tool_use\",\"id\":\"n$agent\",\"name\":\"Bash\",\"input\":{\"command\":\"cargo test\"}}]},\"parent_tool_use_id\":\"a1\",\"agent_id\":\"$agent\"}"
        say "{\"type\":\"control_request\",\"request_id\":\"req_$agent\",\"request\":{\"subtype\":\"can_use_tool\",\"tool_name\":\"Bash\",\"input\":{\"command\":\"cargo test\"},\"tool_use_id\":\"n$agent\",\"agent_id\":\"$agent\"}}"
        read -r answer
        say "$answer" >>"$here/answers"
        case "$answer" in *'"behavior":"allow"'*) failed=false ;; *) failed=true ;; esac
        say "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"tool_use_id\":\"n$agent\",\"type\":\"tool_result\",\"content\":\"interno\",\"is_error\":$failed}]},\"parent_tool_use_id\":\"a1\",\"agent_id\":\"$agent\"}"
    done
    answered a1 "done" false '{"status":"completed","content":[{"type":"text","text":"done"}]}'
    text "Lis" "to" ;;
*retira*)
    use toolu_1 Bash '{"command":"touch a.txt"}'
    say '{"type":"control_request","request_id":"req_toolu_1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"touch a.txt"},"tool_use_id":"toolu_1"}}'
    wait_for withdraw
    say '{"type":"control_cancel_request","request_id":"req_toolu_1"}'
    result toolu_1 true
    text "Lis" "to"
    wait_for go ;;
*cae*)
    use toolu_1 Bash '{"command":"touch a.txt"}'
    say '{"type":"control_request","request_id":"req_toolu_1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"touch a.txt"},"tool_use_id":"toolu_1"}}'
    wait_for die
    exit 3 ;;
*ejemplo*)
    ask toolu_1 Write "{\"file_path\":\"$(pwd -P)/notes.txt\",\"content\":\"ok\"}" ''
    [ "$outcome" = permitido ] && printf ok >notes.txt
    first=$outcome
    [ -e "$here/slow-second" ] && wait_for second
    ask toolu_2 Bash '{"command":"cargo test"}' ''
    text "$first " "$outcome" ;;
# As recorded with an `ask` rule of the user's. The last two are of several commands: Claude Code
# does not say that there is a rule, and with none it nearly always offers one.
*"regla de comando"*)
    ask toolu_1 Bash '{"command":"touch a.txt"}' ',"decision_reason_type":"rule","decision_reason_rule_source":"userSettings"'
    text "" "$outcome" ;;
*"regla de archivo"*)
    ask toolu_1 Write "{\"file_path\":\"$(pwd -P)/a.txt\",\"content\":\"x\"}" ',"matched_ask_rule":{"source":"userSettings","tool_name":"Write"}'
    text "" "$outcome" ;;
*"gancho"*)
    ask toolu_1 Bash '{"command":"touch a.txt"}' ',"decision_reason":"check it","decision_reason_type":"hook","decision_reason_hook_event":"PreToolUse"'
    text "" "$outcome" ;;
*"varios comandos"*)
    ask toolu_1 Bash '{"command":"mkdir d && touch a.txt"}' ',"decision_reason_type":"subcommandResults"'
    text "" "$outcome" ;;
*"comandos sin regla"*)
    ask toolu_1 Bash '{"command":"mkdir d && touch a.txt"}' ',"decision_reason_type":"subcommandResults","permission_suggestions":[{"type":"addRules"}]'
    text "" "$outcome" ;;
# Asks after it was told to stop.
*tarde*)
    text "Pensando" ""
    read -r answer
    say "$answer" >>"$here/answers"
    say '{"type":"control_request","request_id":"req_late","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"touch late"},"tool_use_id":"late"}}'
    read -r answer
    say "$answer" >>"$here/answers" ;;
*atendida*)
    ask toolu_1 mcp__forms__ask '{"body":"x"}' ',"requires_user_interaction":true'
    text "" "$outcome" ;;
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
*tareas*)
    use t0 ToolSearch '{"query":"select:TaskCreate,TaskUpdate"}'
    result t0 false
    create t1 1 "Read the code"
    create t2 2 "Write the test"
    create t3 3 "Tidy up"
    update t4 1 status in_progress
    update t5 1 status completed
    update t6 2 status in_progress
    # One that does not exist: it is not an error of the tool.
    use t7 TaskUpdate '{"taskId":"9","status":"completed"}'
    answered t7 "Task not found" false '{"success":false,"taskId":"9","updatedFields":[],"error":"Task not found"}'
    update t8 3 status deleted
    text "Lis" "to" ;;
*retoma*)
    update t1 2 status completed
    update t2 2 subject "Write it all"
    text "Lis" "to" ;;
*lista*)
    use t1 TaskList '{}'
    answered t1 "#4 [pending] Ship it" false '{"tasks":[{"id":"4","subject":"Ship it","status":"pending","blockedBy":[]}]}'
    text "Lis" "to" ;;
*delega*)
    delegate a1 "Review the tests"
    nested a1 b1 Bash '{"command":"echo hi"}' false
    nested a1 b2 Edit "{\"file_path\":\"$(pwd -P)/nested.rs\",\"old_string\":\"a\",\"new_string\":\"b\"}" false
    nested a1 b3 Edit "{\"file_path\":\"$(pwd -P)/not.rs\",\"old_string\":\"a\",\"new_string\":\"b\"}" true
    # A subagent of the subagent.
    nested a1 b4 Agent '{"description":"Inner","prompt":"Do it."}' false
    nested b4 b5 Write "{\"file_path\":\"$(pwd -P)/deep.rs\",\"content\":\"a\"}" false
    answered a1 "[Subagent hand-back] The report follows:\\n  done" false '{"status":"completed","content":[{"type":"text","text":"done"}],"totalToolUseCount":1}'
    use a2 Agent '{"description":"Review B","prompt":"Do it.","subagent_type":"nonexistent-type"}'
    answered a2 "Agent type 'nonexistent-type' not found." true '"Error: not found"'
    text "Lis" "to" ;;
*trabaja*)
    text "Voy a " "mirar."
    use w1 Read "{\"file_path\":\"$(pwd -P)/a.rs\"}"
    result w1 false
    use w2 Edit "{\"file_path\":\"$(pwd -P)/src/lib.rs\",\"old_string\":\"a\",\"new_string\":\"b\"}"
    result w2 false
    use w3 Edit "{\"file_path\":\"$(pwd -P)/README.md\",\"old_string\":\"a\",\"new_string\":\"b\"}"
    result w3 true
    text "Todo " "listo." ;;
*corre*)
    use c1 Bash '{"command":"sleep 20","description":"Wait"}'
    read -r answer
    answered c1 "The user doesn't want to proceed with this tool use." true '"User rejected tool use"'
    say '{"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]},"parent_tool_use_id":null}'
    say '{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["interrupted"]}'
    exit 1 ;;
*) text "Hola" " mundo" ;;
esac
say '{"type":"result","subtype":"success","is_error":false,"result":"fin"}'
# Goes on by itself once its turn is over.
case "$prompt" in *despierta*) text "Sigo" " solo" ;; esac
done

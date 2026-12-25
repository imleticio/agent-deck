#!/bin/sh
# A `gh` that never leaves this computer: it answers with the files of data/<owner>/<repo>/, beside it.
# What it was asked goes to `log` there, an argument per line and a `--` after each time.
for argument in "$@"; do
  case "$argument" in
    github.com/*/*) name=${argument#github.com/} ;;
    repos/*/*/*) path=${argument#repos/}; owner=${path%%/*}; rest=${path#*/}; name=$owner/${rest%%/*} ;;
  esac
done
if [ "$GH_PROMPT_DISABLED" != 1 ]; then echo "it may ask" >&2; exit 1; fi
cd "${0%/*}/data/$name" || { echo "nothing for $name" >&2; exit 1; }
{ printf '%s\n' "$@"; echo --; } >> log
if [ -f sleep ]; then sleep "$(cat sleep)"; fi
if [ -f error ]; then cat error >&2; exit "$(cat code 2>/dev/null || echo 1)"; fi
case "$1 $2" in
  "pr list") cat list.json ;;
  "pr view") cat view.json ;;
  "repo view") cat repo.json ;;
  "api "*)
    for argument in "$@"; do
      if [ "$argument" = POST ]; then
        if [ -f refused ]; then cat refused >&2; exit 1; fi
        cat created.json
        exit
      fi
    done
    item=${path##*/}
    if [ -f "$item.json" ]; then cat "$item.json"; else echo "gh: Not Found (HTTP 404)" >&2; exit 1; fi
    ;;
  *) echo "unknown: $*" >&2; exit 1 ;;
esac

#!/bin/sh
# PreToolUse(Bash): refuse `git push` until 2026-12-01 (push freeze: GitHub
# quota). Local commits and merges stay allowed. Remove this hook and its
# entry in .claude/settings.json after the freeze.
[ "$(date +%Y%m%d)" -ge 20261201 ] && exit 0
cmd=$(python3 -I -c 'import json,sys; print(json.load(sys.stdin).get("tool_input",{}).get("command",""))' 2>/dev/null) || exit 0
# `git [global opts] push`, anywhere in a compound command; `git stash push` is not a push.
if printf '%s' "$cmd" | grep -Eq '(^|[^[:alnum:]_./-])git([[:space:]]+-(C|c)[[:space:]]+[^[:space:]]+|[[:space:]]+--?[^[:space:]]+)*[[:space:]]+push([[:space:]]|$)'; then
  echo "Push freeze until 2026-12-01: do not git push (local commit/merge is fine). Leave the branch unpushed and say so in your report." >&2
  exit 2
fi
exit 0

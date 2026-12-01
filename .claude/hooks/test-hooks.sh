#!/bin/sh
# Pipe-test for the hooks in this directory. Usage: sh .claude/hooks/test-hooks.sh
dir=$(dirname "$0")
fail=0
push() { # expected-exit command
  printf '%s' "$2" | python3 -I -c 'import json,sys; print(json.dumps({"tool_name":"Bash","tool_input":{"command":sys.stdin.read()}}))' \
    | sh "$dir/no-push-before-dec1.sh" 2>/dev/null
  got=$?
  if [ "$(date +%Y%m%d)" -ge 20261201 ]; then want=0; else want=$1; fi
  [ "$got" -eq "$want" ] && r=ok || { r=FAIL; fail=1; }
  echo "$r  push-guard exit $got (want $want): $2"
}
push 2 'git push origin main'
push 2 'git -C /tmp/x push'
push 2 'cd x && git push --force'
push 2 'git -c a=b push'
push 0 'git status'
push 0 'git log --grep push'
push 0 'git stash push -m tag'
push 0 'echo pushd'
push 0 'mygit push'
exit $fail

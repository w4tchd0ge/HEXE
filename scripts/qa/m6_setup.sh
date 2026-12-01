#!/bin/sh
# M6 QA: start two loopback echo origins (18801 in scope, 18802 out of scope) and hexe in tmux session "qa".
W=$(cd "$(dirname "$0")/../.." && pwd); Q=$W/target/qa_m6
rm -rf "$Q"; mkdir -p "$Q/cfg" "$Q/data" "$Q/log" "$Q/proj"
printf '[proxy]\nlisten = "127.0.0.1:18800"\n' > "$Q/cfg/config.toml"
printf '[[include]]\nhost = "127.0.0.1"\nport = "18801"\n' > "$Q/proj/scope.toml"
: > "$Q/a.log"; : > "$Q/b.log"
python3 -I "$W/scripts/qa/m6_echo.py" 18801 "$Q/a.log" & echo $! > "$Q/pids"
python3 -I "$W/scripts/qa/m6_echo.py" 18802 "$Q/b.log" & echo $! >> "$Q/pids"
sleep 1
tmux kill-session -t qa 2>/dev/null
tmux new-session -d -s qa -x ${COLS:-120} -y ${ROWS:-40} "cd $W && HEXE_KEYCHAIN=memory HOME=$Q TERM=xterm-256color target/debug/hexe --log-dir $Q/log --config-dir $Q/cfg --data-dir $Q/data --project $Q/proj; echo EXIT=\$?; sleep 60"

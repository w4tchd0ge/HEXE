#!/bin/bash
# A6: real tmux; flood N 'z' keys after startup, then C-q; show the screen.
W="$(cd "$(dirname "$0")/../.." && pwd)"; D="$W/target/a6t2"; mkdir -p "$D/cfg"
printf '[startup]\nwalkthrough_seen = true\n[proxy]\nlisten = "127.0.0.1:%d"\n' $((20000 + RANDOM % 20000)) > "$D/cfg/config.toml"
python3 -c "print('z'*${1:-5000},end='')" > "$D/z.txt"
tmux -L a6b kill-server 2>/dev/null
tmux -L a6b -f /dev/null new-session -d -s q -x 120 -y 30 "HOME=$D $W/target/debug/hexe --log-dir $D/log --config-dir $D/cfg --data-dir $D/data --project $D/proj; sleep 3"
sleep 2.5
tmux -L a6b load-buffer "$D/z.txt"; tmux -L a6b paste-buffer -t q; sleep ${2:-3}
tmux -L a6b send-keys -t q C-q; sleep 1
tmux -L a6b capture-pane -p -t q | grep -v '^\s*$' | head -30
tmux -L a6b kill-server

#!/bin/bash
# A6: real tmux, allow-passthrough on/off; hexe must not change any tmux option; first frame fast; quit restores.
set -u
W="$(cd "$(dirname "$0")/../.." && pwd)"
B="$W/target/debug/hexe"
D="$(mktemp -d "$W/target/a6tmux.XXXX")"
mkdir -p "$D/cfg"
printf '[startup]\nwalkthrough_seen = true\n[proxy]\nlisten = "127.0.0.1:%d"\n' $((20000 + RANDOM % 20000)) > "$D/cfg/config.toml"
SOCK=a6qa
snap() { { tmux -L $SOCK show-options -g; tmux -L $SOCK show-options -s; tmux -L $SOCK show-window-options -g; tmux -L $SOCK show-options -p -t a6:0.0; tmux -L $SOCK show-options -w -t a6:0; tmux -L $SOCK show-options -t a6; } 2>&1; }
for mode in on off; do
  tmux -L $SOCK kill-server 2>/dev/null
  tmux -L $SOCK -f /dev/null new-session -d -s a6 -x 120 -y 40 "sleep 600"
  tmux -L $SOCK set -g -t a6 allow-passthrough $mode
  tmux -L $SOCK set -p -t a6:0.0 allow-passthrough $mode
  snap > "$D/before.$mode"
  tmux -L $SOCK respawn-pane -k -t a6:0.0 "HOME=$D $B --log-dir $D/log --config-dir $D/cfg --data-dir $D/data --project $D/proj; echo EXIT=\$?; stty -a | head -3; sleep 5"
  t0=$(date +%s%N)
  for i in $(seq 1 40); do
    if tmux -L $SOCK capture-pane -p -t a6:0.0 | grep -q "Dashboard"; then break; fi; sleep 0.05
  done
  t1=$(date +%s%N); echo "[$mode] first frame (tmux poll 50ms) after $(( (t1 - t0) / 1000000 )) ms"
  sleep 0.3
  tmux -L $SOCK send-keys -t a6:0.0 '?'; sleep 0.5
  echo "[$mode] help shown: $(tmux -L $SOCK capture-pane -p -t a6:0.0 | grep -c 'Keyboard shortcuts')"
  tmux -L $SOCK send-keys -t a6:0.0 Escape; sleep 0.3
  # type during the probe window already past; now check no stray chars
  sleep 1.5
  tmux -L $SOCK send-keys -t a6:0.0 C-q; sleep 0.5; tmux -L $SOCK send-keys -t a6:0.0 Enter; sleep 1
  echo "[$mode] after quit:"; tmux -L $SOCK capture-pane -p -t a6:0.0 | grep -v '^$' | head -8
  snap > "$D/after.$mode"
  diff "$D/before.$mode" "$D/after.$mode" && echo "[$mode] tmux options unchanged"
  echo "[$mode] passthrough: $(tmux -L $SOCK show -pv -t a6:0.0 allow-passthrough) / global $(tmux -L $SOCK show -gv allow-passthrough)"
done
tmux -L $SOCK kill-server 2>/dev/null
rm -rf "$D"

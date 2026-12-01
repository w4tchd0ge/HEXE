#!/bin/sh
# open row menu on the selected binding row and click item at X,Y; report whether the menu stays open
cd "$(dirname "$0")"
./J2_k.sh rclick:30,9 >/dev/null
./J2_k.sh "click:$1" >/dev/null
sleep 0.8
tmux capture-pane -p -t j2 | grep -c "Reset to default   "
tmux capture-pane -p -t j2 | tail -1

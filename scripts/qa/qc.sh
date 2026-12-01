#!/bin/bash
# usage: qc.sh STEP... where a step is one of (steps separated by '--'):
#   k KEY...  | t TEXT | c X Y [btn] | rc X Y | dc X Y | tc X Y | drag X1 Y1 X2 Y2 | w SECS | cap
# Example: qc.sh dc 79 4 -- k Space -- cap
W=${W:-.4}
run() {
  case "$1" in
    k) shift; tmux send-keys -t qa "$@"; sleep $W;;
    t) tmux send-keys -t qa -l "$2"; sleep $W;;
    c) b=${4:-0}; tmux send-keys -t qa -l "$(printf '\e[<%d;%d;%dM\e[<%d;%d;%dm' $b $2 $3 $b $2 $3)"; sleep $W;;
    rc) run c $2 $3 2;;
    dc) s=$(printf "\e[<0;%d;%dM\e[<0;%d;%dm" $2 $3 $2 $3); tmux send-keys -t qa -l "$s$s"; sleep $W;;
    tc) s=$(printf "\e[<0;%d;%dM\e[<0;%d;%dm" $2 $3 $2 $3); tmux send-keys -t qa -l "$s$s$s"; sleep $W;;
    drag) tmux send-keys -t qa -l "$(printf '\e[<0;%d;%dM' $2 $3)"; sleep .1
          for i in 1 2 3 4 5; do x=$(( $2 + ($4-$2)*i/5 )); y=$(( $3 + ($5-$3)*i/5 )); tmux send-keys -t qa -l "$(printf '\e[<32;%d;%dM' $x $y)"; sleep .05; done
          tmux send-keys -t qa -l "$(printf '\e[<0;%d;%dm' $4 $5)"; sleep $W;;
    w) sleep $2;;
    cap) tmux capture-pane -p -t qa;;
  esac
}
args=()
for a in "$@" "--"; do
  if [ "$a" = "--" ]; then [ ${#args[@]} -gt 0 ] && run "${args[@]}"; args=(); else args+=("$a"); fi
done

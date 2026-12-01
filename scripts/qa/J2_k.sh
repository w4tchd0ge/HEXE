#!/bin/sh
# usage: J2_k.sh token... ; tokens: tmux key names, lit:text (literal), click:X,Y, rclick:X,Y, dbl:X,Y, esc:SEQ (literal after ESC)
# Prints the screen at the end. Session name j2.
E=$(printf '\033')
for k in "$@"; do
  case "$k" in
    lit:*) tmux send-keys -t j2 -l "${k#lit:}";;
    esc:*) tmux send-keys -t j2 -l "${E}${k#esc:}";;
    paste:*) tmux send-keys -t j2 -l "${E}[200~${k#paste:}${E}[201~";;
    focusout) tmux send-keys -t j2 -l "${E}[O";;
    focusin) tmux send-keys -t j2 -l "${E}[I";;
    click:*|rclick:*|dbl:*)
      xy="${k#*:}"; x="${xy%,*}"; y="${xy#*,}"; b=0; n=1
      case "$k" in rclick:*) b=2;; dbl:*) n=2;; esac
      i=0
      while [ $i -lt $n ]; do
        tmux send-keys -t j2 -l "${E}[<${b};${x};${y}M"; tmux send-keys -t j2 -l "${E}[<${b};${x};${y}m"; i=$((i+1))
      done;;
    *) tmux send-keys -t j2 "$k";;
  esac
  sleep 0.3
done
tmux capture-pane -p -t j2

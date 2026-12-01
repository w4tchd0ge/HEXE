#!/bin/bash
# tv4_boot.sh NAME SHELL COLS ROWS PORT [KEYMAP]  : start app, dismiss walkthrough, load plugins, go to Hosts seen
D=$(dirname "$0"); C="python3 $D/tv4_ctl.py $1"
$C start $2 $3 $4 $5 $6 >/dev/null
$C keys Escape Escape >/dev/null
$C keys C-p >/dev/null; $C text "Go to Extens" >/dev/null; $C keys Enter >/dev/null
$C keys l >/dev/null; sleep 1.5
$C keys C-p >/dev/null; $C text "Go to Hosts seen" >/dev/null; $C keys Enter >/dev/null

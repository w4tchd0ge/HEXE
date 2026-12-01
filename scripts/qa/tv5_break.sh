#!/bin/bash
# tv5_break.sh APP MODE : rewrite header-tally.rhai in APP's plugins dir with a defect, Reload via palette, print screen
S=/home/user/.claude/jobs/7ed083d4/tmp/qa-tv5; C="python3 $(dirname $0)/tv5_ctl.py $1"; P=$S/$1/cfg/plugins/header-tally.rhai
O=$S/ht.orig
case $2 in
  good) cp $O $P;;
  syntax) cp $O $P; echo 'fn broken( {' >> $P;;
  viewthrow) sed 's/^fn view(id) {/fn view(id) { throw "boom in view";/' $O > $P;;
  wrongshape) sed 's/^fn view(id) {/fn view(id) { return 42;/' $O > $P;;
  loop) sed 's/^fn view(id) {/fn view(id) { loop {}/' $O > $P;;
  viewsthrow) sed 's/^fn views() {/fn views() { throw "no views";/' $O > $P;;
  delete) rm -f $P;;
esac
$C keys C-p >/dev/null; $C text "Reload plugin" >/dev/null; $C fast Enter | grep -v '^ *│* *$' | sed -n "1,${3:-8}p;\$p"

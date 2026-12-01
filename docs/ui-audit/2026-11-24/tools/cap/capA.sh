#!/usr/bin/env bash
# capA: groups 1 (shell chrome) and 2 (quick menus, palette, help). Usage: capA.sh before|after
. "$(dirname "$0")/lib.sh"
M=capA-main
cleanup() { for n in capA-main capA-empty capA-nc capA-16 capA-256 capA-cls; do "$HX" stop $n >/dev/null 2>&1; done; }
trap cleanup EXIT

# reset: leave any overlay/mode, clear marks, select request #2 through Go to id (deterministic)
reset() { local i="$1" SETTLE=0.12; k "$i" Escape; k "$i" Escape; k "$i" Escape; k "$i" F8; k "$i" m; k "$i" c; k "$i" Escape; k "$i" Escape; k "$i" Space; k "$i" g; t "$i" 2; k "$i" Enter; }
# ovshot3 <inst> <id> <state> <open-fn> [close-keys]: per size, resize, open, capture, close
ovshot3() {
  local i="$1" id="$2" st="$3" open="$4" close="${5:-Escape}" s
  for s in $SIZES; do
    "$HX" size "$i" "${s%x*}" "${s#*x}"; sleep "${RESIZE_SETTLE:-0.6}"
    reset "$i"; $open "$i"; sleep 0.3
    shot "$i" "$id" "$st"
    k "$i" $close
  done
  "$HX" size "$i" 120 40; sleep 0.5
}
# copy the last shot3 set of one id/state to another id (same screen, other group id)
alias_set() { local src="$1" dst="$2" st="$3" f; mkdir -p "$OUT/$dst"; for f in "$OUT/$src/"*"__$st".*; do cp "$f" "$OUT/$dst/$(basename "$f")"; done; }
# colour-mode sets of the main Traffic screen and the help overlay
colour_set() {
  local inst="$1" st="$2" env="$3"
  HX_ENV="$env" fresh "$inst" 120 40 --example
  k "$inst" Down Down
  shot3 "$inst" shell-main "$st"
  ovshot3 "$inst" ovl-help "$st" o_help
  "$HX" stop "$inst" >/dev/null 2>&1
}
o_go()    { k "$1" C-g; }
o_mode()  { k "$1" F8; }
o_space() { k "$1" Space; }
o_help()  { k "$1" '?'; }
o_pal()   { k "$1" C-p; }
o_palq()  { k "$1" C-p; t "$1" intercept; }
o_palnone() { k "$1" C-p; t "$1" zzqqxx; }
o_helpq() { k "$1" '?'; t "$1" intercept; }
o_helpnone() { k "$1" '?'; t "$1" zzqqxx; }
o_goid()  { k "$1" Space; k "$1" g; }
o_goid_bad() { k "$1" Space; k "$1" g; t "$1" 0; k "$1" Enter; }
o_goid_nan() { k "$1" Space; k "$1" g; t "$1" x; k "$1" Enter; }
o_goid_big() { k "$1" Space; k "$1" g; t "$1" 99999; k "$1" Enter; }
o_pipe()  { k "$1" Space; k "$1" v; }  # disabled on a Traffic row: "pipe to shell… · not here"
o_pipe_empty() { k "$1" Space; k "$1" v; k "$1" Enter; }
o_setvar() { k "$1" Space; k "$1" Down Down Down Down Down Down Down Down Down; }
o_copyas() { k "$1" Space; k "$1" y; }
o_lens()  { "$HX" click "$1" 3 1; sleep 0.4; }
o_mark()  { k "$1" F8; k "$1" m; k "$1" Space; k "$1" Space; }
o_marked() { k "$1" F8; k "$1" m; k "$1" Space; k "$1" Space; k "$1" Enter; }
o_marknone() { k "$1" F8; k "$1" m; }
o_resize() { k "$1" F8; k "$1" r; }
o_insert() { k "$1" Tab; k "$1" F9; }  # needs the request editor focused

# ---------- main instance: example project ----------
fresh $M 120 40 --example
k $M Down Down
shot3 $M shell-context-line data
alias_set shell-context-line shell-status-bar data
alias_set shell-context-line shell-exchange-line data
alias_set shell-context-line shell-rail data
# rail focused (only exists at >=150 cols)
"$HX" size $M 200 60; sleep .8
k $M BTab; shot $M shell-rail focus-rail
k $M Tab; k $M Tab
"$HX" size $M 120 40; sleep .6
# lenses: first visit (tour box may show), then dismissed at three sizes
for pair in held:h map:m findings:f signals:s jobs:j apprentice:a traffic:t; do
  name="${pair%%:*}"; key="${pair##*:}"
  k $M C-g; k $M "$key"; sleep 0.4
  shot $M shell-context-line "lens-$name-first-visit"
  k $M Escape
  shot3 $M shell-context-line "lens-$name"
  alias_set shell-context-line shell-status-bar "lens-$name"
done
# Back on Traffic with the same row selected
k $M C-g; k $M t; k $M Down Down
# hover: pointer over the lens chip, a list row, a hint in the status bar
"$HX" move $M 3 1; sleep .4; shot $M shell-hover chip
"$HX" move $M 20 6; sleep .4; shot $M shell-hover row
"$HX" move $M 60 40; sleep .4; shot $M shell-hover status-hint
"$HX" move $M 100 20; sleep .3
# toast: "Copied URL" (Space y Enter) and "Nothing marked" (shown only after leaving Mark rows); re-triggered per size (4 s lifetime)
for s in $SIZES; do
  "$HX" size $M "${s%x*}" "${s#*x}"; sleep .6
  reset $M
  k $M Space; k $M y; k $M Enter; shot $M shell-toast "info-copied-url"
  k $M F8; k $M m; k $M Enter; k $M Escape; shot $M shell-toast "info-nothing-marked"
  k $M Space; shot $M shell-toast "toast-under-space-menu"; k $M Escape
done
"$HX" size $M 120 40; sleep .5
# too small
for s in 59x15 40x10 60x16 59x24 30x10; do
  "$HX" size $M "${s%x*}" "${s#*x}"; sleep .8; shot $M shell-too-small "$s"
done
"$HX" size $M 120 40; sleep .6
shot $M shell-too-small recovered
# modes
ovshot3 $M shell-mode-bar mark-rows-0 o_marknone "Escape"
ovshot3 $M shell-mode-bar mark-rows-2 o_mark "Escape Escape"
ovshot3 $M shell-mode-bar resize o_resize "Escape"
ovshot3 $M shell-mode-bar insertion o_insert "Escape Escape"
ovshot3 $M mode-mark-rows marks-2 o_mark "Escape Escape"
ovshot3 $M mode-resize active o_resize "Escape"
ovshot3 $M menu-marked open o_marked "Escape Escape"
# group 2 overlays
ovshot3 $M ovl-go-menu open o_go
ovshot3 $M ovl-mode-menu open o_mode
ovshot3 $M ovl-space-menu open o_space
ovshot3 $M ovl-prompt-line go-to-id o_goid
ovshot3 $M ovl-prompt-line go-to-id-zero o_goid_bad
ovshot3 $M ovl-prompt-line go-to-id-notnum o_goid_nan
ovshot3 $M ovl-prompt-line go-to-id-toobig o_goid_big
ovshot3 $M ovl-prompt-line pipe-to-shell-not-here o_pipe "Escape Escape"
ovshot3 $M ovl-palette open o_pal
ovshot3 $M ovl-palette filtered o_palq
ovshot3 $M ovl-palette no-match o_palnone
ovshot3 $M ovl-help open o_help
ovshot3 $M ovl-help filtered o_helpq
ovshot3 $M ovl-help no-match o_helpnone
ovshot3 $M menu-lens open o_lens
ovshot3 $M menu-copy-as open o_copyas
# view menu: collapsed switcher at 80 cols (click the switcher text)
"$HX" size $M 80 24; sleep .7
"$HX" click $M 14 1; sleep .4; shot $M menu-view click-switcher-80; k $M Escape
"$HX" size $M 120 40; sleep .5
"$HX" stop $M >/dev/null 2>&1

# ---------- empty project ----------
HX_PROXY_PORT=21001 fresh capA-empty 120 40 --temp
shot3 capA-empty shell-context-line empty
alias_set shell-context-line shell-status-bar empty
alias_set shell-context-line shell-exchange-line empty
alias_set shell-context-line shell-rail empty
ovshot3 capA-empty ovl-palette empty-project o_pal
ovshot3 capA-empty ovl-space-menu empty-project o_space
"$HX" stop capA-empty >/dev/null 2>&1
# ---------- classic shell tab bar ----------
fresh capA-cls 120 40 --example
"$HX" stop capA-cls >/dev/null 2>&1
mkdir -p /home/user/.cache/hexe-ui-audit/capA-cls/config
printf '[ui]\nshell = "classic"\n' > /home/user/.cache/hexe-ui-audit/capA-cls/config/config.toml
"$HX" start capA-cls 120 40 --example; sleep 2.5
shot3 capA-cls shell-tab-bar classic
"$HX" stop capA-cls >/dev/null 2>&1
# ---------- colour modes ----------
colour_set capA-nc nocolor "NO_COLOR=1"
colour_set capA-16 16color "COLORTERM= TERM=xterm"
colour_set capA-256 256color "COLORTERM= TERM=xterm-256color"

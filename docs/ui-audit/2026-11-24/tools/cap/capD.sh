#!/usr/bin/env bash
# capD: audit groups 6 (Recast) and 7 (Recast groups and Cast Settings).  Usage: capD.sh before|after
. "$(dirname "$0")/lib.sh"
SCR=/tmp/claude-1000/-home-user-HEXE/b7997a8a-f995-4989-b4bf-4e46f127fb24/scratchpad
ORIGIN_PORT=21310; PROXY_PORT=21311
EX=capD-ex; HO=capD-h
LOG="$OUT/capD-run.log"; mkdir -p "$OUT"; : > "$LOG"
focus_cs() { local i="${1:-$EX}" j; for j in 1 2 3 4; do "$HX" show $i | tail -1 | grep -q 'edit decoded' && return; "$HX" keys $i Tab; sleep .3; done; note "WARN focus_cs failed on $i at ${2:-?}"; }
cs_open() { "$HX" show $1 | grep -q 'Cast Settings ━\|Cast Settings ─' || { "$HX" keys $1 S-F7; sleep .4; }; }
note() { echo "$*" | tee -a "$LOG" >&2; }
shot2() { # 120x40 + 80x24 only (hostile content)
  local i="$1" id="$2" st="$3" s
  for s in 120x40 80x24; do "$HX" size "$i" "${s%x*}" "${s#*x}"; sleep "${RESIZE_SETTLE:-0.6}"; "$HX" cap "$i" "$OUT/$id/${s}__${st}"; done
  "$HX" size "$i" 120 40; sleep 0.4
}
# colof <inst> <row> <text> : 1-based column where text starts on that screen row (0 if absent)
colof() { "$HX" show "$1" | sed -n "${2}p" | awk -v t="$3" '{i=index($0,t); print i}'; }
# expect <inst> <text> <label> : log if text is not on screen
expect() { "$HX" show "$1" | grep -qF -- "$2" || note "WARN [$3] expected '$2' on screen of $1"; }
# pick <inst> <n> : Traffic list, select the n-th row (1-based)
pick() { local i="$1" n="$2"; k "$i" C-g; k "$i" t; k "$i" Escape; k "$i" Home; for ((j=1;j<n;j++)); do "$HX" keys "$i" Down; done; sleep .3; }
# send_to_recast <inst> <n> : select row n, Ctrl+R, go to Recast, dismiss a tour box with Esc
send_to_recast() { pick "$1" "$2"; k "$1" C-r; k "$1" M-R; k "$1" Escape; }
set_target() { k "$1" C-l; k "$1" C-a; t "$1" "$2"; k "$1" Enter; }

### ---------------- Example project ----------------
fresh $EX 120 40 --example
SHOP=$(shop_port $EX); PX=$(proxy_port $EX); note "example: shop=$SHOP proxy=$PX"

# --- empty Recast, no tab
k $EX M-R
shot3 $EX recast empty-no-tab
shot3 $EX recast-action-bar empty-no-tab
# a tab with no target (Ctrl+N) incl. first-visit tour box
k $EX C-n
shot $EX recast tour-box-first-visit
k $EX Escape
shot3 $EX recast empty-new-tab
# focus variants on the empty tab
k $EX Tab; shot $EX recast focus-response-empty; k $EX Tab
# paste dialog via palette
k $EX C-p; t $EX 'paste'; shot $EX dlg-recast-paste palette-filter; k $EX Down; k $EX Enter
shot3 $EX dlg-recast-paste open
k $EX Escape
# context menu on empty editor
k $EX M-m; shot $EX recast-menu empty-editor; k $EX Escape
# tab menu on the empty tab (right click on its label)
c=$(colof $EX 1 "New request"); $HX click $EX $((c+2)) 1 2; sleep .4
shot3 $EX recast-tabs menu-empty-tab
k $EX Escape

# --- preloaded from Traffic row (#3 static css, GET)
send_to_recast $EX 3
shot3 $EX recast preloaded-before-cast
shot3 $EX recast-template preloaded-notice
k $EX M-t; shot $EX recast-template menu-alt-t; k $EX Escape
# focus variants (120x40)
shot $EX recast focus-request-editor
k $EX Tab; shot $EX recast focus-response; k $EX Tab
k $EX C-l; shot $EX recast-target focus-target-edit; shot $EX recast-target edit-field-80 ; k $EX Escape
# cast
k $EX C-Space; sleep 1
shot3 $EX recast after-response
k $EX Tab; shot $EX recast focus-response-data; k $EX Tab
# several casts + history navigation
k $EX C-Space; sleep .6; k $EX C-Space; sleep .6
k $EX M-Left; sleep .3
shot3 $EX recast-attempts history-prev
k $EX M-Left; sleep .3; k $EX M-Left; sleep .3
shot $EX recast-attempts history-first-toast
k $EX M-Right; k $EX M-Right; k $EX M-Right; k $EX M-Right; sleep .3
shot $EX recast-attempts history-newest-toast
# click an attempt in the strip
c=$(colof $EX 1 "attempts"); $HX click $EX $((c+9)) 1; sleep .3; shot $EX recast-attempts click-attempt

# --- more tabs: login (302), search, user
send_to_recast $EX 4      # POST /login
k $EX C-Space; sleep 1
shot3 $EX recast redirect-302
shot $EX dlg-recast-follow button-visible
# follow redirect dialog via palette
c=$(colof $EX 2 "[ Follow redirect ]"); $HX click $EX $((c+3)) 2; sleep .5
shot3 $EX dlg-recast-follow button-clicked
k $EX Escape
k $EX C-p; t $EX 'follow redirect'; k $EX Enter; sleep .5
shot $EX dlg-recast-follow palette-run
send_to_recast $EX 14     # /search?q=%3Cscript%3E
k $EX C-Space; sleep 1
send_to_recast $EX 7      # users/42
k $EX C-Space; sleep 1
shot3 $EX recast-tabs several-tabs
# tab menu on a tab with data
c=$(colof $EX 1 "users/42"); $HX click $EX $((c+2)) 1 2; sleep .4; shot3 $EX recast-tabs menu-data-tab; k $EX Escape
# rename dialog
k $EX F2; shot3 $EX dlg-recast-rename open
t $EX 'user lookup'; shot $EX dlg-recast-rename typed; k $EX Enter
shot $EX recast-tabs renamed
# close with unsent edit
k $EX Tab; k $EX Escape   # keep focus sane
$HX click $EX 5 5; t $EX 'X'; sleep .2; k $EX C-w; sleep .4
shot3 $EX dlg-recast-close unsent-edits
k $EX Escape
k $EX C-z; sleep .2
# context menu with data
k $EX M-m; shot3 $EX recast-menu with-data; k $EX Escape

# --- error: refused non-shop target
set_target $EX http://127.0.0.1:21399
k $EX C-Space; sleep 1
shot3 $EX recast error-refused-target
set_target $EX http://127.0.0.1:$SHOP

# --- Cast Settings (a fresh tab for /search?q=%3Cscript%3E, cast at the shop)
send_to_recast $EX 14
k $EX C-Space; sleep 1
k $EX Escape
k $EX Home
# move to byte 14 on line 1 and select 12 chars
k $EX Home; for i in $(seq 14); do $HX keys $EX Right; done
for i in $(seq 12); do $HX keys $EX S-Right; done; sleep .3
shot $EX recast selection-made
k $EX S-F7; sleep .4
shot3 $EX cast-settings selection-decoded
focus_cs $EX; shot $EX cast-settings focus-cast-settings
for v in 2 3 4; do focus_cs $EX; k $EX $v; shot3 $EX cast-settings view-$v; done
focus_cs $EX; k $EX 1
k $EX e; sleep .3; shot3 $EX dlg-cast-edit-decoded open
t $EX 'XYZ'; shot $EX dlg-cast-edit-decoded typed
k $EX Escape
focus_cs $EX; k $EX t; sleep .4; shot3 $EX dlg-cast-transmute open
k $EX Down; shot $EX dlg-cast-transmute second-row
k $EX Escape
focus_cs $EX; k $EX y; shot $EX cast-settings copy-decoded-toast
# under 100 columns with Cast Settings focused
$HX size $EX 90 30; sleep .6; shot $EX cast-settings under-100-focused
k $EX Tab; shot $EX cast-settings under-100-unfocused
$HX size $EX 120 40; sleep .5
k $EX Escape; k $EX Escape; focus_cs $EX; k $EX Escape; k $EX S-F7; sleep .3; shot $EX recast cast-settings-closed

# --- groups
send_to_recast $EX 1; k $EX C-Space; sleep .8
k $EX C-F5; sleep .3
shot3 $EX dlg-recast-group add-new
k $EX Enter; sleep .4
shot3 $EX recast-group chip-single-member
send_to_recast $EX 2; k $EX C-Space; sleep .8
k $EX C-F5; sleep .3
shot3 $EX dlg-recast-group add-existing
k $EX Enter; sleep .4
shot3 $EX recast-group chip-two-members
c=$(colof $EX 2 "▾"); [ "$c" != 0 ] && { $HX click $EX $c 2; sleep .4; shot3 $EX recast-group mode-menu; k $EX Escape; }
c=$(colof $EX 1 "GET /static/app.js"); [ "$c" != 0 ] && { $HX click $EX $((c+2)) 1 2; sleep .4; shot3 $EX recast-group bench-menu; k $EX Escape; }
k $EX S-F5; sleep 1.2
shot3 $EX recast-group cast-group-result
k $EX C-F5; sleep .3
shot3 $EX dlg-recast-group edit
c=$(colof $EX 0 "x"); 
$HX show $EX | grep -n "Capture" >/dev/null && { row=$($HX show $EX | grep -n "+ Capture" | head -1 | cut -d: -f1); col=$(colof $EX $row "+ Capture"); $HX click $EX $((col+2)) $row; sleep .3; shot $EX dlg-recast-group capture-subform; k $EX Escape; }
row=$($HX show $EX | grep -n "Delete group" | head -1 | cut -d: -f1)
if [ -n "$row" ]; then col=$(colof $EX $row "Delete group"); $HX click $EX $((col+2)) $row; sleep .4; shot3 $EX dlg-recast-group-confirm delete; k $EX Escape; fi
k $EX Escape
k $EX C-F5 ; k $EX S-F11 2>/dev/null; k $EX Escape
# collapse group
k $EX C-S-F5; sleep .3; shot $EX recast-group collapse-try
# cast group out of scope: point one member at a non-shop target, then cast group
set_target $EX http://127.0.0.1:21398
k $EX S-F5; sleep .6
shot3 $EX dlg-recast-group-confirm cast-out-of-scope
k $EX Escape
set_target $EX http://127.0.0.1:$SHOP
# classic-ish: not covered (lens only)
$HX stop $EX >/dev/null 2>&1

### ---------------- Hostile origin (--temp) ----------------
python3 -I "$AUD/tools/hostile_origin.py" $ORIGIN_PORT >/dev/null 2>&1 &
OPID=$!; sleep 1
trap 'kill $OPID 2>/dev/null' EXIT
HX_PROXY_PORT=$PROXY_PORT fresh $HO 120 40 --temp
for p in ansi wide long binary badutf json empty reset; do curl -s -o /dev/null -m 8 -x http://127.0.0.1:$PROXY_PORT http://127.0.0.1:$ORIGIN_PORT/$p; done
curl -s -o /dev/null -m 3 -x http://127.0.0.1:$PROXY_PORT http://127.0.0.1:$ORIGIN_PORT/hang &
curl -s -o /dev/null -m 8 -x http://127.0.0.1:$PROXY_PORT http://127.0.0.1:$ORIGIN_PORT/slow &
wait %2 %3 2>/dev/null; sleep 1
# rows: 1 ansi 2 wide 3 long 4 binary 5 badutf 6 json 7 empty 8 reset 9 hang 10 slow (order of arrival may vary for the last two)
$HX show $HO > "$SCR/ho-list.txt"; note "$(cat "$SCR/ho-list.txt" | sed -n 2,14p)"
shot $HO traffic-proxy hostile-origin-seeded
hostile() { # <row> <path-name> <state>
  send_to_recast $HO "$1"; k $HO C-Space; sleep 1.2
  expect $HO "$2" "hostile $2"
  shot2 $HO recast "hostile-$3"
  k $HO Tab; shot2 $HO recast "hostile-$3-focus-response"; k $HO Tab
}
hostile 1 /ansi ansi
hostile 2 /wide wide
hostile 3 /long long
hostile 4 /binary binary
hostile 5 /badutf badutf
grep -c $'\x1b\\]' "$OUT"/recast/*hostile*.ansi >> "$LOG" 2>&1
# reset error, hang pending + cancel, slow loading
send_to_recast $HO 8; k $HO C-Space; sleep 1; shot3 $HO recast error-reset
send_to_recast $HO 9; expect $HO "GET /slow" slow; k $HO C-Space; sleep 1.2
shot3 $HO recast pending-slow
sleep 6; shot $HO recast after-slow
send_to_recast $HO 10; expect $HO "GET /hang" hang; k $HO C-Space; sleep 1.2
shot3 $HO recast pending-hang
k $HO Escape; shot $HO recast cancelling
sleep 1; shot $HO recast cancelled
# json one-liner, empty 204
send_to_recast $HO 6; k $HO C-Space; sleep 1; shot2 $HO recast hostile-json
send_to_recast $HO 7; k $HO C-Space; sleep 1; shot2 $HO recast empty-204
# Cast Settings on a hostile response
cs_open $HO; focus_cs $HO a; k $HO 3; shot2 $HO cast-settings hostile-empty-response
send_to_recast $HO 1; k $HO C-Space; sleep 1; cs_open $HO; focus_cs $HO b; k $HO 3; shot2 $HO cast-settings hostile-response-facts
$HX stop $HO >/dev/null 2>&1
kill $OPID 2>/dev/null
note done

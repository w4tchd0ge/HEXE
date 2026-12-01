#!/usr/bin/env bash
# capE: groups 8 (Ritual) and 9 (Transmuter, Comparer). Usage: capE.sh before|after
. "$(dirname "$0")/lib.sh"
PORT_BASE=21400          # proxy 21400, hostile origin 21401 (range 21400-21499)
HOSTILE_PID=""
cleanup() { for n in capE-r capE-t capE-c capE-h; do "$HX" stop "$n" >/dev/null 2>&1; done
  [ -n "$HOSTILE_PID" ] && kill "$HOSTILE_PID" 2>/dev/null; }
trap cleanup EXIT

# ct <inst> <text> [button]: click the first screen cell showing <text> (nth match via CT_N)
ct() {
  local i="$1" txt="$2" b="${3:-0}" pos
  pos="$("$HX" show "$i" | TXT="$txt" N="${CT_N:-1}" python3 -I -c '
import os,sys
t=os.environ["TXT"];n=int(os.environ["N"]);c=0
for r,l in enumerate(sys.stdin.read().split("\n"),1):
    j=l.find(t)
    if j>=0:
        c+=1
        if c==n: print(j+1,r); break')"
  [ -n "$pos" ] && { "$HX" click "$i" ${pos% *} ${pos#* } "$b"; sleep "${SETTLE:-0.35}"; } || echo "ct: '$txt' not found on $i" >&2
}
# untour <inst>: dismiss a first-visit tour box if one is showing
untour() { "$HX" show "$1" | grep -q 'Tour ·' && k "$1" Escape; }
# has <inst> <text>
has() { "$HX" show "$1" | grep -qF -- "$2"; }
# size-set helper: shots at 120x40 and 80x24 only
shot2() { SIZES="120x40 80x24" shot3 "$@"; }
# goto <inst> <letter>: Go menu entry
goto() { k "$1" C-g; k "$1" "$2"; untour "$1"; }
# row_select <inst> <n>: focus first traffic row then Down n-1 times
traffic() { k "$1" C-g; k "$1" Enter; k "$1" Escape 2>/dev/null; }
# send_menu <inst> <menu text>: open the row's pivot/context menu (Alt+M), click an entry
send_menu() { k "$1" M-m; sleep 1.5; ct "$1" "$2"
  local n; for n in 1 2 3; do has "$1" "menu changed" || break; ct "$1" "$2"; done; }

ritual() {
fresh capE-r 120 40
goto capE-r i
shot3 capE-r ritual-positions empty
shot3 capE-r ritual-view-strip empty
# Results / payloads / options of an empty attack
k capE-r M-Right; shot3 capE-r ritual-payloads empty
k capE-r M-Right; shot3 capE-r ritual-options defaults
k capE-r M-Right; shot3 capE-r ritual-results empty
k capE-r M-Left; k capE-r M-Left; k capE-r M-Left
# Preload from a Traffic row (row 5 = GET /account, has path + two cookies)
k capE-r C-g; k capE-r Enter; untour capE-r
for n in 1 2 3 4 5; do k capE-r Down; done
k capE-r M-i; sleep 0.6; untour capE-r
shot capE-r ritual-view-strip toast-sent-to-ritual
k capE-r C-g; k capE-r i; untour capE-r      # the Go menu has only "Ritual, new item"
k capE-r M-,                                  # back one tab = the preloaded attack
shot3 capE-r ritual-positions preloaded-no-points
k capE-r M-u; sleep 0.4                       # Auto § : mark every parameter
shot3 capE-r ritual-positions points-added
k capE-r M-m; sleep 0.5; shot capE-r ritual-menu template-menu-open; k capE-r Escape
# payloads: three items
k capE-r M-Right
k capE-r Down; k capE-r Down; k capE-r Enter
t capE-r admin; k capE-r Enter; t capE-r guest; k capE-r Enter; t capE-r 42; k capE-r Enter
k capE-r Escape
shot3 capE-r ritual-payloads data
# Options: slow the attack down (fixed 1500 ms) so it can be caught while running
k capE-r M-Right
k capE-r Down; k capE-r Enter; k capE-r Down; k capE-r Enter; k capE-r C-a; k capE-r C-k; t capE-r 1500; k capE-r Enter
shot3 capE-r ritual-options delay-set
k capE-r Escape
# Start (no earlier results, so no Replace dialog)
k capE-r F4; sleep 3.5
k capE-r M-p; sleep 0.6
shot3 capE-r ritual-view-strip paused
shot3 capE-r ritual-results paused
# menus and dialogs do not survive a resize: one fresh trigger per size
k capE-r Down; k capE-r Down
for s in $SIZES; do "$HX" size capE-r "${s%x*}" "${s#*x}"; sleep 0.6
  k capE-r M-m; sleep 0.5; "$HX" cap capE-r "$OUT/ritual-menu/${s}__results-menu-open"; k capE-r Escape; done
"$HX" size capE-r 120 40; sleep 0.5
k capE-r M-p; sleep 11
shot3 capE-r ritual-results finished
k capE-r Down; sleep 0.6
shot3 capE-r ritual-results finished-viewer
# filter chip: click "5xx" (none match) -> the 'No matching results' empty state
ct capE-r "5xx"; sleep 0.4
shot3 capE-r ritual-results filtered-none
k capE-r x
# Start again: Replace dialog (Tab moves to Start, Enter confirms; default is Cancel)
for s in $SIZES; do "$HX" size capE-r "${s%x*}" "${s#*x}"; sleep 0.6
  k capE-r F4; sleep 0.5; "$HX" cap capE-r "$OUT/dlg-ritual-start/${s}__replace-results"; k capE-r Escape; done
"$HX" size capE-r 120 40; sleep 0.5
# Tab close dialog while results exist
for s in $SIZES; do "$HX" size capE-r "${s%x*}" "${s#*x}"; sleep 0.6
  k capE-r C-w; sleep 0.5; "$HX" cap capE-r "$OUT/dlg-ritual-start/${s}__close-tab-has-results"; k capE-r Escape; done
"$HX" size capE-r 120 40; sleep 0.5
# New attack tab, F4 with nothing set
k capE-r C-g; k capE-r i; sleep 0.4; untour capE-r
k capE-r Escape
k capE-r F4; sleep 0.5
shot3 capE-r dlg-ritual-start start-no-target
# Target prompt (Ctrl+L)
k capE-r C-l; sleep 0.4
shot3 capE-r ritual-positions target-prompt
k capE-r Escape
"$HX" stop capE-r >/dev/null 2>&1
}

###################################################################### Transmuter
B64_ANSI="$(printf '\033[31;1mRED\033[0m \033[2J\033[H\033]0;TITLE\007\033]52;c;eA==\007bell\007 del\177 c1\233 2J' | base64 -w0)"
WIDE_TXT='日本語のテキスト 👨‍👩‍👧‍👦 e\u0301 العربية שלום ＡＢＣ'
transmuter() {
  fresh capE-t 120 40
  goto capE-t u
  shot capE-t transmuter first-visit-tour
  untour capE-t
  shot3 capE-t transmuter empty
  # input, no transform yet
  "$HX" paste capE-t 'SGVsbG8gd29ybGQ=' ; sleep 0.5
  shot3 capE-t transmuter input-only
  k capE-t M-s; sleep 0.6
  shot3 capE-t transmuter smart-decoded
  # a second step in the chain
  k capE-t M-e; sleep 0.4; k capE-t Down; k capE-t Down; k capE-t Down; k capE-t Enter; sleep 0.6
  shot3 capE-t transmuter chain
  # focus variants (Tab moves between panels)
  ct capE-t "Output 1 ·"; shot capE-t transmuter focus-output-1
  ct capE-t "Output 2 ·"; shot capE-t transmuter focus-output-2
  ct capE-t "Input ·"; shot capE-t transmuter focus-input
  # menus: one fresh open per size
  for s in $SIZES; do "$HX" size capE-t "${s%x*}" "${s#*x}"; sleep 0.6
    k capE-t M-d; sleep 0.4; "$HX" cap capE-t "$OUT/transmuter-menu/${s}__decode-as-open"; k capE-t Escape; done
  "$HX" size capE-t 120 40; sleep 0.5
  for s in $SIZES; do "$HX" size capE-t "${s%x*}" "${s#*x}"; sleep 0.6
    k capE-t M-m; sleep 0.4; "$HX" cap capE-t "$OUT/transmuter-menu/${s}__panel-menu-open"; k capE-t Escape; done
  "$HX" size capE-t 120 40; sleep 0.5
  # error: replace the input with something the chain cannot decode
  ct capE-t "Input ·"; k capE-t C-a; t capE-t '@@ not base64 !!'; sleep 0.6
  shot3 capE-t transmuter error
  # hostile: wide text and a very long line as input (output chain follows)
  ct capE-t "Input ·"; k capE-t C-a; "$HX" paste capE-t "$WIDE_TXT"; sleep 0.6
  shot2 capE-t transmuter hostile-wide
  ct capE-t "Input ·"; k capE-t C-a; "$HX" paste capE-t "$(python3 -I -c 'print("A"*6000+"END")')"; sleep 0.8
  shot2 capE-t transmuter hostile-long
  # hostile: base64 of bytes holding ESC sequences, decoded -> control characters in the output
  ct capE-t "Input ·"; k capE-t C-a; "$HX" paste capE-t "$B64_ANSI"; sleep 0.5
  shot capE-t transmuter hostile-ansi-input
  shot2 capE-t transmuter hostile-ansi
  k capE-t M-h; sleep 0.4; shot capE-t transmuter-menu hash-with-open; k capE-t Escape
  "$HX" stop capE-t >/dev/null 2>&1
}

###################################################################### Comparer
comparer() {
  fresh capE-c 120 40
  goto capE-c c
  untour capE-c
  shot3 capE-c comparer empty
  # one item: request of row 6
  k capE-c C-g; k capE-c Enter
  for n in 1 2 3 4 5 6; do k capE-c Down; done
  send_menu capE-c "Send to Comparer (request)"
  goto capE-c c
  shot3 capE-c comparer one-item
  # second item: response of row 7
  k capE-c C-g; k capE-c Enter; k capE-c Down
  send_menu capE-c "Send to Comparer (response)"
  goto capE-c c
  shot3 capE-c comparer two-items-uncompared
  # diff
  k capE-c M-w; sleep 0.8
  shot3 capE-c comparer diff-words
  k capE-c M-b; sleep 0.8
  shot capE-c comparer diff-bytes
  k capE-c M-t; sleep 0.6; shot capE-c comparer diff-hex; k capE-c M-t
  # focus variants
  ct capE-c "Item 2 ·"; shot capE-c comparer focus-list-2
  ct capE-c "Item 1 diff"; shot capE-c comparer focus-diff-1
  ct capE-c "Item 2 diff"; shot capE-c comparer focus-diff-2
  ct capE-c "Item 1 ·"; shot capE-c comparer focus-list-1
  # menus, one fresh open per size (list menu, then diff menu)
  for s in $SIZES; do "$HX" size capE-c "${s%x*}" "${s#*x}"; sleep 0.6
    ct capE-c "Item 1 ·"; k capE-c M-m; sleep 0.5; "$HX" cap capE-c "$OUT/comparer-menu/${s}__list-menu-open"; k capE-c Escape; done
  for s in $SIZES; do "$HX" size capE-c "${s%x*}" "${s#*x}"; sleep 0.6
    ct capE-c "Item 1 diff"; k capE-c M-m; sleep 0.5; "$HX" cap capE-c "$OUT/comparer-menu/${s}__diff-menu-open"; k capE-c Escape; done
  "$HX" size capE-c 120 40; sleep 0.5
  # identical items: compare an item with itself is not possible from the UI; remove one then compare -> toast
  ct capE-c "Item 1 ·"; k capE-c M-m; sleep 0.4; ct capE-c "Remove item"; sleep 0.4
  k capE-c M-w; sleep 0.6
  shot3 capE-c comparer identical-same-item
  "$HX" stop capE-c >/dev/null 2>&1
}

###################################################################### hostile (own --temp project + hostile origin)
hostile() {
  local PP=21400 OP=21401 n
  python3 -I "$AUD/tools/hostile_origin.py" $OP >/dev/null 2>&1 & HOSTILE_PID=$!
  sleep 1
  "$HX" stop capE-h >/dev/null 2>&1
  HX_PROXY_PORT=$PP "$HX" start capE-h 120 40 --temp; sleep 3
  for p in ansi wide long binary; do curl -s -o /dev/null -m 8 -x http://127.0.0.1:$PP http://127.0.0.1:$OP/$p; done
  k capE-h C-g; k capE-h Enter; sleep 0.5
  # responses of rows 1 (/ansi) and 2 (/wide)
  k capE-h Down; send_menu capE-h "Send to Comparer (response)"
  k capE-h Down; send_menu capE-h "Send to Comparer (response)"
  goto capE-h c; untour capE-h
  k capE-h M-w; sleep 1
  shot2 capE-h comparer hostile-ansi
  k capE-h M-b; sleep 1
  shot2 capE-h comparer hostile-ansi-bytes
  # /long (row 3) vs /binary (row 4)
  k capE-h C-g; k capE-h Enter
  k capE-h Down; send_menu capE-h "Send to Comparer (response)"
  k capE-h Down; send_menu capE-h "Send to Comparer (response)"
  goto capE-h c
  k capE-h M-w; sleep 1.5
  shot2 capE-h comparer hostile-long
  k capE-h M-b; sleep 1.5
  shot2 capE-h comparer hostile-binary
  k capE-h M-t; sleep 1; shot2 capE-h comparer hostile-binary-hex
  "$HX" stop capE-h >/dev/null 2>&1
  kill "$HOSTILE_PID" 2>/dev/null; HOSTILE_PID=""
}

case "${ONLY:-all}" in
  ritual) ritual;; transmuter) transmuter;; comparer) comparer;; hostile) hostile;;
  all) ritual; transmuter; comparer; hostile;;
esac

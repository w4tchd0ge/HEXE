#!/usr/bin/env bash
# capB: group 3 (dialogs, context menu, verbs) and group 18 (editor, render view).
# Usage: tools/cap/capB.sh before|after        Ports used: 21100-21199
. "$(dirname "$0")/lib.sh"
TAG=capB
SELF="$(cd "$(dirname "$0")" && pwd)"
PIDS=()
cleanup() { for p in "${PIDS[@]:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null; done
            for i in $TAG-d $TAG-cfg $TAG-h; do "$HX" stop "$i" >/dev/null 2>&1; done; }
trap cleanup EXIT

# ---- helpers -------------------------------------------------------------
scr() { "$HX" show "$1"; }
has() { scr "$1" | grep -qF -- "$2"; }
# clk <inst> <text> [button]: click the first on-screen occurrence of text
clk() { local i="$1" txt="$2" pos
  pos="$(scr "$i" | python3 -I -c '
import sys
t=sys.argv[1]
for n,l in enumerate(sys.stdin.read().split("\n"),1):
    c=l.find(t)
    if c>=0: print(c+1+min(len(t)//2,3),n); break' "$txt")"
  [ -n "$pos" ] || { echo "clk: not found: $txt" >&2; return 1; }
  "$HX" click "$i" $pos ${3:-0}; sleep "${SETTLE:-0.35}"; }
# tips: dismiss first-use tip strips / tour boxes without persisting anything odd
tips() { local i="$1" n=0
  while has "$i" "any key carries on" && [ $n -lt 4 ]; do k "$i" Enter; n=$((n+1)); done; }
# to_list: leave any overlay/exchange, land on the traffic list
to_list() { local i="$1"; k "$i" Escape; k "$i" Escape; k "$i" Escape; k "$i" M-H; }
# open_row <inst> <n>: open the nth traffic row as the full exchange (request focused)
open_row() { local i="$1" n="$2"; to_list "$i"; k "$i" Home
  local c=1; while [ $c -lt "$n" ]; do "$HX" keys "$i" Down; c=$((c+1)); done; sleep .3
  k "$i" Enter; tips "$i"; }
# focus_resp / focus_req: Tab until the wanted pane carries the focus mark
focus_resp() { local n=0; while ! has "$1" "▸ Response" && [ $n -lt 3 ]; do k "$1" Tab; n=$((n+1)); done; }
focus_req()  { local n=0; while ! has "$1" "▸ Request"  && [ $n -lt 3 ]; do k "$1" Tab; n=$((n+1)); done; }
# view <inst> raw|brief|hex : the request pane view (palette action; the response has no such switch)
view() { k "$1" C-p; t "$1" "View: $2"; k "$1" Enter; }
# selword <inst> <text>: double-click the word in the left (request) pane
selword() { clk "$1" "$2"; clk "$1" "$2"; }
# note <file> <text>: write a side note next to the captures (read by the index author)
note() { mkdir -p "$OUT/_notes"; printf '%s\n' "$2" >> "$OUT/_notes/$TAG.txt"; }

# =========================================================================
# Group 3: dialogs, context menu, verbs  (example project)
# =========================================================================
D=$TAG-d
fresh $D 120 40 --example
tips $D
# list focused, row 1 selected by default
k $D Home

# --- dlg-quit
k $D C-q
shot3 $D dlg-quit data
k $D Escape

# --- menu-pivot / ovl-context-menu (list row). Try to catch the loading row.
"$HX" keys $D '.'; "$HX" cap $D "$OUT/menu-pivot/120x40__loading-attempt"
sleep .5
shot3 $D menu-pivot menu-open
k $D Escape
# generic context menu on a list row, with a submenu (Highlight ▸)
k $D M-m
clk $D "Highlight" || true
k $D Right
shot3 $D ovl-context-menu submenu-open
k $D Escape; k $D Escape
# destructive dialog from the same menu (Delete…): key Delete on the row
k $D Delete
shot3 $D dlg-widget destructive-delete
k $D Escape

# --- Space menu verbs: variables…, hooks…
k $D Space; clk $D "variables…"
shot3 $D dlg-variables empty
k $D Escape
k $D Space; clk $D "hooks…"
shot3 $D menu-hooks empty
k $D Escape
# variables.toml with content is not seeded (would write into the instance dir): note only
# --- Space ▸ Act pipe row on a list row: unavailable ("not here"), the menu stays open
k $D Space; t $D v
shot $D ovl-space-menu pipe-not-here
k $D Escape

# --- Quick Cast, Selection submenu, pipe on a selection (request editor, raw view)
open_row $D 1
view $D raw
focus_req $D
# pipe with no selection (stdin = the whole message), via editor menu > Selection
k $D M-m; clk $D "Selection"; k $D Right; k $D Enter
shot3 $D ovl-prompt-line pipe-empty
k $D Enter
shot $D ovl-prompt-line pipe-error-empty
t $D 'wc -c'; k $D Enter; sleep .8
shot3 $D dlg-pipe-output data-message
k $D Escape
selword $D "Host:"
k $D M-m
shot3 $D ovl-context-menu editor-menu-selection
# Selection submenu
clk $D "Selection"; k $D Right
shot $D ovl-context-menu editor-submenu-selection
k $D Escape
clk $D "Quick Cast…" ; k $D Enter
shot3 $D menu-quick-cast data
k $D Escape
# no selection: Quick Cast disabled reason
k $D Escape; k $D M-m
shot $D menu-quick-cast disabled-nothing-selected
k $D Escape
# pipe with a selection
selword $D "Host:"
k $D M-m; clk $D "Selection"; k $D Right; k $D Enter
shot $D ovl-prompt-line pipe-selection
t $D 'wc -c'; k $D Enter; sleep .8
shot $D dlg-pipe-output data-selection
k $D Escape

# --- editor-widget in the example project (request/response, all views)
to_list $D; open_row $D 1
focus_req $D
shot3 $D editor-widget focus-request-raw
view $D brief; shot3 $D editor-widget request-brief
view $D hex;   shot3 $D editor-widget request-hex
view $D raw
selword $D "Host:"
shot3 $D editor-widget selection-word
k $D C-a
shot3 $D editor-widget selection-all
k $D Escape
k $D M-z;  shot $D editor-widget request-nowrap; k $D M-z
k $D M-l;  shot $D editor-widget request-no-linenumbers; k $D M-l
focus_resp $D
shot3 $D editor-widget focus-response-raw
# render view of the HTML response
k $D M-r
shot3 $D render-view html-text
k $D M-n
shot3 $D render-view html-source
k $D M-n
shot $D render-view html-cycle3
k $D M-r
# a JS / CSS response (non-HTML)
open_row $D 2; focus_resp $D
shot $D editor-widget response-js
k $D M-r; shot $D render-view js-or-text; k $D M-r
# editable editor: Recast request (preloaded by ctrl+r, never sent)
open_row $D 1; k $D C-r; sleep .6
shot3 $D editor-widget recast-editable
to_list $D
"$HX" stop $D

# --- dlg-config-broken (deliberately broken config.toml in the instance's own dir)
C=$TAG-cfg
"$HX" stop $C >/dev/null 2>&1
R=/home/user/.cache/hexe-ui-audit/$C
mkdir -p "$R/config"
printf '[proxy\nlisten = "127.0.0.1:21111"\nfoo = = 3\n' > "$R/config/config.toml"
"$HX" start $C 120 40 --example; sleep 3
shot3 $C dlg-config-broken data
k $C Escape
shot $C dlg-config-broken after-continue
"$HX" stop $C

# =========================================================================
# Group 18: editor + render view over hostile content (temp project)
# =========================================================================
H=$TAG-h
HP=21101; OP=21102; IP=21103
python3 -I "$AUD/tools/hostile_origin.py" $OP >/dev/null 2>&1 & PIDS+=($!)
python3 -I "$SELF/capB_origin.py" $IP >/dev/null 2>&1 & PIDS+=($!)
sleep 1
"$HX" stop $H >/dev/null 2>&1
HX_PROXY_PORT=$HP "$HX" start $H 120 40 --temp; sleep 3
# rows 1..8 in this order, 9 = /, 10 png, 11 svg, 12 empty
for p in ansi ansihdr wide long binary badutf json huge; do
  curl -s -o /dev/null -m 10 -x http://127.0.0.1:$HP http://127.0.0.1:$OP/$p; done
curl -s -o /dev/null -m 8 -x http://127.0.0.1:$HP http://127.0.0.1:$OP/
curl -s -o /dev/null -m 8 -x http://127.0.0.1:$HP http://127.0.0.1:$IP/img.png
curl -s -o /dev/null -m 8 -x http://127.0.0.1:$HP http://127.0.0.1:$IP/pic.svg
curl -s -o /dev/null -m 8 -x http://127.0.0.1:$HP http://127.0.0.1:$OP/empty
sleep 1.5
tips $H
to_list $H
shot3 $H editor-widget hostile-list-context

n=0
for p in ansi ansihdr wide long binary badutf json huge; do
  n=$((n+1))
  # Space menu and pivot over the hostile detail pane (list focused)
  to_list $H; k $H Home; c=1; while [ $c -lt $n ]; do "$HX" keys $H Down; c=$((c+1)); done; sleep .4
  if [ "$p" = ansi ] || [ "$p" = wide ] || [ "$p" = long ]; then
    k $H Space;  SIZES="120x40 80x24" shot3 $H ovl-space-menu hostile-$p-over; k $H Escape
    k $H M-m;    SIZES="120x40 80x24" shot3 $H ovl-context-menu hostile-$p-over; k $H Escape
  fi
  k $H Enter; tips $H
  focus_resp $H
  SIZES="120x40 80x24" shot3 $H editor-widget hostile-$p-raw
  [ "$p" = binary ] && { SIZES="120x40 80x24" shot3 $H editor-widget hostile-$p-hex; }
  # response editor menu over hostile text
  if [ "$p" = ansi ] || [ "$p" = wide ]; then
    k $H M-m; SIZES="120x40 80x24" shot3 $H ovl-context-menu hostile-$p-editor-menu; k $H Escape
  fi
  [ "$p" = long ] && { k $H M-z; SIZES="120x40 80x24" shot3 $H editor-widget hostile-$p-nowrap; k $H M-z; }
  # render view
  k $H M-r; sleep .8
  SIZES="120x40 80x24" shot3 $H render-view hostile-$p-render
  k $H M-n; sleep .5
  SIZES="120x40 80x24" shot3 $H render-view hostile-$p-render-next
  k $H M-n; k $H M-r
  k $H Escape
done
# hex view of the request pane (hostile origin request) and the empty body, real PNG, SVG
open_row $H 1; view $H hex; SIZES="120x40 80x24" shot3 $H editor-widget hostile-request-hex; view $H raw
open_row $H 12; focus_resp $H; shot3 $H editor-widget empty-body
k $H M-r; shot $H render-view empty-body-render; k $H M-r
open_row $H 10; focus_resp $H; shot3 $H editor-widget image-png-raw
k $H M-r; sleep 1.2; shot3 $H render-view image-png; k $H M-n; sleep 1; shot $H render-view image-png-next; k $H M-n; k $H M-r
open_row $H 11; focus_resp $H; shot3 $H editor-widget image-svg-raw
k $H M-r; sleep 1.2; shot3 $H render-view image-svg; k $H M-n; sleep 1; shot $H render-view image-svg-source; k $H M-n; k $H M-r
# pivot loading moment on a hostile row
to_list $H; k $H Home
"$HX" keys $H '.'; "$HX" cap $H "$OUT/menu-pivot/120x40__hostile-loading-attempt"; sleep .5
shot $H menu-pivot hostile-menu-open
k $H Escape
"$HX" stop $H

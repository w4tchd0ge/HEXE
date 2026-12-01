#!/usr/bin/env bash
# capC: audit groups 4 (Traffic) and 5 (Logger and Held).  Usage: tools/cap/capC.sh before|after
. "$(dirname "$0")/lib.sh"
CAPDIR="$AUD/tools/cap"
SCR="${TMPDIR:-/tmp}/capC-$$"; mkdir -p "$SCR"
PIDS=()
cleanup() { for p in "${PIDS[@]:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null; done
  for n in capC-ex capC-hz capC-ld capC-hd; do "$HX" stop "$n" >/dev/null 2>&1; done; rm -rf "$SCR"; }
trap cleanup EXIT

# ---- helpers -------------------------------------------------------------
# fresh_ok <inst> <cols> <rows> [args]: fresh, and retry once if the instance is not alive afterwards
fresh_ok() { fresh "$@"; if [ "$("$HX" alive "$1")" != yes ]; then echo "capC: $1 died on start, retrying" >&2; sleep 2; fresh "$@"; fi; }
esc() { "$HX" keys "$1" Escape; sleep 0.3; }
# to_list <inst>: Escape until the first screen row is a list context line (not an opened exchange or overlay)
to_list() { local i="$1" n l; for n in 1 2 3 4; do l="$("$HX" show "$i" | head -1)"
  case "$l" in *"Traffic  #"*|*"━"*) "$HX" keys "$i" Escape; sleep 0.3;; *) return 0;; esac; done; }
pal() { local i="$1"; shift; "$HX" keys "$i" C-p; sleep 0.4; "$HX" keys "$i" -l "$*"; sleep 0.4; "$HX" keys "$i" Enter; sleep 0.6; }
go_proxy()  { "$HX" keys "$1" M-H; sleep 0.6; }
go_ws()     { "$HX" keys "$1" M-W; sleep 0.6; }
go_held()   { "$HX" keys "$1" M-I; sleep 0.6; }
go_logger() { pal "$1" "Go to Logger"; }
# ctext <inst> <row 1-based> <text> : click the first occurrence of text on that screen row
ctext() { local c; c="$("$HX" show "$1" | sed -n "${2}p" | python3 -I -c 'import sys;l=sys.stdin.read();print(l.find(sys.argv[1])+1 if sys.argv[1] in l else 0)' "$3")"
  if [ "$c" -gt 0 ]; then "$HX" click "$1" "$((c+1))" "$2"; sleep 0.5; else echo "capC: no '$3' on row $2 of $1" >&2; fi; }
# shotN <inst> <id> <state> <setup-cmd> <teardown-cmd>: per size, from a fresh navigation of the same live
# instance: resize, run setup, capture, run teardown (use for overlays that do not survive a resize)
shotN() { local i="$1" id="$2" st="$3" su="$4" td="$5" s
  for s in $SIZES; do "$HX" size "$i" "${s%x*}" "${s#*x}"; sleep 0.6; to_list "$i"; eval "$su"; sleep 0.4
    "$HX" cap "$i" "$OUT/$id/${s}__${st}"; eval "$td"; sleep 0.3; done
  "$HX" size "$i" 120 40; sleep 0.4; }
# curl through a proxy: pc <proxyport> <url> [curl args]
pc() { local pp="$1" u="$2"; shift 2; curl -s -o /dev/null -m 8 -x "http://127.0.0.1:$pp" "$u" "$@"; }
open_row() { local i="$1" n="$2" j; "$HX" keys "$i" g; sleep 0.2; for ((j=1;j<n;j++)); do "$HX" keys "$i" Down; done; sleep 0.2; "$HX" keys "$i" Enter; sleep 0.7; }

# ===========================================================================
# A. Example project: Traffic, filter, menus, dialogs, peek, brief, sort, comment
# ===========================================================================
fresh_ok capC-ex 120 40 --example
sleep 4   # let the example recording finish
EX=capC-ex; SP=$(shop_port $EX); PP=$(proxy_port $EX)
shot3 $EX traffic-proxy initial-nosel                       # nothing selected yet
"$HX" keys $EX Down; sleep 0.5
shot3 $EX traffic-proxy focus-list                           # list focused, row selected, exchange beside
"$HX" keys $EX Enter; sleep 0.7
shot3 $EX traffic-exchange data                              # opened exchange
"$HX" keys $EX Tab; sleep 0.4; shot $EX traffic-exchange focus-response
"$HX" keys $EX Tab; sleep 0.4; shot $EX traffic-exchange focus-request
# brief / raw / hex of the request switch, in the opened exchange (palette: View: brief|raw|hex)
for v in raw hex brief; do pal $EX "View: $v"; sleep 0.4; shot3 $EX view-brief "exchange-$v"; done
to_list $EX
# 'v' with the list focused: >=100 cols moves focus to the exchange beside the list
"$HX" keys $EX v; sleep 0.4; shot $EX traffic-exchange focus-editor-v; to_list $EX
# peek: v toggles it (<100 cols: under the list; >=110 side by side)
shotN $EX traffic-peek data '"$HX" keys $EX v' '"$HX" keys $EX v'
shotN $EX traffic-peek raw 'pal $EX "View: raw"; "$HX" keys $EX v' '"$HX" keys $EX v; pal $EX "View: brief"'
# row context menu / pivot menu / delete dialog (per size: they close on resize)
shotN $EX traffic-row-menu menu-open '"$HX" keys $EX M-m' 'to_list $EX'
shotN $EX traffic-row-menu pivot-menu '"$HX" keys $EX .' 'to_list $EX'
shotN $EX dlg-history-delete confirm '"$HX" keys $EX Delete' 'to_list $EX'
# Highlight colours h x1..4, comment c
"$HX" keys $EX g; "$HX" keys $EX Down; "$HX" keys $EX h; sleep 0.3
"$HX" keys $EX Down; "$HX" keys $EX h h; sleep 0.3
"$HX" keys $EX Down; "$HX" keys $EX h h h; sleep 0.3
"$HX" keys $EX Down; "$HX" keys $EX h h h h; sleep 0.3
shot3 $EX traffic-proxy highlight-colours
"$HX" keys $EX g; "$HX" keys $EX Down Down; "$HX" keys $EX c; sleep 0.4
"$HX" keys $EX -l 'check this login redirect: ünïcode 漢字 and a long long long long long comment text'; sleep 0.3
shot $EX traffic-filter comment-field-typing
"$HX" keys $EX Enter; sleep 0.5
shot3 $EX traffic-proxy comment-set
# filter slot
to_list $EX
"$HX" keys $EX /; sleep 0.4; shot3 $EX traffic-filter focused-empty
"$HX" keys $EX -l 'api'; sleep 0.8; shot3 $EX traffic-filter typing-api
"$HX" keys $EX Enter; sleep 0.6; shot3 $EX traffic-filter applied-api
"$HX" keys $EX x; sleep 0.4
"$HX" keys $EX /; "$HX" keys $EX -l 'zzz-no-such-thing'; "$HX" keys $EX Enter; sleep 0.8
shot3 $EX traffic-filter no-match
"$HX" keys $EX x; sleep 0.5
shot $EX traffic-filter cleared-by-x
# quick-filter chips: row 1 of the lens context line. Chips present depend on width; click what is there.
for s in 80x24 120x40 200x60; do
  "$HX" size $EX ${s%x*} ${s#*x}; sleep 0.6
  for c in 2xx 3xx 4xx 5xx static scope; do
    if "$HX" show $EX | sed -n 1p | grep -q "$c"; then
      ctext $EX 1 "$c"; sleep 0.5; shot $EX traffic-filter "chip-$c"; "$HX" keys $EX x; sleep 0.4
    else echo "capC: chip $c not shown at $s" >&2; fi
  done
  "$HX" keys $EX x; sleep 0.3
done
"$HX" size $EX 120 40; sleep 0.5
# search bodies (Space > Find ;)
to_list $EX
"$HX" keys $EX Space; sleep 0.3; "$HX" keys $EX ';'; sleep 0.5; shot $EX traffic-filter search-bodies-field
"$HX" keys $EX -l 'Acme'; "$HX" keys $EX Enter; sleep 0.8; shot $EX traffic-filter search-bodies-applied; "$HX" keys $EX x; sleep 0.3
# Space menu on a Traffic row (Act column populated); mode menu
"$HX" keys $EX g; "$HX" keys $EX Down Down; "$HX" keys $EX Space; sleep 0.5; shot $EX traffic-proxy space-menu-open; "$HX" keys $EX Escape; sleep 0.3
"$HX" keys $EX F8; sleep 0.5; shot $EX traffic-proxy mode-menu-open; "$HX" keys $EX Escape; sleep 0.3
# mark rows: Mode menu m, Space marks, then Act on marked (Enter) -> menu-marked
"$HX" keys $EX F8; sleep 0.3; "$HX" keys $EX m; sleep 0.4; "$HX" keys $EX Space Down Space Down Space; sleep 0.4; shot3 $EX traffic-proxy mark-rows-3-marked
"$HX" keys $EX Enter; sleep 0.5; shot $EX traffic-row-menu marked-menu; "$HX" keys $EX Escape; sleep 0.3; "$HX" keys $EX Escape; sleep 0.3
# refused origin in the example project: a non-shop origin (hostile origin, loopback) is refused by policy
python3 -I "$AUD/tools/hostile_origin.py" 21210 >/dev/null 2>&1 & PIDS+=($!); sleep 0.8
pc $PP http://127.0.0.1:21210/ansi; pc $PP http://127.0.0.1:21210/; sleep 1
to_list $EX
"$HX" keys $EX g; sleep 0.4
shot3 $EX traffic-proxy refused-origin-list
"$HX" keys $EX /; "$HX" keys $EX -l '21210'; "$HX" keys $EX Enter; sleep 0.6; "$HX" keys $EX g; sleep 0.3
shot $EX traffic-proxy refused-origin-filtered
"$HX" keys $EX Enter; sleep 0.7; shot3 $EX traffic-exchange error-refused-origin; to_list $EX
"$HX" keys $EX x; sleep 0.3
# sort states (last: the sort sticks to the instance)
"$HX" keys $EX g; "$HX" keys $EX s; sleep 0.5; shot3 $EX traffic-proxy sort-next-col
"$HX" keys $EX S; sleep 0.5; shot3 $EX traffic-proxy sort-reversed
"$HX" keys $EX s s s; sleep 0.5; shot $EX traffic-proxy sort-third-col
shotN $EX traffic-row-menu header-menu-open 'ctext $EX 2 Status' 'to_list $EX'
pal $EX "Sort history by #"; sleep 0.4; shot $EX traffic-proxy sort-by-id
# WebSockets view empty (the example project has none)
go_ws $EX; sleep 0.5; shot3 $EX traffic-sockets empty
go_proxy $EX

# ===========================================================================
# B. Logger (Traffic > all) on the example project
# ===========================================================================
# a request that is not from the proxy would need Recast; keep to proxy rows here
go_logger $EX; sleep 0.8; to_list $EX
shot3 $EX traffic-all data
"$HX" keys $EX Down; sleep 0.4; shot3 $EX traffic-all focus-list
"$HX" keys $EX Enter; sleep 0.7; shot3 $EX traffic-all exchange-open; to_list $EX
"$HX" keys $EX Tab; sleep 0.4; shot $EX traffic-all focus-next-pane; "$HX" keys $EX BTab; sleep 0.3
"$HX" keys $EX /; "$HX" keys $EX -l 'status:abc'; "$HX" keys $EX Enter; sleep 0.8; shot3 $EX traffic-all filter-invalid
"$HX" keys $EX x; sleep 0.3; "$HX" keys $EX /; "$HX" keys $EX -l 'status:404'; "$HX" keys $EX Enter; sleep 0.8; shot3 $EX traffic-all filter-structured
"$HX" keys $EX x; sleep 0.3; "$HX" keys $EX /; "$HX" keys $EX -l 'zzz-nothing'; "$HX" keys $EX Enter; sleep 0.8; shot3 $EX traffic-all no-match
"$HX" keys $EX x; sleep 0.4
"$HX" keys $EX p; sleep 0.5; shot3 $EX traffic-all paused; "$HX" keys $EX p; sleep 0.4
shotN $EX traffic-row-menu logger-row-menu '"$HX" keys $EX M-m' 'esc $EX'
shotN $EX dlg-history-delete logger-delete-request '"$HX" keys $EX Delete' 'esc $EX'
pal $EX "Logger: Toggle log filter: Recast"; sleep 0.5; shot $EX traffic-all chip-recast-off
pal $EX "Logger: Toggle log filter: Recast"
# clear dialog
shotN $EX dlg-logger-clear confirm 'pal $EX "Logger: Clear the log"' 'esc $EX'
pal $EX "Logger: Clear the log"; "$HX" keys $EX Tab; sleep 0.3; shot $EX dlg-logger-clear focus-second-button; "$HX" keys $EX Escape; sleep 0.3
pal $EX "Logger: Clear the log"; sleep 0.4; "$HX" keys $EX Enter; sleep 0.5; shot $EX dlg-logger-clear default-button-enter
pal $EX "Logger: Clear the log"; sleep 0.4; "$HX" keys $EX y; sleep 0.8; shot3 $EX traffic-all cleared-empty
pal $EX "Logger: Show cleared and paused"; sleep 0.6; shot $EX traffic-all show-cleared-again
go_proxy $EX

# ===========================================================================
# C. Held lens (intercept) on the example project
# ===========================================================================
go_held $EX; sleep 0.6
shot3 $EX held intercept-off-empty
shotN $EX held-menu empty-queue '"$HX" keys $EX M-m' 'esc $EX'
"$HX" keys $EX C-t; sleep 0.6; shot3 $EX held intercept-on-empty
# park a request
( curl -s -o /dev/null -m 60 -x "http://127.0.0.1:$PP" "http://127.0.0.1:$SP/search?q=parked&sort=name" -H 'X-Audit: held-1' >/dev/null 2>&1 & )
sleep 1.5
shot3 $EX held parked-one
( curl -s -o /dev/null -m 60 -x "http://127.0.0.1:$PP" "http://127.0.0.1:$SP/api/v1/users/42" -H 'X-Audit: held-2' >/dev/null 2>&1 & )
( curl -s -o /dev/null -m 60 -x "http://127.0.0.1:$PP" -X POST "http://127.0.0.1:$SP/api/v1/cart" -d '{"sku":"A1","qty":2}' -H 'Content-Type: application/json' >/dev/null 2>&1 & )
sleep 1.5
shot3 $EX held parked-three
"$HX" keys $EX Tab; sleep 0.4; shot $EX held focus-next-pane
"$HX" keys $EX Tab; sleep 0.4; shot $EX held focus-next-pane-2
"$HX" keys $EX Tab; sleep 0.4; shot $EX held focus-next-pane-3
"$HX" keys $EX Tab; sleep 0.4; shot $EX held focus-next-pane-4
go_held $EX; sleep 0.5
shotN $EX held-menu message-open '"$HX" keys $EX M-m' 'esc $EX'
# edit: focus the editor and type
"$HX" keys $EX Enter; sleep 0.5; shot $EX held enter-pressed
"$HX" keys $EX -l 'EDIT-ME '; sleep 0.4; shot3 $EX held edited
# Content-Length framing warning: add a byte to a POST body is hard; try typing into the body of the cart request later
esc $EX
"$HX" keys $EX C-f; sleep 0.8; shot $EX held forwarded-one
"$HX" keys $EX C-d; sleep 0.8; shot $EX held dropped-one
shot3 $EX held after-drop
go_held $EX
"$HX" keys $EX C-t; sleep 0.6; shot $EX held intercept-toggled-off
"$HX" keys $EX C-t; sleep 0.4
# responses on + Forward all
( curl -s -o /dev/null -m 60 -x "http://127.0.0.1:$PP" "http://127.0.0.1:$SP/account" >/dev/null 2>&1 & ); sleep 1.2
pal $EX "Toggle intercepting responses"; sleep 0.5; shot $EX held responses-on
pal $EX "Forward all intercepted"; sleep 1; shot $EX held forward-all
"$HX" keys $EX C-t; sleep 0.3
"$HX" stop $EX

# ===========================================================================
# D. Hostile content in a throwaway project
# ===========================================================================
export HX_PROXY_PORT=21201
python3 -I "$AUD/tools/hostile_origin.py" 21200 >/dev/null 2>&1 & PIDS+=($!)
python3 -I "$CAPDIR/ws_origin.py" serve 21202 >/dev/null 2>&1 & PIDS+=($!)
sleep 0.8
fresh_ok capC-hz 120 40 --temp
HZ=capC-hz; HP=21201; HO=21200
shot3 $HZ traffic-proxy empty-temp
shot3 $HZ traffic-filter empty-temp-no-rows
go_ws $HZ; shot3 $HZ traffic-sockets empty-temp
go_proxy $HZ
go_held $HZ; shot3 $HZ held empty-temp-intercept-off; go_proxy $HZ
go_logger $HZ; shot3 $HZ traffic-all empty-temp; go_proxy $HZ
for p in ansi ansihdr wide long binary badutf setcookie json empty; do pc $HP "http://127.0.0.1:$HO/$p"; done
pc $HP "http://127.0.0.1:$HO/%1b%5b31mred/%E6%BC%A2%E5%AD%97?q=%F0%9F%98%80" -H $'X-Evil: a\tb'
LONGP="$(python3 -I -c 'print("a"*3000)')"
pc $HP "http://127.0.0.1:$HO/$LONGP?x=1"
pc $HP "http://127.0.0.1:$HO/a%00b%0d%0ainjected%20header/%C0%AF%FF?k=%00%1b%5b2J"
sleep 1.5
# row numbers: 1 ansi 2 ansihdr 3 wide 4 long 5 binary 6 badutf 7 setcookie 8 json 9 empty 10 awkward 11 longpath 12 nulpath
shot3 $HZ traffic-proxy hostile-list
"$HX" keys $HZ g; sleep 0.3
n=0
for st in ansi ansihdr wide long binary badutf setcookie json empty awkward longpath nulpath; do
  n=$((n+1)); open_row $HZ $n
  for s in 120x40 80x24; do "$HX" size $HZ ${s%x*} ${s#*x}; sleep 0.6; "$HX" cap $HZ "$OUT/traffic-exchange/${s}__hostile-$st"; done
  "$HX" size $HZ 120 40; sleep 0.4
  if [ "$n" -le 7 ]; then "$HX" size $HZ 200 60; sleep 0.6; "$HX" cap $HZ "$OUT/traffic-exchange/200x60__hostile-$st"; "$HX" size $HZ 120 40; sleep 0.4; fi
  to_list $HZ
done
# hostile in raw / hex of the request switch (ansi, binary)
open_row $HZ 1; pal $HZ "View: raw"; sleep 0.4; shot $HZ view-brief hostile-ansi-raw
pal $HZ "View: hex"; sleep 0.4; shot $HZ view-brief hostile-ansi-hex; pal $HZ "View: brief"; to_list $HZ
# hostile peek
"$HX" keys $HZ g; "$HX" keys $HZ Down Down; shotN $HZ traffic-peek hostile-wide '"$HX" keys $HZ v' '"$HX" keys $HZ v'
# hostile in Logger and Held-less views
go_logger $HZ; shot3 $HZ traffic-all hostile-list; go_proxy $HZ
# the hostile origin's filter text: awkward bytes in the filter field
"$HX" keys $HZ /; "$HX" keys $HZ -l $'a\tb \xe6\xbc\xa2 \xf0\x9f\x98\x80'; sleep 0.6; shot $HZ traffic-filter hostile-bytes-typed; "$HX" keys $HZ Escape; sleep 0.3
"$HX" keys $HZ /; "$HX" keys $HZ -l "$(python3 -I -c 'print("w"*300)')"; sleep 0.8; shot $HZ traffic-filter hostile-long-filter; "$HX" keys $HZ Enter; sleep 0.5; shot $HZ traffic-filter hostile-long-filter-applied; "$HX" keys $HZ x; sleep 0.3
# comment with hostile text
"$HX" keys $HZ g; "$HX" keys $HZ c; "$HX" keys $HZ -l $'\x1b[31mred\x1b[0m 漢字 😀'; "$HX" keys $HZ Enter; sleep 0.5; shot3 $HZ traffic-proxy hostile-comment
# WebSockets with data
python3 -I "$CAPDIR/ws_origin.py" client $HP 21202 >/dev/null 2>&1; sleep 1
go_ws $HZ; sleep 0.6; shot3 $HZ traffic-sockets data
"$HX" keys $HZ Down; sleep 0.4; shot3 $HZ traffic-sockets focus-list
"$HX" keys $HZ Down Down Down; "$HX" keys $HZ Enter; sleep 0.6; shot $HZ traffic-sockets enter-pressed; "$HX" keys $HZ Escape; sleep 0.3; "$HX" keys $HZ v; sleep 0.6; shot3 $HZ traffic-sockets message-peek; "$HX" keys $HZ v; sleep 0.3
"$HX" keys $HZ b; sleep 0.5; shot $HZ traffic-sockets hex-view; "$HX" keys $HZ b
for k in t m e; do "$HX" keys $HZ $k; sleep 0.5; shot $HZ traffic-sockets "filter-$k"; "$HX" keys $HZ x; sleep 0.3; done
"$HX" keys $HZ /; "$HX" keys $HZ -l 'zzz-none'; "$HX" keys $HZ Enter; sleep 0.8; shot3 $HZ traffic-sockets no-match; "$HX" keys $HZ x; sleep 0.3
shotN $HZ traffic-sockets row-menu '"$HX" keys $HZ M-m' 'esc $HZ'
go_proxy $HZ
# Held with a hostile request parked
go_held $HZ; "$HX" keys $HZ C-t; sleep 0.5
( curl -s -o /dev/null -m 40 -x "http://127.0.0.1:$HP" "http://127.0.0.1:$HO/%1b%5b31mred/%E6%BC%A2%E5%AD%97?q=%F0%9F%98%80" -H $'X-Evil: a\tb' -H 'X-Long: '"$(python3 -I -c 'print("L"*400)')" >/dev/null 2>&1 & )
sleep 1.5; shot3 $HZ held hostile-parked
"$HX" keys $HZ C-d; sleep 0.5; "$HX" keys $HZ C-t; sleep 0.3
"$HX" stop $HZ

# ===========================================================================
# E. Loading and error rows (pending /slow, /hang, reset)
# ===========================================================================
fresh_ok capC-ld 120 40 --temp
LD=capC-ld
( curl -s -o /dev/null -m 25 -x "http://127.0.0.1:$HP" "http://127.0.0.1:$HO/slow" >/dev/null 2>&1 & )
( curl -s -o /dev/null -m 20 -x "http://127.0.0.1:$HP" "http://127.0.0.1:$HO/hang" >/dev/null 2>&1 & )
sleep 2
shot3 $LD traffic-proxy pending-not-listed      # two requests in flight (/slow 6 s, /hang): are they listed yet?
go_logger $LD; shot3 $LD traffic-all pending-not-listed; go_proxy $LD
sleep 5
shot $LD traffic-proxy slow-just-finished
pc $HP "http://127.0.0.1:$HO/reset"; sleep 1
"$HX" keys $LD G; sleep 0.4; shot3 $LD traffic-proxy error-reset
"$HX" keys $LD Enter; sleep 0.7
for s in 120x40 80x24; do "$HX" size $LD ${s%x*} ${s#*x}; sleep 0.6; "$HX" cap $LD "$OUT/traffic-exchange/${s}__error-reset"; done
"$HX" size $LD 120 40; sleep 0.4; to_list $LD
go_logger $LD; shot3 $LD traffic-all error-reset; go_proxy $LD
sleep 14   # curl gives up on /hang (-m 20): the client closes the connection
shot $LD traffic-proxy hang-client-gave-up
"$HX" keys $LD g; "$HX" keys $LD Down Down Down; "$HX" keys $LD Enter; sleep 0.7
for s in 120x40 80x24; do "$HX" size $LD ${s%x*} ${s#*x}; sleep 0.6; "$HX" cap $LD "$OUT/traffic-exchange/${s}__hang-client-gave-up"; done
"$HX" size $LD 120 40; sleep 0.4; to_list $LD
"$HX" stop $LD

# F. Proxy port in use: the 8080 listener clash state (second instance on the same port)
python3 -I -c 'import socket,time;s=socket.socket();s.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1);s.bind(("127.0.0.1",21220));s.listen(1);time.sleep(25)' & PIDS+=($!)
sleep 0.5
HX_PROXY_PORT=21220 fresh_ok capC-hd 120 40 --temp
shot3 capC-hd traffic-proxy listener-port-in-use
"$HX" keys capC-hd M-W; sleep 0.6; shot capC-hd traffic-sockets listener-port-in-use
"$HX" stop capC-hd
# G. Classic shell (proxy-history-classic): config.toml in the instance's own config dir
"$HX" stop capC-cl >/dev/null 2>&1
mkdir -p /home/user/.cache/hexe-ui-audit/capC-cl/config
printf '[ui]\nshell = "classic"\n' > /home/user/.cache/hexe-ui-audit/capC-cl/config/config.toml
"$HX" start capC-cl 120 40 --example; sleep 6
"$HX" keys capC-cl Down Down; sleep 0.5
shot3 capC-cl proxy-history-classic data
"$HX" keys capC-cl /; "$HX" keys capC-cl -l 'zzz'; "$HX" keys capC-cl Enter; sleep 0.6; shot capC-cl proxy-history-classic no-match
"$HX" keys capC-cl x; sleep 0.3
"$HX" stop capC-cl

# H. Mouse: click a row, click a chip, double click (opens?), click the exchange switch
fresh_ok capC-ex 120 40 --example; sleep 3
"$HX" click capC-ex 12 6; sleep 0.6; shot capC-ex traffic-proxy mouse-click-row
"$HX" click capC-ex 12 6; sleep 0.6; shot capC-ex traffic-exchange mouse-second-click-row
to_list capC-ex
"$HX" click capC-ex 70 5; sleep 0.6; shot capC-ex traffic-proxy mouse-click-in-exchange-pane
"$HX" click capC-ex 12 8 2; sleep 0.6; shot capC-ex traffic-row-menu mouse-right-click
to_list capC-ex
"$HX" wheel capC-ex 12 10 down; "$HX" wheel capC-ex 12 10 down; sleep 0.4; shot capC-ex traffic-proxy mouse-wheel-down
"$HX" drag capC-ex 57 10 80 10; sleep 0.6; shot capC-ex traffic-proxy mouse-drag-divider
"$HX" stop capC-ex
echo "capC $PHASE done"

#!/usr/bin/env bash
# capG: groups 12 (Jobs and Scanner) and 13 (Findings). Usage: capG.sh before|after
# Port range 21600-21699 (hostile project proxy 21601, hostile origin 21602).
. "$(dirname "$0")/lib.sh"

EX=capG-ex       # example project instance
HO=capG-ho       # --temp project fed from the hostile origin
HPROXY=21601
HORIGIN=21602
ORIGIN_PID=""

cleanup() {
  "$HX" stop "$EX" >/dev/null 2>&1
  "$HX" stop "$HO" >/dev/null 2>&1
  [ -n "$ORIGIN_PID" ] && kill "$ORIGIN_PID" 2>/dev/null
}
trap cleanup EXIT

pal() { k "$1" C-p; t "$1" "$2"; k "$1" Enter; }   # palette: run action by name
esc() { k "$1" Escape; }
go() { k "$1" C-g; k "$1" "$2"; k "$1" Escape; }   # Go-to menu (ctrl+g, works in editors too) then letter: t traffic, f findings, j jobs, m map
scans() { k "$1" M-S; }                            # alt+shift+s, Jobs > scans
# open a row of Traffic in the exchange view and switch on insertion mode
reveal() { k "$1" Enter; k "$1" F9; }

if [ "${ONLY:-}" != ho ]; then
# ---------------------------------------------------------------- example project
fresh "$EX" 120 40 --example
P=$(proxy_port "$EX"); S=$(shop_port "$EX")

# Jobs, empty (first visit shows the tour box)
go "$EX" j
shot "$EX" jobs first-visit-tour
esc "$EX"
shot3 "$EX" jobs empty-example
k "$EX" n
shot3 "$EX" jobs new-refused-example
esc "$EX"
"$HX" click "$EX" 40 8 2; sleep 0.5
shot3 "$EX" jobs-menu menu-open-example
esc "$EX"

# scans, empty
scans "$EX"
esc "$EX"
shot3 "$EX" scans empty

# insertion mode on a Traffic row: row 6 = GET /search?q=hexe..., 9 points
go "$EX" t
k "$EX" Down Down Down Down Down Down
reveal "$EX"
shot3 "$EX" mode-insertion data-path-segment
k "$EX" Tab
shot3 "$EX" mode-insertion data-param-value
# marks
k "$EX" m; k "$EX" Tab; k "$EX" m
shot "$EX" mode-insertion marked-two
k "$EX" x
k "$EX" BTab
# checks dropdown for a param value
k "$EX" Enter
shot3 "$EX" menu-insertion-checks menu-open-param-value
esc "$EX"
# Host header point (header:Host, narrower list)
k "$EX" Tab Tab Tab
k "$EX" Enter
shot3 "$EX" menu-insertion-checks menu-open-host-header
esc "$EX"
# last point (cookie)
k "$EX" Tab Tab Tab Tab
k "$EX" Enter
shot "$EX" menu-insertion-checks menu-open-cookie
esc "$EX"
# scan 1: Host header check on the Host point (first row of its list)
k "$EX" BTab BTab BTab BTab
k "$EX" Enter Enter
sleep 3
# scan 2: reflected-input check on param q (8th row of its list, severity order)
k "$EX" BTab BTab BTab
k "$EX" Enter
k "$EX" Down Down Down Down Down Down Down Enter
sleep 3
shot "$EX" mode-insertion after-scan-tip
esc "$EX"; esc "$EX"
scans "$EX"; esc "$EX"
shot3 "$EX" scans data-issues
# task list focused (row 2 = the reflected-input scan), menus, dialogs
k "$EX" Down
shot "$EX" scans focus-tasks-row2
"$HX" click "$EX" 10 5 2; sleep 0.5
shot3 "$EX" scans-menu task-menu
esc "$EX"
k "$EX" R
sleep 0.5
shot3 "$EX" dlg-scan-rerun form
esc "$EX"
k "$EX" Delete
shot "$EX" dlg-scan-cancel finished-task-delete
esc "$EX"
# issues pane focused, issue menu, detail with evidence
k "$EX" Tab
shot "$EX" scans focus-issues
"$HX" click "$EX" 80 5 2; sleep 0.5
shot3 "$EX" scans-menu issue-menu
esc "$EX"
k "$EX" Enter
shot3 "$EX" scans issue-detail-evidence
esc "$EX"

# Findings: from a scan issue (Alt+F), then from a Traffic row
k "$EX" Tab
k "$EX" M-f
shot "$EX" findings toast-created-from-issue
esc "$EX"; esc "$EX"
go "$EX" t
k "$EX" Down Down Down Down Down Down
k "$EX" Escape
k "$EX" Space
shot "$EX" ovl-space-menu act-on-selected-row
esc "$EX"
k "$EX" M-f
shot "$EX" findings toast-created-from-traffic-row
k "$EX" M-F
esc "$EX"
shot3 "$EX" findings data-list-focus
k "$EX" Tab
shot3 "$EX" findings focus-detail
k "$EX" Down Down Down Down Down Down Down Down Down Down Down Down Down Down
shot3 "$EX" findings focus-detail-evidence-row
k "$EX" Tab
shot3 "$EX" findings focus-viewer
k "$EX" M-Right
shot "$EX" findings viewer-response
k "$EX" BTab; k "$EX" BTab
# right-click menus
"$HX" click "$EX" 10 6 2; sleep 0.5
shot3 "$EX" findings-menu list-menu
esc "$EX"
k "$EX" s
shot "$EX" findings-menu status-menu
esc "$EX"
k "$EX" Delete
shot3 "$EX" dlg-findings-confirm delete
esc "$EX"
pal "$EX" "export find"
shot3 "$EX" dlg-findings-transfer export
esc "$EX"
pal "$EX" "import find"
shot3 "$EX" dlg-findings-transfer import
esc "$EX"

"$HX" stop "$EX"

fi

# ---------------------------------------------------------------- hostile origin, --temp project
python3 -I "$AUD/tools/hostile_origin.py" "$HORIGIN" >/dev/null 2>&1 &
ORIGIN_PID=$!
sleep 1
HX_PROXY_PORT=$HPROXY fresh "$HO" 120 40 --temp
for p in / /ansi /wide '/search?q=hexe'; do
  curl -s -o /dev/null -m 8 -x "http://127.0.0.1:$HPROXY" "http://127.0.0.1:$HORIGIN$p"
done
curl -s -o /dev/null -m 10 -x "http://127.0.0.1:$HPROXY" "http://127.0.0.1:$HORIGIN/slow?q=1"
sleep 0.5

# Jobs in a normal project: empty, the new-job dialog per tool (none installed here), browser strip
go "$HO" j
esc "$HO"
shot3 "$HO" jobs empty-temp
k "$HO" n; sleep 5
shot3 "$HO" dlg-jobs-new first-open
t "$HO" "127.0.0.1"
shot "$HO" dlg-jobs-new target-typed
k "$HO" Enter
shot "$HO" dlg-jobs-new command-review-stacked
esc "$HO"; esc "$HO"
"$HX" click "$HO" 40 8 2; sleep 0.5
shot3 "$HO" jobs-menu menu-open-temp
esc "$HO"
pal "$HO" "Open HEXE's browser"
shot3 "$HO" jobs-browser no-display
esc "$HO"
pal "$HO" "browser profile"
shot "$HO" jobs-browser reset-profile-dialog
esc "$HO"
pal "$HO" "hosts HEXE's browser refused"
shot "$HO" jobs-browser refused-hosts-menu
esc "$HO"

# findings from the /ansi and /wide exchanges (Traffic rows 2 and 3)
go "$HO" t
k "$HO" Down Down
k "$HO" M-f
k "$HO" Down
k "$HO" M-f
k "$HO" M-F
esc "$HO"
SIZES="120x40 80x24"
shot3 "$HO" findings hostile-two-findings-list
k "$HO" Tab
# wide title and a 300-character line
k "$HO" Enter
t "$HO" ""
"$HX" paste "$HO" "$(printf '宽字符漢字かな😀👨‍👩‍👧 cafe\xcc\x81 ＡＢＣ %s' "$(printf 'x%.0s' $(seq 1 300))")"
sleep 0.5
shot "$HO" findings hostile-wide-title-editing
k "$HO" Enter
shot3 "$HO" findings hostile-wide-title-detail
k "$HO" BTab
shot3 "$HO" findings hostile-wide-title-list
k "$HO" Tab
k "$HO" Down Down Down Down Down Down Down Down Down Down Down Down Down Down
k "$HO" Tab
shot3 "$HO" findings hostile-wide-evidence-request
k "$HO" M-Right
shot3 "$HO" findings hostile-wide-evidence-response
k "$HO" BTab; k "$HO" BTab
k "$HO" Down
k "$HO" Tab
k "$HO" Down Down Down Down Down Down Down Down Down Down Down Down Down Down
k "$HO" Tab
shot3 "$HO" findings hostile-ansi-evidence-request
k "$HO" M-Right
shot3 "$HO" findings hostile-ansi-evidence-response
SIZES="120x40 80x24 200x60"

# scanning: out of scope first (refused), then add the host to scope and scan again
go "$HO" t
k "$HO" Down
k "$HO" Enter
k "$HO" F9; k "$HO" Tab; k "$HO" Enter
k "$HO" Enter
sleep 1
esc "$HO"; esc "$HO"
scans "$HO"; esc "$HO"
shot3 "$HO" scans rejected-out-of-scope
go "$HO" m
esc "$HO"
k "$HO" a
shot "$HO" dlg-scope-confirm add-host-for-scan
k "$HO" Enter
go "$HO" t
k "$HO" Enter
k "$HO" F9; k "$HO" Tab; k "$HO" Enter
k "$HO" Down Down Down Down Down Down Down Down Down Down Enter
sleep 3
esc "$HO"; esc "$HO"
scans "$HO"; esc "$HO"
k "$HO" Tab
shot3 "$HO" scans hostile-reflect-issues
k "$HO" Enter
shot3 "$HO" scans hostile-issue-evidence
esc "$HO"

# a running scan: /slow answers after 6 s, so six requests take ~36 s
go "$HO" t
k "$HO" Down
k "$HO" Enter
k "$HO" F9; k "$HO" Tab; k "$HO" Enter
k "$HO" Down Down Down Down Down Down Down Enter
esc "$HO"; esc "$HO"
scans "$HO"; esc "$HO"
shot3 "$HO" scans running
k "$HO" BTab; k "$HO" Down Down
shot "$HO" scans running-task-selected
k "$HO" Delete
shot3 "$HO" dlg-scan-cancel running-confirm
k "$HO" y
sleep 8
shot "$HO" scans after-cancel-confirm


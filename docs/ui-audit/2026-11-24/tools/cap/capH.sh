#!/usr/bin/env bash
# capH: groups 14 Signals, 15 Apprentice, 16 Settings/Extensions/Dashboard.
# Usage: tools/cap/capH.sh before|after
# Ports used by me: 21701 (proxy of the --temp instance), 21702 (hostile origin), 21703 (broken-config proxy).
# The Apprentice MCP server (fixed port 127.0.0.1:8072, loopback only) is started once in
# section E and halted again before the script ends (trap).
. "$(dirname "$0")/lib.sh"

ORIGIN_PID=""
cleanup() {
  [ -n "$ORIGIN_PID" ] && kill "$ORIGIN_PID" 2>/dev/null
  for n in capH-ex capH-t capH-b capH-p; do "$HX" stop "$n" >/dev/null 2>&1; done
}
trap cleanup EXIT

# pal <inst> <text> : open the palette, type, run the first hit
pal() { k "$1" C-p; t "$1" "$2"; SETTLE=0.3 k "$1" Enter; sleep 0.4; }
# tour <inst> : dismiss a first-visit tour box if one is showing
tour() { if "$HX" show "$1" | grep -q 'Tour ·'; then k "$1" Escape; fi; }
# note: a state that does not survive a resize is captured with shot (current size only)

# ---------------------------------------------------------------- A. example project: Signals, Apprentice (Off)
fresh capH-ex 120 40 --example
# signals-oracle: first visit shows a tour box over the Off screen
pal capH-ex "Go to Signals"
shot3 capH-ex signals-oracle off-with-tour
tour capH-ex
shot3 capH-ex signals-oracle off
pal capH-ex "Copy new Oracle payload";  shot capH-ex signals-oracle off-copy-payload-toast
pal capH-ex "Poll Oracle now";          shot capH-ex signals-oracle off-poll-toast
# payloads view and consent dialog: not reachable while Off; capture what the keys do
k capH-ex P;                             shot capH-ex signals-oracle-payloads off-shift-p-no-view
pal capH-ex "Show Oracle payloads";      shot capH-ex signals-oracle-payloads off-palette-no-view
# canary: empty, then the new-canary prompt
pal capH-ex "Go to Canary"
tour capH-ex
shot3 capH-ex signals-canary empty
k capH-ex n; shot capH-ex signals-canary new-prompt-empty-label
k capH-ex Escape
# Apprentice window and lens in the Off state
k capH-ex M-A
shot3 capH-ex ovl-apprentice off
k capH-ex Escape
# about menu: the line is inert while Off (needs an enabled prompt)
k capH-ex M-A
r=$("$HX" show capH-ex | grep -n '┃ about' | cut -d: -f1); [ -n "$r" ] && "$HX" click capH-ex 56 "$r" && sleep 0.4
shot capH-ex menu-apprentice-about off-click-does-nothing
pal capH-ex "What the question is about"; shot capH-ex menu-apprentice-about off-palette-does-nothing
k capH-ex Escape
# lens
pal capH-ex "Go to Apprentice"
tour capH-ex
shot3 capH-ex apprentice-lens inbox-off
for v in thread activity cage memory; do
  k capH-ex M-Right
  shot3 capH-ex apprentice-lens "$v-off"
done
# activity filter prompt
k capH-ex M-Left; k capH-ex M-Left; k capH-ex /; shot capH-ex apprentice-lens activity-filter-prompt; k capH-ex Escape
# wide: rail + chip menu (chip is in the rail at >=150 columns; right click)
"$HX" size capH-ex 200 60; sleep 0.7
r=$("$HX" show capH-ex | grep -n '○ off' | head -1 | cut -d: -f1)
[ -n "$r" ] && "$HX" click capH-ex 5 "$r" 2 && sleep 0.5
shot capH-ex menu-apprentice-chip off-rail-right-click
k capH-ex Escape
"$HX" size capH-ex 120 40; sleep 0.5

# ---------------------------------------------------------------- B. example project: Settings pages
k capH-ex Escape
k capH-ex Space; k capH-ex ,
for _ in $(seq 25); do "$HX" keys capH-ex Up; done; sleep 0.3
SECS="Proxy Browser Display Mouse Clipboard Render Oracle Apprentice Scanner Jobs Findings Target Wordlists Startup Tutorial Logging Keymap Editors Tools Actions Project Files"
first=1
for s in $SECS; do
  if [ $first = 0 ]; then k capH-ex Down; fi
  first=0
  # the separator row "── read-only ──" is skipped by Down (checked in the index)
  shot3 capH-ex settings "sec-$(echo "$s" | tr 'A-Z' 'a-z')"
done
# keymap page (the last Down loop left the cursor on Files): go back with the section letter
for _ in $(seq 25); do "$HX" keys capH-ex Up; done; sleep 0.3
k capH-ex y
shot3 capH-ex settings-keymap global-default
k capH-ex Right; shot3 capH-ex settings-keymap context-next
k capH-ex Left;  # back to the Global context
k capH-ex /; t capH-ex 'quit'
shot capH-ex settings-keymap search-typing
k capH-ex Enter
shot3 capH-ex settings-keymap search-result
k capH-ex Enter
shot3 capH-ex settings-keymap rebind-prompt
k capH-ex Z
shot capH-ex settings-keymap rebind-got-key
k capH-ex Escape; k capH-ex Escape
k capH-ex /; t capH-ex 'zzzzqq'; k capH-ex Enter
shot capH-ex settings-keymap search-no-match
k capH-ex Escape; k capH-ex Escape
k capH-ex Escape
# Proxy section: focus variants, row menu, value menu, guard dialog, hostile text field
for _ in $(seq 25); do "$HX" keys capH-ex Up; done; sleep 0.3
shot capH-ex settings focus-sections
k capH-ex Enter; shot capH-ex settings focus-fields
"$HX" click capH-ex 40 4 2; sleep 0.5; shot capH-ex settings-menu row-menu-proxy-listen
k capH-ex Escape
k capH-ex Down; k capH-ex Down; k capH-ex Enter; sleep 0.5
shot3 capH-ex dlg-settings-guard verify-tls-toggle
k capH-ex Escape; sleep 0.3
k capH-ex Up; k capH-ex Up
# edit_field <inst> : Enter on the selected row; true only when the footer shows edit mode
edit_field() { k "$1" Enter; "$HX" show "$1" | tail -1 | grep -q 'Enter save'; }
if edit_field capH-ex; then
  k capH-ex C-a; k capH-ex C-k; t capH-ex '0.0.0.0:21703'; sleep 0.5
  shot capH-ex settings edit-listen-address
  k capH-ex Enter; sleep 0.8
  "$HX" show capH-ex | grep -q 'Listen on' || { k capH-ex Enter; sleep 0.8; }
  shot3 capH-ex dlg-settings-guard listen-all-interfaces
  k capH-ex Escape; sleep 0.3
  "$HX" show capH-ex | tail -1 | grep -q 'Enter save' && k capH-ex Escape
else echo "listen edit: edit mode not entered"; fi
# hostile: wide and 300-char values typed into the listen address editor (never saved: Esc)
if edit_field capH-ex; then
  k capH-ex C-a; k capH-ex C-k
  t capH-ex '世界🧙‍♀️é́ＷＩＤＥ‮rtl'
  shot3 capH-ex settings hostile-wide-edit
  k capH-ex C-a; k capH-ex C-k
  t capH-ex "$(printf '界%.0s' $(seq 150))$(printf 'W%.0s' $(seq 150))"
  shot3 capH-ex settings hostile-long-edit
  k capH-ex Escape
else echo "hostile edit: edit mode not entered"; fi
k capH-ex Escape; k capH-ex Escape
# Oracle and Apprentice sections: the guard-able rows
for _ in $(seq 25); do "$HX" keys capH-ex Up; done; sleep 0.3
for _ in 1 2 3 4 5 6; do "$HX" keys capH-ex Down; done; sleep 0.3
k capH-ex Enter; k capH-ex Down; k capH-ex Enter; sleep 0.3
shot capH-ex settings oracle-server-url-edit
k capH-ex Escape; k capH-ex Escape; k capH-ex Escape

# Apprentice setup page (no key, no model, no test): section letter 'a' may be Apprentice
for _ in $(seq 25); do "$HX" keys capH-ex Up; done; sleep 0.3
for _ in 1 2 3 4 5 6 7; do "$HX" keys capH-ex Down; done; sleep 0.3
shot3 capH-ex settings-apprentice-setup default
k capH-ex Enter
shot capH-ex settings-apprentice-setup focus-fields
k capH-ex Escape

# ---------------------------------------------------------------- C. Extensions and Dashboard (example project)
pal capH-ex "Go to Extensions"
shot3 capH-ex extensions empty
k capH-ex l; sleep 1.2
shot3 capH-ex extensions demo-enabled
k capH-ex e; sleep 0.5
shot3 capH-ex extensions demo-disabled
k capH-ex e; sleep 0.4
k capH-ex Tab; shot capH-ex extensions focus-details
k capH-ex Tab
k capH-ex Down; k capH-ex Down; shot capH-ex extensions third-selected
"$HX" click capH-ex 10 4 2; sleep 0.5; shot capH-ex extensions row-menu
k capH-ex Escape
pal capH-ex "Go to Dashboard"
shot3 capH-ex dashboard stub
k capH-ex Tab; shot capH-ex dashboard focus-event-log
"$HX" stop capH-ex

# ---------------------------------------------------------------- D. --temp project: canary with data, hostile
export HX_PROXY_PORT=21701
fresh capH-t 120 40 --temp
unset HX_PROXY_PORT
python3 -I "$AUD/tools/hostile_origin.py" 21702 >/dev/null 2>&1 &
ORIGIN_PID=$!
sleep 1
pal capH-t "Go to Canary"
tour capH-t
k capH-t n; t capH-t 'login-probe'; shot capH-t signals-canary new-prompt-typed; k capH-t Enter
shot3 capH-t signals-canary created-no-hits
tok=$("$HX" show capH-t | grep -o 'cnry_[A-Za-z0-9]*' | head -1)
echo "canary token: $tok"
curl -s -o /dev/null -m 8 -x http://127.0.0.1:21701 "http://127.0.0.1:21702/search?q=$tok"
curl -s -o /dev/null -m 8 -x http://127.0.0.1:21701 "http://127.0.0.1:21702/ansi?q=$tok"
curl -s -o /dev/null -m 8 -x http://127.0.0.1:21701 "http://127.0.0.1:21702/wide/$tok"
sleep 1.2
shot3 capH-t signals-canary hits
k capH-t Tab; shot capH-t signals-canary focus-forms
k capH-t Tab; shot capH-t signals-canary focus-hits
k capH-t Down; shot capH-t signals-canary hit-selected
k capH-t Enter; sleep 0.6; shot capH-t signals-canary hit-open-toast-only
k capH-t t; shot capH-t signals-canary hits-source-filter
# forms: toggle one off, add-chain prompt (focus: Forms)
focus_list() { for _ in 1 2 3 4; do "$HX" show "$1" | tail -1 | grep -q '^ Canaries' && return; k "$1" Tab; done; }
focus_list capH-t
k capH-t Tab; k capH-t 2; shot capH-t signals-canary form-toggled
k capH-t a; shot capH-t signals-canary add-chain-prompt; k capH-t Escape
# second canary with a hostile label, then a 300-char one (focus: Canaries list)
focus_list capH-t
k capH-t n; t capH-t '世界🧙‍♀️é́ＷＩＤＥ‮rtl'; k capH-t Enter
shot3 capH-t signals-canary hostile-wide-label
k capH-t n; t capH-t "$(printf '界%.0s' $(seq 150))$(printf 'W%.0s' $(seq 150))"; k capH-t Enter
shot3 capH-t signals-canary hostile-long-label
# the token also reached the hostile /ansi and /wide responses (hits above); open the list's first hit
focus_list capH-t; k capH-t Tab; k capH-t Tab; k capH-t Down
shot capH-t signals-canary hit-selected-after-hostile
k capH-t Escape

# ---------------------------------------------------------------- E. Apprentice local MCP server (loopback only), same temp instance
k capH-t Escape
shot3 capH-t ovl-apprentice closed-chip-absent
k capH-t M-A
shot3 capH-t ovl-apprentice off-before-start
k capH-t Enter; sleep 1.5
if ss -ltn | grep -q '127.0.0.1:8072'; then
  shot3 capH-t ovl-apprentice tier1-listening
  k capH-t Escape
  shot3 capH-t shell-status-bar apprentice-chip-running
  "$HX" size capH-t 200 60; sleep 0.7
  "$HX" click capH-t 20 60 2; sleep 0.5
  shot capH-t menu-apprentice-chip running-status-right-click
  k capH-t Escape
  "$HX" size capH-t 120 40; sleep 0.5
  pal capH-t "Go to Apprentice"
  tour capH-t
  shot3 capH-t apprentice-lens inbox-tier1
  k capH-t M-Right; shot3 capH-t apprentice-lens thread-tier1
  k capH-t M-Right; shot3 capH-t apprentice-lens activity-tier1
  k capH-t M-Right; shot3 capH-t apprentice-lens cage-tier1
  k capH-t M-Right; shot3 capH-t apprentice-lens memory-tier1
  k capH-t S-F9; sleep 1
  shot capH-t shell-status-bar apprentice-chip-after-halt
  ss -ltn | grep -c '127.0.0.1:8072' | sed 's/^/listeners on 8072 after halt: /'
else
  echo "MCP server did not bind 8072; skipped running-state captures"
fi
"$HX" stop capH-t
kill "$ORIGIN_PID" 2>/dev/null; ORIGIN_PID=""

# ---------------------------------------------------------------- F. broken config.toml (own instance config dir)
R=/home/user/.cache/hexe-ui-audit
brk() { # brk <inst> <toml-text>
  "$HX" stop "$1" >/dev/null 2>&1; mkdir -p "$R/$1/config"; printf "$2" > "$R/$1/config/config.toml"
  "$HX" start "$1" 120 40 --temp; sleep "${START_SETTLE:-2.5}"
}
brk capH-b '[proxy]\nlisten = "127.0.0.1:21703"\nverify_upstream = "maybe"\n\n[mouse]\ndouble_click_ms = "fast"\n[display\n'
shot3 capH-b dlg-config-broken syntax-error
k capH-b Enter
shot3 capH-b settings problems-syntax-error
brk capH-p '[proxy]\nlisten = "127.0.0.1:21703"\nbogus_key = 3\n\n[nosuch]\nx = 1\n'
k capH-p Space; k capH-p ,
shot3 capH-p settings problems-unknown-keys-sections
shot capH-p settings proxy-section-with-unknown-key
for _ in 1 2; do "$HX" keys capH-p Up; done; sleep 0.3
shot3 capH-p settings problems-page
k capH-p Enter; shot capH-p settings problems-page-focus-fields
"$HX" stop capH-b; "$HX" stop capH-p
echo "capH $PHASE done"

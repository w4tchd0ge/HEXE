#!/usr/bin/env bash
# capF: groups 10 (Map surface/card/menu/urls/classic) and 11 (Map scope/creds/running tools).
# Usage: tools/cap/capF.sh before|after      Ports used: 21501 (proxy), 21502 (hostile origin), 21511 (empty temp proxy)
. "$(dirname "$0")/lib.sh"
CF=/home/user/.cache/hexe-ui-audit/capF-files
ROOT="${HX_ROOT:-/home/user/.cache/hexe-ui-audit}"
rm -rf "$CF"; mkdir -p "$CF/bin"
printf 'admin\nbackup\nlogin\n' > "$CF/words.txt"
# Harmless stand-ins for nmap/ffuf/nxc/sslscan so the availability probe sees "installed". hexe never runs a real tool here.
for b in nmap ffuf nxc sslscan; do printf '#!/bin/sh\necho "%s 1.0.0"\nexit 0\n' $b > "$CF/bin/$b"; chmod +x "$CF/bin/$b"; done
cat > "$CF/ffuf.json" <<'J'
{"commandline":"ffuf -u http://127.0.0.1:21505/FUZZ -w w","time":"2026-11-24T00:00:00Z","config":{"url":"http://127.0.0.1:21505/FUZZ"},"results":[{"input":{"FUZZ":"admin"},"position":1,"status":200,"length":120,"words":10,"lines":3,"content-type":"text/html","redirectlocation":"","url":"http://127.0.0.1:21505/admin","host":"127.0.0.1:21505"},{"input":{"FUZZ":"login"},"position":2,"status":302,"length":0,"words":1,"lines":1,"content-type":"","redirectlocation":"/x","url":"http://127.0.0.1:21505/login","host":"127.0.0.1:21505"}]}
J
ORIGIN_PID=""
cleanup() { for i in capF-e capF-ex capF-es capF-t capF-cl; do "$HX" stop $i >/dev/null 2>&1; done; [ -n "$ORIGIN_PID" ] && kill "$ORIGIN_PID" 2>/dev/null; rm -rf "$CF"; }
trap cleanup EXIT

# --- helpers ---------------------------------------------------------------
fresh_cfg() { # fresh_cfg <inst> <cols> <rows> <config-body> [hexe args]
  local i="$1" c="$2" r="$3" body="$4"; shift 4
  "$HX" stop "$i" >/dev/null 2>&1
  mkdir -p "$ROOT/$i/config"; printf '%s\n' "$body" > "$ROOT/$i/config/config.toml"
  "$HX" start "$i" "$c" "$r" "$@"; sleep "${START_SETTLE:-2.5}"
}
scr() { "$HX" show "$1"; }
has() { scr "$1" | grep -qF -- "$2"; }
wait_for() { local n; for n in $(seq 1 40); do has "$1" "$2" && return 0; sleep 0.25; done; return 1; }
menu_to() { local n; for n in $(seq 1 30); do scr "$1" | grep -qF -- "┃▸ $2" && return 0; "$HX" keys "$1" Down; sleep 0.12; done; return 1; }
pal() { k "$1" C-p; t "$1" "$2"; k "$1" Enter; }          # palette: type the action name, run the first match
esc() { local n; for n in 1 2 3; do "$HX" keys "$1" Escape; sleep 0.2; done; }
map() { esc "$1"; k "$1" Space; k "$1" m; sleep 0.3; }       # Space menu > Go > Map
surface() { pal "$1" "Navigation: Show site map"; sleep 0.5; }   # back to the surface view from scope/creds
tourdismiss() { has "$1" "Tour · Map" && k "$1" Escape; }
filt() { k "$1" /; local n; for n in $(seq 1 24); do "$HX" keys "$1" BSpace; done; [ -n "${2:-}" ] && t "$1" "$2"; k "$1" Enter; }
svc_port() { scr "$1" | grep -o '▼ [0-9]* http' | head -1 | grep -o '[0-9]*'; }
mkscan() { # mkscan <port> <file>
  cat > "$2" <<X
<?xml version="1.0"?>
<nmaprun scanner="nmap" args="nmap -sV -oX scan.xml 127.0.0.1" start="1764000000" version="7.94">
<host starttime="1764000000" endtime="1764000010"><status state="up" reason="syn-ack"/>
<address addr="127.0.0.1" addrtype="ipv4"/><hostnames><hostname name="localhost" type="PTR"/></hostnames>
<ports>
<port protocol="tcp" portid="22"><state state="open" reason="syn-ack"/><service name="ssh" product="OpenSSH" version="9.2"/></port>
<port protocol="tcp" portid="$1"><state state="open" reason="syn-ack"/><service name="http" product="demo shop"/></port>
<port protocol="tcp" portid="443"><state state="open" reason="syn-ack"/><service name="https" tunnel="ssl"/></port>
<port protocol="tcp" portid="445"><state state="open" reason="syn-ack"/><service name="microsoft-ds"/></port>
<port protocol="tcp" portid="3306"><state state="closed" reason="reset"/><service name="mysql"/></port>
</ports></host><runstats><finished time="1764000010"/></runstats></nmaprun>
X
}
import() { k "$1" i; t "$1" "$2"; k "$1" Enter; sleep 1.5; }   # Import scan… prompt, then the path
goto_row() { # goto_row <inst> <filter text> : filter, then select the first matching row below the service
  filt "$1" "$2"; k "$1" Down; }
mshot() { shot3 "$@"; }
want() { [ -z "${ONLY:-}" ] || [[ " $ONLY " == *" $1 "* ]]; }   # ONLY="S T" re-runs sections

###########################################################################
# E: empty temp project (Map empty states)
###########################################################################
if want E; then
fresh_cfg capF-e 120 40 $'[proxy]\nlisten = "127.0.0.1:21511"' --temp
E=capF-e; map $E; sleep 0.3
shot3 $E map-surface empty
shot3 $E map-card empty-nothing-selected
pal $E "Show scope rules"; sleep 0.4; shot3 $E map-scope empty
k $E a; shot3 $E dlg-scope-rule add-empty-form
k $E Enter; shot $E dlg-scope-rule error-host-required
esc $E; pal $E "Show credentials"; sleep 0.4; shot3 $E map-creds empty
k $E a; shot3 $E dlg-cred-form add-empty
k $E Enter; shot $E dlg-cred-form error-label-empty
esc $E
# nmap scan dialog on an empty project (no include rule)
map $E; surface $E; k $E n; sleep 0.8; shot3 $E dlg-nmap-scan empty-no-include-rule; esc $E
"$HX" stop $E >/dev/null 2>&1
fi
###########################################################################
# X: example project, no tool stand-ins on PATH (tools "not installed")
###########################################################################
if want X; then
fresh_cfg capF-ex 120 40 '' --example
X=capF-ex; k $X Space; sleep 0.4; shot $X map-surface before-go-to-map
k $X m; sleep 0.5
shot $X map-surface tour-box-first-visit
tourdismiss $X; sleep 0.3
shot3 $X map-surface data-expanded
shot3 $X map-card host
# collapsed
k $X Left; sleep 0.3; shot3 $X map-surface data-collapsed; k $X Right; sleep 0.3
# focus variants (120x40)
shot $X map-surface focus-tree
k $X Tab; sleep 0.3; shot $X map-card focus-card; k $X Escape; sleep 0.2
# filter
filt $X backup; sleep 0.3; shot3 $X map-surface filter-backup
k $X Down; sleep 0.2; shot3 $X map-card service
k $X Down; sleep 0.2; shot3 $X map-card path-unseen
k $X Tab; sleep 0.3; shot $X map-card focus-card-unseen; k $X Escape
filt $X nomatchzzz; sleep 0.3; shot3 $X map-surface filter-no-match
filt $X ""; sleep 0.3
# path with requests
filt $X account; k $X Down; k $X Down; sleep 0.3; shot3 $X map-card path-with-requests
k $X Enter; sleep 0.5; shot $X map-card enter-on-path
k $X Escape; filt $X ""
# peek at 80x24
"$HX" size $X 80 24; sleep 0.6; k $X v; sleep 0.4; shot $X map-card peek-80x24; k $X Escape; "$HX" size $X 120 40; sleep 0.5
# context menus
for who in host service path; do
  case $who in host) k $X Home;; service) k $X Down;; path) k $X Down;; esac
  sleep 0.2; k $X r; sleep 0.4; shot3 $X map-menu $who
  esc $X
done
filt $X backup; k $X Down; k $X Down; k $X r; sleep 0.4; shot3 $X map-menu path-unseen; esc $X; filt $X ""
# Run on a service that has not been scanned
k $X Home; k $X Down; k $X r; menu_to $X Run; k $X Enter; sleep 0.5; shot $X map-menu run-not-scanned; esc $X
# Show discovered URLs: via palette and via card row
k $X Home; k $X Down; sleep 0.2
pal $X "show discovered"; sleep 0.5
shot3 $X map-urls attempt-via-palette
k $X Escape; sleep 0.3; shot $X map-urls after-escape
k $X Tab; k $X Enter; sleep 0.5; shot $X map-urls card-row-enter; esc $X
# graph pivot: host row, `.`, first service row
k $X Home; k $X .; sleep 0.8; shot $X menu-pivot host-pivot-menu
k $X Down; k $X Enter; sleep 0.8; shot $X map-surface after-pivot-focus-service
esc $X
# scope view with the example rule
pal $X "Show scope rules"; sleep 0.4; shot3 $X map-scope data
k $X a; sleep 0.3; shot3 $X dlg-scope-rule add-include
k $X Enter; sleep 0.3; shot3 $X dlg-scope-rule error-host-required
t $X "*"; sleep 0.3; shot $X dlg-scope-rule warn-every-host
k $X Tab; t $X 99999; k $X Enter; sleep 0.3; shot3 $X dlg-scope-rule error-bad-port
esc $X
k $X e; sleep 0.3; shot $X dlg-scope-rule add-exclude; esc $X
k $X F2; sleep 0.3; shot3 $X dlg-scope-rule edit; esc $X
k $X Delete; sleep 0.3; shot3 $X dlg-scope-confirm remove-rule; esc $X
# export / import path prompts from the toolbar
pal $X "Export scope"; sleep 0.4; shot $X dlg-path-prompt export-scope; esc $X
pal $X "Import scope"; sleep 0.4; shot $X dlg-path-prompt import-scope
t $X /nonexistent/rules.toml; k $X Enter; sleep 0.4; shot $X dlg-path-prompt error-no-file; esc $X
# creds
pal $X "Show credentials"; sleep 0.4; shot3 $X map-creds empty-keychain-memory
k $X a; sleep 0.3; shot3 $X dlg-cred-form add
k $X Enter; sleep 0.3; shot $X dlg-cred-form error-label-empty
t $X demo-admin; k $X Tab Tab; t $X admin; k $X Tab Tab Tab; t $X s3cret; sleep 0.3; shot $X dlg-cred-form filled-masked
k $X Enter; sleep 1; shot3 $X map-creds data
k $X Delete; sleep 0.4; shot $X dlg-widget delete-credential; esc $X
k $X F2; sleep 0.4; shot $X dlg-cred-form edit; esc $X
# import scan: prompt, error, completion, result
map $X; surface $X; SP=$(svc_port $X); mkscan "${SP:-9002}" "$CF/scan.xml"
k $X i; sleep 0.4; shot3 $X dlg-path-prompt import-scan
t $X /nonexistent/x.xml; k $X Enter; sleep 0.4; shot $X dlg-path-prompt error-no-file
for n in $(seq 1 25); do "$HX" keys $X BSpace; done; t $X "$CF/sc"; k $X Tab; sleep 0.3; shot $X dlg-path-prompt tab-completed-stale-error
k $X Enter; sleep 1.5; shot3 $X map-surface after-import; shot $X map-card host-after-import
# Run menu with tools not installed
k $X Down Down Down Down; k $X r; menu_to $X Run; k $X Right; sleep 0.4; shot3 $X menu-run tools-not-installed-service-445-or-http
k $X Enter; sleep 0.5; shot3 $X dlg-run-blocked tool-not-installed; esc $X
# a non-http service with credentials needed (nxc) is "not installed" here; the 22 row
k $X Home; k $X Down; k $X r; menu_to $X Run; k $X Right; sleep 0.4; shot $X menu-run service-22; esc $X
"$HX" stop $X >/dev/null 2>&1
fi
###########################################################################
# S: example project WITH tool stand-ins (tools "installed"; the example refuses to run them)
###########################################################################
if want S; then
export HX_ENV="PATH=$CF/bin:$PATH"
fresh_cfg capF-es 120 40 '' --example
S=capF-es; map $S; tourdismiss $S; SP=$(svc_port $S); mkscan "${SP:-9002}" "$CF/scan2.xml"; import $S "$CF/scan2.xml"
k $S Down Down Down Down; k $S r; menu_to $S Run; k $S Right; sleep 0.4; shot3 $S menu-run installed-no-wordlist
k $S Enter; sleep 0.6; shot3 $S dlg-run-blocked needs-wordlist
k $S Enter; sleep 0.5; shot3 $S dlg-path-prompt choose-wordlist; esc $S
"$HX" stop $S >/dev/null 2>&1
fi
###########################################################################
# T: --temp project + hostile origin + stand-ins + wordlists
###########################################################################
if want T; then
export HX_ENV="PATH=$CF/bin:$PATH"
python3 -I "$AUD/tools/hostile_origin.py" 21502 >/dev/null 2>&1 & ORIGIN_PID=$!
sleep 1
fresh_cfg capF-t 120 40 "$(printf '[wordlists]\ncommon = "%s/words.txt"\nraft-small-directories = "%s/words.txt"\n[proxy]\nlisten = "127.0.0.1:21501"\n' "$CF" "$CF")" --temp
T=capF-t
X1="-s -o /dev/null -m 8 -x http://127.0.0.1:21501 --path-as-is"; O=http://127.0.0.1:21502
LONG=$(python3 -c "print('a'*3000)")
for p in "/" "/account" "/api/v1/users/42" "/%1b%5b31mred" "/$LONG" "/%E6%BC%A2%E5%AD%97/%F0%9F%98%80" "/ansi" "/ansihdr" "/wide" "/badutf" "/binary" "/json" "/search?q=%1b%5b2J&x=1"; do curl $X1 "$O$p"; done
sleep 1
map $T; tourdismiss $T; sleep 0.5
SIZES="120x40 80x24" shot3 $T map-surface hostile-paths
shot $T map-card host-hostile
filt $T "red"; k $T Down; sleep 0.4; SIZES="120x40 80x24" shot3 $T map-card hostile-ansi-path
filt $T "ansi"; k $T Down; sleep 0.4; SIZES="120x40 80x24" shot3 $T map-card hostile-ansi-response
filt $T "wide"; k $T Down; sleep 0.4; SIZES="120x40 80x24" shot3 $T map-card hostile-wide
filt $T "E6"; k $T Down; sleep 0.4; SIZES="120x40 80x24" shot3 $T map-card hostile-cjk-path
filt $T "aaaaaaaaaa"; sleep 0.4; shot $T map-surface hostile-long-path-filter
filt $T ""; sleep 0.3
# Start-the-scope confirm on the host, then cancel
k $T Home; k $T a; sleep 0.5; shot3 $T dlg-scope-confirm start-scope; esc $T
# import: nmap scan with this origin's port
mkscan 21502 "$CF/scan3.xml"; import $T "$CF/scan3.xml"; sleep 0.3
shot3 $T map-surface after-import-collapsed-host
shot $T map-card host-after-import-with-next
# out-of-scope run confirm (no rules yet: "tools ask first")
k $T Right; k $T Down; k $T r; menu_to $T Run; k $T Right; sleep 0.4; shot3 $T menu-run service-22-installed
k $T Enter; sleep 0.6; shot3 $T dlg-run-confirm out-of-scope
k $T e; sleep 0.5; shot3 $T dlg-edit-command nmap
k $T Down Down Down Down Down Down Down Down Down; "$HX" keys $T -l -- "-iL"; k $T Enter; sleep 0.4; shot $T dlg-edit-command error-refused-option
esc $T; esc $T
# scope: add the host; then the in-scope run confirm and its toggles
k $T Home; k $T a; wait_for $T "Also put localhost in scope?"; sleep 0.4; shot3 $T dlg-scope-confirm also-put-name
k $T Enter; wait_for $T "Start the target scope?"; sleep 0.4; shot $T dlg-scope-confirm start-scope-with-name
k $T Enter; wait_for $T "In scope"; sleep 0.5; shot $T map-surface after-include
k $T Down; k $T Down; k $T Down; k $T Down; sleep 0.2
k $T r; menu_to $T Run; k $T Right; sleep 0.4; shot3 $T menu-run service-http-installed
k $T Enter; sleep 0.6; shot3 $T dlg-run-confirm in-scope-ffuf
k $T w; sleep 0.4; shot $T dlg-run-confirm wordlist-menu-over-confirm; esc $T; esc $T
# blocked: credential needed
k $T Up; k $T r; menu_to $T Run; k $T Right; menu_to $T "nxc: shares (password)"; sleep 0.3; shot $T menu-run service-445-needs-credentials
k $T Enter; sleep 0.5; shot3 $T dlg-run-blocked needs-credential; esc $T
# nmap scan dialog with include rules, review
k $T n; sleep 0.6; shot3 $T dlg-nmap-scan with-scope-targets
k $T Enter; sleep 0.6; shot3 $T dlg-run-confirm nmap-review; esc $T
# batch
filt $T http; pal $T "Run action on matching"; sleep 0.5; shot3 $T dlg-batch pick-menu
k $T Enter; sleep 0.6; shot3 $T dlg-batch confirm-run-on-n; esc $T
filt $T ""
# ffuf import without service -> follow-up, then again
import $T "$CF/ffuf.json"; sleep 0.3; shot3 $T dlg-import-followup add-origin-as-service
k $T Enter; sleep 1; shot $T map-surface after-followup-add
import $T "$CF/ffuf.json"; sleep 0.3; shot3 $T dlg-import-followup already-imported; esc $T
# discovered URLs with data
k $T Down; sleep 0.2; filt $T "21505"; k $T Down; sleep 0.3; shot3 $T map-card service-with-urls
k $T r; menu_to $T "Show discovered URLs"; k $T Enter; sleep 0.6; shot3 $T map-urls data-service-21505
k $T g; sleep 0.3; shot $T map-urls after-g-group; esc $T
# scope rules list now with 2 rules
filt $T ""; pal $T "Show scope rules"; sleep 0.4; shot3 $T map-scope two-rules
"$HX" stop $T >/dev/null 2>&1
unset HX_ENV
fi
###########################################################################
# C: classic shell (one 120x40 set each)
###########################################################################
if want C; then
fresh_cfg capF-cl 120 40 $'[ui]\nshell = "classic"' --example
C=capF-cl
pal $C "Navigation: Show site map"; sleep 0.5; SIZES="120x40" shot3 $C target-sitemap-classic data
k $C Down; k $C Right; sleep 0.3; SIZES="120x40" shot3 $C target-sitemap-classic expanded
pal $C "Navigation: Show services"; sleep 0.5; SIZES="120x40" shot3 $C target-services-classic data
k $C Down; sleep 0.3; SIZES="120x40" shot3 $C target-services-classic service-selected
pal $C "Navigation: Show entity graph"; sleep 0.8; SIZES="120x40" shot3 $C target-graph-classic data
"$HX" stop $C >/dev/null 2>&1
fi
echo done

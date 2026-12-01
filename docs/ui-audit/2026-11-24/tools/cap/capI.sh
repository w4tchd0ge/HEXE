#!/usr/bin/env bash
# capI: group 17 (start, projects, onboarding, tutorial). Usage: capI.sh before|after
# Ports used: 21800-21899 (config [proxy] listen; the example project picks its own).
. "$(dirname "$0")/lib.sh"
CACHE=/home/user/.cache/hexe-ui-audit
BIN="$HEXE_BIN"
KLOG="$OUT/capI-keycount.txt"
mkdir -p "$OUT"
[ -z "${SECT:-}" ] && : > "$KLOG"
KC=0

# ---- helpers -------------------------------------------------------------
# kk <inst> <tmux keys...>: send keys, count each as one keystroke
kk() { local i="$1"; shift; KC=$((KC + $#)); k "$i" "$@"; }
# kt <inst> <text>: type literal text, count characters
kt() { KC=$((KC + ${#2})); t "$1" "$2"; }
klog() { echo "$KC  $*" >> "$KLOG"; }
# seed <inst> <port> <seen yes|no> [extra toml]: stop, write config, no start
seed() {
  local i="$1" port="$2" seen="$3" extra="${4:-}"
  "$HX" stop "$i" >/dev/null 2>&1
  mkdir -p "$CACHE/$i/config"
  { printf '[proxy]\nlisten = "127.0.0.1:%s"\n' "$port"
    if [ "$seen" = yes ]; then printf '\n[startup]\nwalkthrough_seen = true\nterminal_seen = true\n'; fi
    printf '%s\n' "$extra"; } > "$CACHE/$i/config/config.toml"
}
# restart <inst> <cols> <rows> args...: kill the tmux server but KEEP the state dir
restart() { local i="$1"; tmux -L "hx-$i" kill-server 2>/dev/null; sleep 0.8; "$HX" start "$@"; sleep "${START_SETTLE:-2.5}"; }
quit_inst() { tmux -L "hx-$1" kill-server 2>/dev/null; sleep 0.8; }
# pal <inst> <text>: Ctrl+P, type, Enter (not counted)
pal() { k "$1" C-p; t "$1" "$2"; k "$1" Enter; sleep 0.5; }
# where <inst> <needle>: "col row" (1-based) of the first match on screen
where() { "$HX" show "$1" | python3 -I -c '
import sys
needle=sys.argv[1]
for r,l in enumerate(sys.stdin.read().split("\n"),1):
    c=l.find(needle)
    if c>=0: print(c+1,r); break' "$2"; }

want() { [ -z "${SECT:-}" ] || [[ " $SECT " == *" $1 "* ]]; }
# ==========================================================================
if want 1; then
# 1. CLI output (no terminal): cli-errors
# ==========================================================================
CLID="$CACHE/capI-cli"; rm -rf "$CLID"; mkdir -p "$CLID/c" "$CLID/d" "$CLID/l" "$CLID/home"
cli() { # cli <state> <args...> : run hexe with isolated dirs, stdin not a tty
  local st="$1"; shift
  local f="$OUT/cli-errors/${st}"; mkdir -p "$OUT/cli-errors"
  { echo "\$ hexe $*"
    env -u DISPLAY HOME="$CLID/home" XDG_CONFIG_HOME="$CLID/home/.config" XDG_STATE_HOME="$CLID/home/.state" \
      XDG_DATA_HOME="$CLID/home/.data" HEXE_KEYCHAIN=memory "$BIN" --config-dir "$CLID/c" --data-dir "$CLID/d" --log-dir "$CLID/l" "$@" </dev/null 2>&1
    echo "[exit $?]"; } > "$f.txt"
}
cli help --help
cli version --version
cli list-projects-empty --list-projects
cli bad-flag --bogus
cli bad-flag-value --project
cli conflict-temp-example --temp --example
cli conflict-project-temp --project foo --temp
cli conflict-project-example --project foo --example
cli no-tty-plain --debug
cli bad-project-name --project 'bad name!'
cli list-projects-extra --list-projects extra
cli unexpected-arg stray
cli print-default-config-head --print-default-config
head -c 1500 "$OUT/cli-errors/print-default-config-head.txt" > "$OUT/cli-errors/print-default-config-head.tmp" && mv "$OUT/cli-errors/print-default-config-head.tmp" "$OUT/cli-errors/print-default-config-head.txt"
rm -rf "$CLID"
fi

# ==========================================================================
if want 2; then
# 2. First launch, fresh state, no flags: the new-user path with keystroke count
# ==========================================================================
I=capI-f
HX_PROXY_PORT=21801 "$HX" stop $I >/dev/null 2>&1
HX_PROXY_PORT=21801 "$HX" start $I 120 40 --debug; sleep 2
shot3 $I startup-prompt empty
t $I 'x'; shot $I startup-prompt typed-one-char   # a name being typed (not counted)
k $I BSpace
klog "first screen: picker (fresh, nothing typed)"
kk $I Enter                                # Temporary project is the highlighted row
klog "Enter on 'Temporary project'"
sleep 1.5
shot3 $I ovl-walkthrough step1-authorized
kk $I Enter; klog "Enter = I understand"
sleep 0.6
shot3 $I ovl-terminal first-start
k $I Down; shot $I ovl-terminal moved-down-no-wrap-at-last-row
kk $I Enter; klog "Enter = Use this (terminal)"
sleep 0.6
shot3 $I tut-question first-start
k $I Down; shot $I tut-question live-tips-row
k $I Up
kk $I Enter; klog "Enter = Full tutorial row"
sleep 0.6
shot3 $I dlg-example-open from-question
kk $I Enter; klog "Enter = [ Restart ]"
sleep 3.5
shot3 $I tut-chapter c1-s1-intro
# chapter 1 look-around
kk $I Enter; sleep 0.4; shot $I tut-chapter c1-s2
kk $I Enter; sleep 0.4; shot3 $I tut-chapter c1-s3-press-down
k $I Enter; sleep 0.3; shot $I tut-chapter c1-s3-wrong-key-enter
kk $I Down; sleep 0.4; shot $I tut-chapter c1-s4-bottom-line
kk $I Enter; sleep 0.4; shot $I tut-chapter c1-s5-press-question
k $I Enter; sleep 0.3; shot $I tut-chapter c1-s5-wrong-key-enter
kk $I '?'; sleep 0.6; shot $I tut-chapter c1-s5-help-open
kk $I Escape; sleep 0.5; shot $I tut-chapter c1-s6-learned
kk $I Enter; sleep 0.5; shot3 $I tut-chapter c2-s1-filter
klog "chapter 1 done"
# chapter 2 traffic
k $I x; sleep 0.3; shot $I tut-chapter c2-s1-wrong-key-x
kk $I '/'; sleep 0.4; shot $I tut-chapter c2-s1-filter-open
kt $I export; sleep 0.4
kk $I Enter; sleep 0.6; shot3 $I tut-chapter c2-s2-select-peek
kk $I Down; sleep 0.4
kk $I v; sleep 0.7; shot $I tut-chapter c2-s3-first-lead
kk $I Enter; sleep 0.5; shot $I tut-chapter c2-s4-brief
kk $I Enter; sleep 0.5; shot $I tut-chapter c2-s5-both-panes
kk $I Enter; sleep 0.5; shot $I tut-chapter c2-s6-raw-brief
kk $I C-p; kt $I 'View: raw'; kk $I Enter; sleep 0.5; shot $I tut-chapter c2-s6-after-raw
kk $I C-p; kt $I 'View: brief'; kk $I Enter; sleep 0.5; shot $I tut-chapter c2-s7-esc-then-clear
kk $I Escape; sleep 0.4
kk $I x; sleep 0.5; shot $I tut-chapter c2-s8-learned
kk $I Enter; sleep 0.5; shot $I tut-chapter c3-s1-ctrl-g
klog "chapter 2 done"
# chapter 3 getting around
kk $I C-g; sleep 0.5; shot3 $I tut-chapter c3-s2-go-menu-open
kk $I m; sleep 0.8; shot $I tut-chapter c3-s3-map
kk $I Enter; sleep 0.4; shot $I tut-chapter c3-s4-go-back
kk $I C-g; kk $I t; sleep 0.6; shot $I tut-chapter c3-s5-space
kk $I Space; sleep 0.6; shot $I tut-chapter c3-s5-space-menu-open
kk $I Escape; sleep 0.5; shot $I tut-chapter c3-s6-palette
kk $I C-p; sleep 0.5; shot $I tut-chapter c3-s6-palette-open
kk $I Escape; sleep 0.5; shot $I tut-chapter c3-s7-learned
kk $I Enter; sleep 0.5; shot $I tut-chapter c4-s1-map-intro
klog "chapter 3 done"
# chapter 4 map
kk $I Enter; sleep 0.4; shot $I tut-chapter c4-s2-right-arrow
kk $I Right; sleep 0.5; shot $I tut-chapter c4-s3-unseen
kk $I Enter; sleep 0.5; shot $I tut-chapter c4-s4-select-cart
for n in 1 2 3 4 5 6; do kk $I Down; done; sleep 0.6; shot $I tut-chapter c4-s5-open-card
kk $I Enter; sleep 0.6; shot $I tut-chapter c4-s5-card-open
kk $I Enter; sleep 0.5; shot $I tut-chapter c4-s6-t-traffic
kk $I t; sleep 0.7; shot $I tut-chapter c4-s7-learned
kk $I Enter; sleep 0.6; shot $I tut-chapter c5-s1-select-lit
klog "chapter 4 done"
# chapter 5 recast (sends)
kk $I Up; sleep 0.5; shot $I tut-chapter c5-s2-ctrl-r
kk $I C-r; sleep 0.6; shot $I tut-chapter c5-s2-sent-to-recast
kk $I M-R; sleep 0.7; shot3 $I tut-chapter c5-s3-cast-once
kk $I C-Space; sleep 1.4; shot3 $I tut-chapter c5-s4-after-first-cast
klog "FIRST REQUEST SENT (Ctrl+Space in Recast)"
FIRST=$KC
# leave and resume
k $I Escape; sleep 0.7; shot3 $I tut-chapter paused-esc-leave
shot $I tip-strip wrap-after-leave
k $I C-g; k $I k; sleep 0.8; shot3 $I tut-map paused-resume
k $I Escape; sleep 0.5
# dialogs
pal $I 'Reset tutorial progress'; sleep 0.4; shot3 $I dlg-tutorial-reset data
k $I Escape; sleep 0.4
pal $I 'Close example project'; sleep 0.4; shot3 $I dlg-example-close data
k $I Escape; sleep 0.4
pal $I 'Save project as…'; sleep 0.5; shot $I ovl-projects save-as-unavailable-in-example
sleep 3
# practice
k $I C-g; k $I b; sleep 0.7; shot3 $I tut-practice in-example
k $I Down; k $I Enter; sleep 0.5; shot $I tut-practice hint-open
k $I Escape; k $I Escape; sleep 0.4
# completion card by skipping chapters
k $I C-g; k $I k; sleep 0.6; k $I Enter; sleep 0.6
for n in 1 2 3 4; do pal $I 'skip this chapter'; sleep 0.5; done
shot3 $I tut-complete skipped-through
k $I Escape; sleep 0.5
echo "$FIRST keystrokes from first launch (picker, Enter on Temporary project) to the first sent request" >> "$KLOG"
"$HX" stop $I >/dev/null 2>&1
fi

# ==========================================================================
if want 3; then
# 3. Typed project name, Esc at the question, tours, walkthrough 2-4 via palette
# ==========================================================================
I=capI-n
HX_PROXY_PORT=21802 "$HX" stop $I >/dev/null 2>&1
HX_PROXY_PORT=21802 "$HX" start $I 120 40 --debug; sleep 2
t $I 'demo1'; shot3 $I startup-prompt create-new-name
k $I Enter; sleep 1.5
shot $I ovl-walkthrough step1-after-new-project
k $I Enter; sleep 0.5; k $I Enter; sleep 0.5
k $I Escape; sleep 1.0; shot3 $I tut-question esc-decide-later-walkthrough-2-opens
# declining the question opens the CA steps (2-4) of the walkthrough
shot3 $I ovl-walkthrough step2-trust-ca-firefox
k $I Tab; sleep 0.4; shot $I ovl-walkthrough step2-tab-next-platform
k $I Enter; sleep 0.5; shot3 $I ovl-walkthrough step3-proxy
k $I Enter; sleep 0.5; shot3 $I ovl-walkthrough step4-check-empty
k $I Enter; sleep 0.6; shot $I ovl-walkthrough after-done
pal $I 'Open example project'; sleep 0.6; shot3 $I dlg-example-open from-palette-in-project
k $I Escape; sleep 0.4
pal $I 'Start the tutorial'; sleep 0.6; shot $I dlg-example-open start-from-palette
k $I Escape; sleep 0.4
pal $I 'walkthrough'; sleep 0.7; shot3 $I ovl-walkthrough reopen-step1-seen
k $I Escape; sleep 0.4
k $I C-g; k $I b; sleep 0.7; shot3 $I tut-practice outside-example
k $I Escape; sleep 0.4
"$HX" stop $I >/dev/null 2>&1
fi

# ==========================================================================
if want 4; then
# 4. Projects: picker states, menu, switch, refusal
# ==========================================================================
I=capI-p
seed $I 21803 yes '[tutorial]
mode = "off"'
"$HX" start $I 120 40 --project alpha; sleep 3
shot $I menu-project in-alpha-status-line
quit_inst $I
restart $I 120 40 --debug
shot3 $I startup-prompt one-project
quit_inst $I
for p in beta gamma delta-with-a-long-project-name-to-test-truncation; do
  restart $I 120 40 --project "$p"; quit_inst $I
done
"$HX" start $I 120 40 --debug; sleep 2.5
shot3 $I startup-prompt several-projects
t $I be; sleep 0.4; shot $I startup-prompt filter-match
k $I BSpace; k $I BSpace
t $I zzz; sleep 0.4; shot $I startup-prompt filter-no-match
k $I BSpace; k $I BSpace; k $I BSpace
t $I 'bad name!'; sleep 0.4; shot3 $I startup-prompt error-bad-name
for n in 1 2 3 4 5 6 7 8 9; do k $I BSpace; done
t $I '/nonexistent-capI-dir/x'; sleep 0.4; shot $I startup-prompt path-typed
k $I Enter; sleep 0.8; shot3 $I startup-prompt error-no-project-at-path
for n in $(seq 1 30); do k $I BSpace; done
k $I Down; k $I Down; sleep 0.4; shot $I startup-prompt row-selected
k $I Enter; sleep 3
shot3 $I menu-project opened-recent
sleep 0.5
# the project label is only on screen from 150 columns (rail) in the lens shell
"$HX" size $I 200 60; sleep 0.8
read -r lc lr < <(where $I '◆')
shot $I menu-project label-on-rail-200x60
"$HX" click $I "${lc:-3}" "${lr:-2}"; sleep 0.7; shot $I menu-project click-project-label
k $I Escape; sleep 0.4
"$HX" size $I 120 40; sleep 0.8
pal $I 'Open project…'; sleep 0.6; shot3 $I ovl-projects open-project
k $I Down; sleep 0.3
k $I Enter; sleep 0.8; shot3 $I dlg-switch-project data
k $I Escape; sleep 0.4
shot $I ovl-projects after-switch-dialog-esc
k $I Escape; sleep 0.3
pal $I 'New project…'; sleep 0.6; shot3 $I ovl-projects new-project
t $I 'gamma'; sleep 0.4; shot $I ovl-projects new-name-exists
for n in 1 2 3 4 5; do k $I BSpace; done
t $I 'fresh-one'; sleep 0.4; shot $I ovl-projects new-name-typed
k $I Escape; sleep 0.3
pal $I 'Recent projects'; sleep 0.6; shot3 $I ovl-projects recent-projects
k $I Escape; sleep 0.3
pal $I 'Save project as…'; sleep 0.6; shot3 $I ovl-projects save-as-in-named-project
k $I Escape; sleep 0.3
# a second hexe on the same project: refusal (its project dirs are symlinks to the first one's)
J=capI-q
"$HX" stop $J >/dev/null 2>&1
mkdir -p "$CACHE/$J/config" "$CACHE/$J/data/projects"
printf '[proxy]\nlisten = "127.0.0.1:21804"\n[startup]\nwalkthrough_seen = true\nterminal_seen = true\n[tutorial]\nmode = "off"\n' > "$CACHE/$J/config/config.toml"
for p in alpha beta gamma; do ln -s "$CACHE/$I/data/projects/$p" "$CACHE/$J/data/projects/$p"; done
"$HX" start $J 120 40 --debug; sleep 2.5
t $J gamma; k $J Enter; sleep 1.2
shot3 $J ovl-projects error-open-in-another-hexe
quit_inst $J; "$HX" stop $J >/dev/null 2>&1
mkdir -p "$OUT/cli-errors"
{ echo "\$ hexe --list-projects  (several projects)"
  env -u DISPLAY HOME="$CACHE/$I/home" HEXE_KEYCHAIN=memory "$BIN" --config-dir "$CACHE/$I/config" --data-dir "$CACHE/$I/data" --log-dir "$CACHE/$I/log" --list-projects </dev/null 2>&1; echo "[exit $?]"; } > "$OUT/cli-errors/list-projects-several.txt"
"$HX" stop $I >/dev/null 2>&1
fi

# ==========================================================================
if want 5; then
# 5. Save project as from a temp project (dlg-save-project-as)
# ==========================================================================
I=capI-s
seed $I 21805 yes '[tutorial]
mode = "off"'
"$HX" start $I 120 40 --temp; sleep 2.5
shot $I menu-project temp-status-line
pal $I 'Save project as…'; sleep 0.6; shot3 $I ovl-projects save-as-temp
t $I 'kept-one'; sleep 0.4
k $I Enter; sleep 0.8; shot3 $I dlg-save-project-as data
k $I Escape; sleep 0.4
"$HX" stop $I >/dev/null 2>&1
fi

# ==========================================================================
if want 6; then
# 6. Narrow first run, Esc at the picker
# ==========================================================================
I=capI-u
HX_PROXY_PORT=21806 "$HX" stop $I >/dev/null 2>&1
HX_PROXY_PORT=21806 "$HX" start $I 80 24 --debug; sleep 2
shot $I startup-prompt start-at-80x24
k $I Enter; sleep 1.5; shot $I ovl-walkthrough start-at-80x24
"$HX" size $I 60 16; sleep 0.6; shot $I ovl-walkthrough at-60x16
"$HX" size $I 59 15; sleep 0.6; shot $I shell-too-small walkthrough-open-59x15
"$HX" size $I 80 24; sleep 0.6
"$HX" stop $I >/dev/null 2>&1
I=capI-v
HX_PROXY_PORT=21807 "$HX" stop $I >/dev/null 2>&1
HX_PROXY_PORT=21807 "$HX" start $I 120 40 --debug; sleep 2
k $I Escape; sleep 1.5
{ "$HX" alive $I; "$HX" show $I | awk "NF"; } > "$OUT/cli-errors/esc-at-picker-alive.txt" 2>&1
"$HX" stop $I >/dev/null 2>&1
fi

# ==========================================================================
if want 7; then
# 7. First-visit tours and live tips, mode = "tips" (loopback hostile origin on 21809)
# ==========================================================================
I=capI-g
seed $I 21808 yes '[tutorial]
mode = "tips"'
python3 -I "$AUD/tools/hostile_origin.py" 21809 >/dev/null 2>&1 &
ORIGIN=$!
sleep 1
"$HX" start $I 120 40 --temp; sleep 3
k $I C-g; k $I s; sleep 2; shot3 $I tour-box signals
k $I Enter; sleep 0.5
k $I C-g; k $I j; sleep 2; shot $I tour-box jobs
k $I Enter; sleep 0.5
k $I C-g; k $I h; sleep 1
k $I C-t; sleep 0.5
(curl -s -o /dev/null -m 8 -x http://127.0.0.1:21808 http://127.0.0.1:21809/json &)
sleep 2.5; shot3 $I tour-box held
k $I Enter; sleep 0.6; shot $I tip-strip after-held-tour
k $I C-f; sleep 1.0
k $I C-t; sleep 0.4
k $I C-g; k $I m; sleep 2; shot3 $I tour-box map
k $I Enter; sleep 0.6; shot $I tip-strip after-map-tour
k $I C-g; k $I t; sleep 1.5; shot $I tip-strip traffic-after-tours
kill $ORIGIN 2>/dev/null
"$HX" stop $I >/dev/null 2>&1
fi
echo "done; keystroke log in $KLOG"

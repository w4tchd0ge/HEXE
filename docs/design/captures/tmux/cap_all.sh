#!/usr/bin/env bash
# Usage: cap_all.sh <name> <cols> <rows>   (captures the standard state set into this dir)
# Needs the isolated instance <name> NOT started yet; this script starts it (hx.sh start).
set -u
D="$(cd "$(dirname "$0")" && pwd)"; H="$D/hx.sh"; n="$1"; W="$2"; R="$3"; S="${W}x${R}"
k() { "$H" keys "$n" "$@"; sleep 0.5; }
c() { "$H" cap "$n" "$D/$1__$S"; }
"$H" start "$n" "$W" "$R" --example
reset() { k Escape; k Escape; k Escape; k C-g; k t; k Escape; }
k Home; for i in $(seq 1 10); do k Down; done
c traffic__populated
k v; c traffic__peek-open; k Escape
k Enter; c traffic__exchange-open; k Escape; k Escape
k Space; c overlay__space-menu; k Escape
k C-g; c overlay__go-menu; k Escape
k F8; c overlay__mode-menu; k Escape
k C-p; c overlay__palette-empty; k Escape
k '?'; c overlay__help; k Escape
"$H" click "$n" 10 13 2; sleep 0.8; c overlay__row-menu-click; k Escape
k M-m; c overlay__row-menu-altm; k Escape
k '.'; c overlay__row-menu-dot; k Escape
reset
k C-g; k h; c held__empty; k Escape
k C-g; k m; c map__first-visit-tour; k Escape; c map__surface
k C-g; k f; k Escape; c findings__list
k C-g; k j; k Escape; c jobs__tools; k Right; c jobs__scans-try
k C-g; k s; k Escape; c signals__oracle
k C-g; k u; k Escape; c settings__sections
reset
k Home; for i in $(seq 1 10); do k Down; done
k C-r; sleep 1; k C-g; k 1; sleep 1; c recast__first-visit
k Escape; c recast__request
k C-Space; sleep 2; c recast__after-ctrl-space
k F5; sleep 2; c recast__after-f5
k F9; c insertion__reveal
k Enter; c insertion__checks-menu
k Escape; k Escape; k Escape

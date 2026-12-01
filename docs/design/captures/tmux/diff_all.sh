#!/usr/bin/env bash
# Prints "<tmux capture> <size> <differing-lines>" against the harness capture (times masked).
cd "$(dirname "$0")/.." || exit 1
norm() { sed -E 's/[0-9]{2}:[0-9]{2}(:[0-9]{2})?//g' "$1"; }
while IFS=: read -r h t; do
  for s in 80x24 120x40 200x60; do
    [ -f "tmux/${t}__$s.txt" ] || continue
    [ -f "${h}__$s.txt" ] || { echo "$t $s NOHARNESS($h)"; continue; }
    n=$(diff <(norm "${h}__$s.txt") <(norm "tmux/${t}__$s.txt") | grep -c '^>')
    echo "$t $s $n  <- $h"
  done
done <<'EOF'
traffic__populated:traffic__populated
traffic__peek-open:traffic__peek-open
traffic__exchange-open:traffic__exchange-open
overlay__space-menu:overlay__space-menu
overlay__go-menu:overlay__go-menu
overlay__mode-menu:overlay__mode-menu
overlay__palette-empty:overlay__palette-empty
overlay__help:overlay__help
overlay__row-menu:overlay__row-menu-click
overlay__row-menu:overlay__row-menu-altm
overlay__row-menu:overlay__row-menu-dot
held__empty:held__empty
map__surface:map__surface
findings__empty:findings__list
jobs__tools-empty:jobs__tools
signals__oracle-off:signals__oracle
settings__sections:settings__sections
recast__request:recast__request
recast__attempts:recast__after-f5
insertion__reveal:insertion__reveal
insertion__checks-menu:insertion__checks-menu
dialog__quit:dialog__quit-nocolor
traffic__populated:traffic__populated-nocolor
overlay__space-menu:overlay__space-menu-nocolor
traffic__populated:traffic__populated-16col
overlay__space-menu:overlay__space-menu-16col
EOF

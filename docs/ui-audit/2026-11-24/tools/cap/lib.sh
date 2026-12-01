# Shared helpers for capture scripts. Source it:  . "$(dirname "$0")/lib.sh"
# A capture script is called as:  tools/cap/<tag>.sh <phase>     phase = before | after
# and must be replayable: it starts fresh instances, drives them, captures, stops them.
set -u
AUD=/home/user/HEXE/docs/ui-audit/2026-11-24
HX="$AUD/tools/hx.sh"
PHASE="${1:?phase: before|after}"
if [ "$PHASE" = after ]; then
  export HEXE_BIN="${HEXE_BIN:-/home/user/.cache/hexe-ui-audit/bin/hexe-after}"
else
  export HEXE_BIN="${HEXE_BIN:-/home/user/.cache/hexe-ui-audit/bin/hexe-before}"
fi
OUT="$AUD/captures/$PHASE"
SIZES="${SIZES:-120x40 80x24 200x60}"

# k <inst> <send-keys args…>  : send keys, then settle
k() { local i="$1"; shift; "$HX" keys "$i" "$@"; sleep "${SETTLE:-0.35}"; }
# t <inst> <text> : type literal text
t() { "$HX" keys "$1" -l "$2"; sleep "${SETTLE:-0.35}"; }
# shot <inst> <screen-id> <state> : one capture at the CURRENT size
#   -> captures/<phase>/<screen-id>/<WxH>__<state>.txt|.ansi
shot() {
  local i="$1" id="$2" st="$3" sz
  sz="$(tmux -L "hx-$i" display-message -p -t "hx-$i" '#{window_width}x#{window_height}')"
  "$HX" cap "$i" "$OUT/$id/${sz}__${st}"
}
# shot3 <inst> <screen-id> <state> : capture at 120x40, 80x24, 200x60 by resizing the live
# instance, then return to 120x40. Use when the state survives a resize.
shot3() {
  local i="$1" id="$2" st="$3" s
  for s in $SIZES; do
    "$HX" size "$i" "${s%x*}" "${s#*x}"; sleep "${RESIZE_SETTLE:-0.6}"
    "$HX" cap "$i" "$OUT/$id/${s}__${st}"
  done
  "$HX" size "$i" 120 40; sleep 0.4
}
# fresh <inst> <cols> <rows> [hexe args…] : stop + start
fresh() { local i="$1"; "$HX" stop "$i" >/dev/null 2>&1; "$HX" start "$@"; sleep "${START_SETTLE:-2.5}"; }
# proxy_port <inst> / shop_port <inst> (example project)
proxy_port() { "$HX" ports "$1" | sed -n 1p | sed 's/.*://'; }
shop_port()  { "$HX" ports "$1" | sed -n 2p | sed 's/.*://'; }

#!/usr/bin/env bash
# Drive an isolated hexe instance in a detached tmux session for the UI audit.
# Own tmux servers (-L hx-<name>): never touches the user's tmux sessions.
# Usage: see docs/ui-audit/2026-11-24/brief-common.md section 3.
set -euo pipefail

BIN="${HEXE_BIN:-$(cd "$(dirname "$0")/../../../.." && pwd)/target/debug/hexe}"
ROOT="${HX_ROOT:-$HOME/.cache/hexe-design-overhaul}"

cmd="${1:?command}"; shift
name="${1:?instance name}"; shift
S="$ROOT/$name"
sess="hx-$name"
# One tmux server per instance: a server crash or kill only loses that instance.
T=(tmux -L "hx-$name" -f /dev/null)

case "$cmd" in
  start)
    cols="${1:?cols}"; rows="${2:?rows}"; shift 2
    if [ "$#" -eq 0 ]; then set -- --example; fi
    mkdir -p "$S/config" "$S/data" "$S/log" "$S/home"
    # HX_ENV: extra env assignments, e.g. HX_ENV="NO_COLOR=1" or "COLORTERM= TERM=xterm"
    extra="${HX_ENV:-}"
    # HX_PROXY_PORT: proxy listen port for non-example projects (the example project picks a free one itself)
    if [ -n "${HX_PROXY_PORT:-}" ] && [ ! -f "$S/config/config.toml" ]; then
      printf '[proxy]\nlisten = "127.0.0.1:%s"\n' "$HX_PROXY_PORT" > "$S/config/config.toml"
    fi
    "${T[@]}" new-session -d -s "$sess" -x "$cols" -y "$rows" \
      "env -u DISPLAY -u WAYLAND_DISPLAY HOME=$S/home XDG_CONFIG_HOME=$S/home/.config XDG_STATE_HOME=$S/home/.state XDG_DATA_HOME=$S/home/.data XDG_CACHE_HOME=$S/home/.cache HEXE_KEYCHAIN=memory TERM=xterm-256color COLORTERM=truecolor $extra '$BIN' --config-dir '$S/config' --data-dir '$S/data' --log-dir '$S/log' $(printf "'%s' " "$@"); echo; echo \"[hexe exited \$?]\"; stty -a | head -6; sleep 100000"
    "${T[@]}" set-option -t "$sess" -g window-size manual >/dev/null
    "${T[@]}" set-option -t "$sess" -g status off >/dev/null
    "${T[@]}" set-option -t "$sess" -g escape-time 0 >/dev/null
    "${T[@]}" resize-window -t "$sess" -x "$cols" -y "$rows"
    sleep 1.5
    ;;
  keys)
    "${T[@]}" send-keys -t "$sess" "$@"
    ;;
  cap)
    out="${1:?out basename}"
    mkdir -p "$(dirname "$out")"
    "${T[@]}" capture-pane -t "$sess" -p -e > "$out.ansi"
    "${T[@]}" capture-pane -t "$sess" -p > "$out.txt"
    ;;
  show)
    "${T[@]}" capture-pane -t "$sess" -p
    ;;
  size)
    "${T[@]}" resize-window -t "$sess" -x "${1:?cols}" -y "${2:?rows}"
    sleep 0.4
    ;;
  click)
    c="${1:?col}"; r="${2:?row}"; b="${3:-0}"
    "${T[@]}" send-keys -t "$sess" -l "$(printf '\033[<%d;%d;%dM' "$b" "$c" "$r")"
    "${T[@]}" send-keys -t "$sess" -l "$(printf '\033[<%d;%d;%dm' "$b" "$c" "$r")"
    ;;
  move)
    "${T[@]}" send-keys -t "$sess" -l "$(printf '\033[<35;%d;%dM' "${1:?col}" "${2:?row}")"
    ;;
  wheel)
    c="${1:?col}"; r="${2:?row}"; d="${3:?up|down}"
    if [ "$d" = up ]; then b=64; else b=65; fi
    "${T[@]}" send-keys -t "$sess" -l "$(printf '\033[<%d;%d;%dM' "$b" "$c" "$r")"
    ;;
  drag)
    c1="${1:?}"; r1="${2:?}"; c2="${3:?}"; r2="${4:?}"
    "${T[@]}" send-keys -t "$sess" -l "$(printf '\033[<0;%d;%dM' "$c1" "$r1")"
    sleep 0.05
    "${T[@]}" send-keys -t "$sess" -l "$(printf '\033[<32;%d;%dM' "$(( (c1 + c2) / 2 ))" "$(( (r1 + r2) / 2 ))")"
    sleep 0.05
    "${T[@]}" send-keys -t "$sess" -l "$(printf '\033[<32;%d;%dM' "$c2" "$r2")"
    sleep 0.05
    "${T[@]}" send-keys -t "$sess" -l "$(printf '\033[<0;%d;%dm' "$c2" "$r2")"
    ;;
  paste)
    # bracketed paste of the given text
    "${T[@]}" send-keys -t "$sess" -l "$(printf '\033[200~%s\033[201~' "${1:?text}")"
    ;;
  ports)
    pane_pid="$("${T[@]}" list-panes -t "$sess" -F '#{pane_pid}')"
    pids="$(pgrep -P "$pane_pid" 2>/dev/null || true) $pane_pid"
    for p in $pids; do
      ss -H -ltnp 2>/dev/null | grep "pid=$p," | awk '{print $4}' || true
    done | sort -u
    ;;
  alive)
    "${T[@]}" has-session -t "$sess" 2>/dev/null && echo yes || echo no
    ;;
  stop)
    "${T[@]}" kill-server 2>/dev/null || true
    sleep 0.5
    rm -rf "$S" 2>/dev/null || { sleep 1; rm -rf "$S"; }
    ;;
  *)
    echo "unknown command: $cmd" >&2; exit 2
    ;;
esac

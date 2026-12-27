#!/bin/sh
# gate.sh — HEXE's commit gate (CI's stable/debug job; the tests also go on
# past a red crate), run in the foreground with each step's real exit code
# recorded.
#
# Usage: sh .claude/skills/gate/gate.sh [--no-test] [--keep-going] [-- <extra cargo test args>]
#   --no-test     names + fmt + clippy only
#   --keep-going  run every step even after a failure (default: stop at the first)
# Logs: target/gate/<step>.log. Exit: 0 green, 1 a step failed, 3 OOM-killed (rerun).
#
# Never wrap this in a wait-loop or pgrep poll: run it directly (or as one
# background Bash call and wait for its notification).

set -u
cd "$(git rev-parse --show-toplevel)" || exit 2

no_test=0 keep=0
while [ $# -gt 0 ]; do
  case "$1" in
    --no-test) no_test=1 ;;
    --keep-going) keep=1 ;;
    --) shift; break ;;
    *) echo "gate: unknown option $1" >&2; exit 2 ;;
  esac
  shift
done

# Tests must never reach the user's live X display.
unset DISPLAY WAYLAND_DISPLAY
: "${CARGO_INCREMENTAL:=0}" "${CARGO_BUILD_JOBS:=2}"
export CARGO_INCREMENTAL CARGO_BUILD_JOBS

logs=target/gate
mkdir -p "$logs"
summary="" worst=0

step() { # name cmd...
  name=$1; shift
  start=$(date +%s)
  "$@" >"$logs/$name.log" 2>&1
  rc=$?
  secs=$(( $(date +%s) - start ))
  case $rc in
    0) verdict=ok ;;
    137) verdict="OOM-KILLED (137): rerun, not a failure" ;;
    *) verdict="FAILED (exit $rc)" ;;
  esac
  summary="$summary
  $name: $verdict  [${secs}s, $logs/$name.log]"
  if [ $rc -ne 0 ]; then
    # A genuine failure (1) always wins over an OOM (3).
    if [ $rc -eq 137 ]; then [ $worst -eq 0 ] && worst=3; else worst=1; fi
    [ $keep -eq 1 ] || return 1
  fi
  return 0
}

run() {
  step names sh scripts/check-names.sh || return
  step fmt cargo fmt --all -- --check || return
  step clippy cargo clippy --workspace --all-targets --locked -- -D warnings || return
  # --no-fail-fast: a red crate does not hide the ones after it. It stands
  # before "$@", which may bring a `--` of its own.
  [ $no_test -eq 1 ] || step test cargo test --workspace --locked --no-fail-fast "$@" || return
  # Hexglass's JavaScript (docs/design/hexglass.md §9): optional, skipped
  # with a message when node is absent.
  if [ $no_test -eq 0 ]; then
    if command -v node >/dev/null 2>&1; then
      step js node --test 'crates/hexe-core/src/browser/hexglass/test/*.test.mjs'
    else
      summary="$summary
  js: skipped (no node on PATH)"
    fi
  fi
}
run "$@"

echo "gate (CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS):$summary"
if [ -f "$logs/test.log" ]; then
  echo "  test totals: $(grep -E '^test result:' "$logs/test.log" | awk '{p+=$4; f+=$6; i+=$8} END {printf "%d passed, %d failed, %d ignored", p, f, i}')"
  grep -E '^    [^ ].* \.\.\. FAILED$|^---- .* stdout ----$' "$logs/test.log" | head -20
fi
for s in clippy fmt names; do
  if [ -f "$logs/$s.log" ] && printf '%s' "$summary" | grep -q "$s: FAILED"; then
    echo "  --- $s (last 25 lines) ---"; tail -25 "$logs/$s.log"
  fi
done
case $worst in 0) echo "GATE: GREEN" ;; 3) echo "GATE: OOM, rerun with CARGO_BUILD_JOBS=2" ;; *) echo "GATE: RED" ;; esac
exit $worst

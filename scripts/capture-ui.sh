#!/bin/sh
# UI capture harness: renders every scenario of the test-only capture
# module (crates/hexe-tui/src/testkit/capture/) at 80x24, 120x40 and
# 200x60 into docs/design/captures/ (.txt, .ansi, MANIFEST.tsv).
#
#   scripts/capture-ui.sh                    write the captures
#   scripts/capture-ui.sh --check            fail if any .txt capture changed
#   scripts/capture-ui.sh [--check] FILTER   only file stems containing FILTER
#
# Test-only: the harness is #[cfg(test)] code and never ships.
set -eu
repo=$(cd "$(dirname "$0")/.." && pwd)
test=capture_all
if [ "${1:-}" = "--check" ]; then
    test=capture_check
    shift
fi
export HEXE_CAPTURE_DIR="$repo/docs/design/captures"
export HEXE_CAPTURE_ONLY="${1:-}"
export CARGO_INCREMENTAL=0
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 RUST_TEST_THREADS=4
cd "$repo"
exec env -u DISPLAY cargo test -p hexe-tui --bin hexe "testkit::capture::$test" \
    -- --ignored --exact --test-threads=1 --nocapture

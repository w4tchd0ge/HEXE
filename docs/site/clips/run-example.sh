#!/bin/sh
# Starts HEXE on a fresh example project for a VHS tape, isolated from the user's own setup:
# throwaway config and data directories, default config with the tutorial and tips off (as the
# screenshot scenes have it). Usage (from a tape): sh docs/site/clips/run-example.sh
set -eu
HEXE_BIN=${HEXE_BIN:-target/debug/hexe}
dir=$(mktemp -d "${TMPDIR:-/tmp}/hexe-clip.XXXXXX")
trap 'rm -rf "$dir"' EXIT INT TERM
mkdir -p "$dir/config" "$dir/data"
printf '[tutorial]\nmode = "off"\n' > "$dir/config/config.toml"
clear
"$HEXE_BIN" --config-dir "$dir/config" --data-dir "$dir/data" --example

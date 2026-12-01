#!/usr/bin/env bash
# Build a lightweight release binary of hexe.
#
#   scripts/build-release.sh [--ref <git ref>] [--out <dir>] [--smallest]
#                            [--jobs <n>] [--features <list>]
#
#   --ref <ref>      Build that commit/branch (e.g. main) from a clean export
#                    instead of the files in this checkout. Uncommitted
#                    changes are never part of a --ref build.
#   --out <dir>      Where the binary goes (default: dist/).
#   --smallest       Optimise for size over speed (opt-level "s", fat LTO).
#                    Slower build, slightly slower binary, smaller file.
#   --jobs <n>       Parallel rustc jobs (default: 2; the build is memory
#                    hungry, and exit code 137 means the kernel killed it).
#   --features <l>   Extra cargo features, comma separated. The default
#                    feature set is always built. Never add render-pdf-mupdf
#                    to a binary you give to others (AGPL).
#
# The release profile in Cargo.toml is already tuned for a small binary
# (thin LTO, one codegen unit, stripped symbols). This script adds nothing to
# the source tree: every extra setting is passed through the environment.
# Panics keep unwinding (no panic=abort): hexe contains panics in hooks and
# restores the terminal on the way out.
set -euo pipefail

ref=""
out="dist"
smallest=0
jobs=2
features=""

while [ $# -gt 0 ]; do
    case "$1" in
        --ref) ref="${2:?--ref needs a value}"; shift 2 ;;
        --out) out="${2:?--out needs a value}"; shift 2 ;;
        --smallest) smallest=1; shift ;;
        --jobs) jobs="${2:?--jobs needs a value}"; shift 2 ;;
        --features) features="${2:?--features needs a value}"; shift 2 ;;
        -h|--help) sed -n '2,22p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "build-release: unknown argument: $1" >&2; exit 2 ;;
    esac
done

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

src="$root"
target="$root/target"
if [ -n "$ref" ]; then
    commit="$(git rev-parse --verify --quiet "$ref^{commit}")" \
        || { echo "build-release: no such ref: $ref" >&2; exit 2; }
    src="$target/release-src"
    rm -rf "$src"
    mkdir -p "$src"
    git archive "$commit" | tar -x -C "$src"
    # An export must never share build output with the checkout: cargo then
    # takes the two source trees for one and calls a stale binary fresh.
    target="$root/target/release-ref"
else
    commit="$(git rev-parse HEAD)"
    if ! git diff --quiet HEAD -- . 2>/dev/null; then
        echo "build-release: note: this checkout has uncommitted changes; they are part of the build" >&2
    fi
fi
short="$(git rev-parse --short "$commit")"

export CARGO_TARGET_DIR="$target"
export CARGO_BUILD_JOBS="$jobs"
export CARGO_INCREMENTAL=0
# Belt and braces: the profile already strips, keep it so if it ever changes.
export CARGO_PROFILE_RELEASE_STRIP=symbols
export CARGO_PROFILE_RELEASE_DEBUG=0
if [ "$smallest" -eq 1 ]; then
    export CARGO_PROFILE_RELEASE_OPT_LEVEL=s
    export CARGO_PROFILE_RELEASE_LTO=fat
fi

args=(build --release --locked -p hexe-tui --bin hexe)
if [ -n "$features" ]; then
    args+=(--features "$features")
fi

echo "build-release: building hexe at $short (jobs=$jobs, smallest=$smallest)" >&2
(cd "$src" && cargo "${args[@]}")

mkdir -p "$out"
name="hexe-$short"
if [ "$smallest" -eq 1 ]; then
    name="$name-small"
fi
cp "$target/release/hexe" "$out/$name"
ln -sfn "$name" "$out/hexe"

size="$(du -h "$out/$name" | cut -f1)"
version="$("$out/$name" --version 2>/dev/null || true)"
echo "build-release: $out/$name ($size) ${version}" >&2
echo "$out/$name"

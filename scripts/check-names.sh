#!/bin/sh
# check-names.sh — fail when any file in the repository names another
# web-security proxy product or its hosted services. HEXE is a standalone
# product (user order 2026-12-07): code, UI text, docs, design notes, QA
# records, the checklist, agent configuration and the original build prompt
# describe what HEXE does, with no comparison.
#
# Pattern: case-insensitive *word* match (`git grep -i -w`) on the product
# and vendor names and their service hosts in the word list below. A word
# match on the product name already covers every name pair that follows it.
# The old tool names HEXE still reads as legacy keymap / config / serde
# aliases (see `crates/hexe-tui/src/keymap/legacy.rs`) are NOT matched: users'
# old files must keep loading, so those tables keep them.
#
# Checked set = every tracked (and, locally, untracked-but-not-ignored) text
# file EXCEPT this script (it holds the word list), `Cargo.lock` and the
# license texts. Binary files (renders, images) are skipped.
#
# Usage: scripts/check-names.sh   (exit 0 clean, 1 offending lines, 2 error)

set -u

cd "$(git rev-parse --show-toplevel)" || exit 2

pattern='burp|burpsuite|portswigger|caido|burpcollaborator\.net|oastify\.com|portswigger\.net|caido\.io'

set -- \
  ':(exclude)scripts/check-names.sh' \
  ':(exclude)Cargo.lock' \
  ':(exclude)LICENSE' \
  ':(exclude)THIRD_PARTY_NOTICES.md' \
  ':(exclude)**/LICENSE-*'

hits=$(git grep --untracked -I -i -n -w -E "$pattern" -- . "$@")
status=$?
if [ "$status" -gt 1 ]; then
  echo "check-names: git grep failed (exit $status)" >&2
  exit 2
fi

if [ "$status" -eq 0 ]; then
  echo "check-names: a file names another proxy product;" \
    "say what HEXE does instead, with no comparison:" >&2
  printf '%s\n' "$hits" | cut -d: -f1,2 >&2
  exit 1
fi

echo "check-names: clean"
exit 0

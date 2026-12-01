#!/bin/sh
# check-names.sh — fail when a shipped file names another web-security
# proxy product (tutorial brief §14: "Nothing that ships names Burp or its
# tools").
#
# Pattern: case-insensitive *word* match (`git grep -i -w`) on the product
# name `burp`, its one-word spelling `burpsuite` and the vendor
# `portswigger`. A word match on `burp` already covers every tool-name pair
# that follows it ("Burp Suite", "Burp Repeater", "Burp's Inspector",
# "Burp-specific"). The tool names on their own (Repeater, Intruder,
# Collaborator, …) are NOT matched: HEXE still reads them as legacy keymap
# and config aliases (see CLAUDE.md, witch-theme renames), so matching them
# would only produce false positives.
#
# Shipped set = every tracked (and, locally, untracked-but-not-ignored)
# file in the repository EXCEPT the internal notes listed below, so a new
# shipped file is covered without editing this script. That includes
# `crates/**` (source, assets, default config/keymap/theme files,
# snapshots, tests), `README.md`, `CONTRIBUTING.md`, `LICENSE`, the
# manifests, `docs/hexe.1`, `docs/CONFIG.md`, `docs/KEYBINDINGS.md`,
# `docs/ARCHITECTURE.md`, `docs/EXTENSIONS.md`, `docs/FINDINGS.md`,
# `docs/PACKAGING.md`, `docs/SUPPLY_CHAIN.md`, `docs/alt-shortcuts.md`,
# `docs/roadmap.md`, `docs/examples/**`, `docs/wiki/**`, `.github/**` and
# `scripts/**`.
#
# Internal notes that may keep the name (not checked): the spec, the
# original build prompt, the audits (`docs/audit/**`, `docs/ui-audit/**`), QA records, the checklist, agent
# configuration, the design notes and UX specs (`docs/design/**`,
# `docs/ux/**` — internal specs; listed as a notice, never a failure) and
# this script.
#
# Usage: scripts/check-names.sh   (exit 0 clean, 1 offending lines, 2 error)

set -u

cd "$(git rev-parse --show-toplevel)" || exit 2

pattern='burp|burpsuite|portswigger'

# Internal notes: allowed to keep the name.
set -- \
  ':(exclude)docs/hexe-spec.md' \
  ':(exclude)docs/BUILD_PROMPT.md' \
  ':(exclude)docs/audit/**' \
  ':(exclude)docs/ui-audit/**' \
  ':(exclude)docs/qa/**' \
  ':(exclude)docs/reference/**' \
  ':(exclude)docs/design/**' \
  ':(exclude)docs/ux/**' \
  ':(exclude)PROJECT_CHECKLIST.md' \
  ':(exclude)CLAUDE.md' \
  ':(exclude).claude/**' \
  ':(exclude)scripts/check-names.sh'

hits=$(git grep --untracked -I -i -n -w -E "$pattern" -- . "$@")
status=$?
if [ "$status" -gt 1 ]; then
  echo "check-names: git grep failed (exit $status)" >&2
  exit 2
fi

# Notice only: UX specs and the non-brief design notes are internal, but a
# name there tends to leak into UI text later.
notice=$(git grep --untracked -I -i -n -w -E "$pattern" -- \
  'docs/ux/**' 'docs/design/**' \
  ':(exclude)docs/design/lens-shell.md' \
  ':(exclude)docs/design/lens-shell-additions.md' \
  ':(exclude)docs/design/apprentice-rework.md' \
  ':(exclude)docs/design/tutorial.md')
if [ -n "$notice" ]; then
  echo "check-names: notice (internal specs, not a failure):" >&2
  printf '%s\n' "$notice" >&2
fi

if [ "$status" -eq 0 ]; then
  echo "check-names: a shipped file names another proxy product;" \
    "say what HEXE does instead, with no comparison:" >&2
  printf '%s\n' "$hits" | cut -d: -f1,2 >&2
  exit 1
fi

echo "check-names: clean"
exit 0

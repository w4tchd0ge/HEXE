#!/bin/sh
# prune.sh — list HEXE worktrees with their merge state and target/ size, and
# optionally delete the target/ of worktrees whose branch is already in main.
#
# Usage: sh .claude/skills/prune-worktrees/prune.sh                 # report only (default)
#        sh .claude/skills/prune-worktrees/prune.sh --clean-targets  # rm -rf target/ of SAFE rows
#
# SAFE = branch merged into local main AND worktree not locked AND no
# uncommitted changes AND not the coordinator AND not a held line AND not the
# worktree this runs from. It never removes a worktree or a branch: it prints
# the `git worktree remove` commands for the user to run.

set -u
cd "$(git rev-parse --show-toplevel)" || exit 2
here=$(pwd -P)
main_ref=main
# Lines held off main on purpose (see memory: apprentice-tier3-build).
held=" feat/at-foundations "

clean=0
[ "${1:-}" = "--clean-targets" ] && clean=1

tsv=$(mktemp "${CLAUDE_JOB_DIR:-${TMPDIR:-/tmp}}/prune.XXXXXX") || exit 2
trap 'rm -f "$tsv"' EXIT

git worktree list --porcelain | awk '
  /^worktree /{p=substr($0,10); b="(detached)"; l=0}
  /^branch /{b=substr($0,8); sub("refs/heads/","",b)}
  /^locked/{l=1}
  /^$/{print p "\t" b "\t" l}
  END{if(p!="") print p "\t" b "\t" l}' | sort -u > "$tsv"

total=0 freeable=0
printf '%-8s %-7s %-42s %s\n' SIZE STATE BRANCH PATH
while IFS="$(printf '\t')" read -r path branch locked; do
  [ -d "$path" ] || { printf '%-8s %-7s %-42s %s\n' - gone "$branch" "$path (missing: git worktree prune)"; continue; }
  kb=0
  [ -d "$path/target" ] && kb=$(du -sk "$path/target" 2>/dev/null | cut -f1)
  total=$((total + kb))
  state=open
  if [ "$branch" != "(detached)" ] && git merge-base --is-ancestor "$branch" "$main_ref" 2>/dev/null; then state=merged; fi
  why=""
  [ "$locked" = 1 ] && why="locked"
  case "$path" in */coordinator) why="coordinator" ;; esac
  case "$held" in *" $branch "*) why="held" ;; esac
  [ "$(cd "$path" && pwd -P)" = "$here" ] && why="this worktree"
  [ "$path" = "$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null | sed 's#/\.git$##')" ] && why="main checkout"
  if [ -z "$why" ] && [ -n "$(git -C "$path" status --porcelain --untracked-files=no 2>/dev/null)" ]; then why="dirty"; fi
  mark=""
  if [ "$state" = merged ] && [ -z "$why" ]; then
    mark=" SAFE"
    freeable=$((freeable + kb))
    if [ $clean -eq 1 ] && [ "$kb" -gt 0 ]; then rm -rf "$path/target" && mark=" SAFE, target/ removed"; fi
  fi
  [ -n "$why" ] && mark=" ($why)"
  printf '%-8s %-7s %-42s %s%s\n' "$((kb / 1048576))G" "$state" "$branch" "$path" "$mark"
done < "$tsv"

echo
echo "target/ total: $((total / 1048576)) GiB; SAFE to clean: $((freeable / 1048576)) GiB"
[ $clean -eq 1 ] || echo "Nothing deleted. Rerun with --clean-targets to remove the SAFE rows' target/."
echo "Fully remove a merged worktree yourself with: git worktree remove <path> && git branch -d <branch>"
df -h / | tail -1

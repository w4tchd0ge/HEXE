---
name: prune-worktrees
description: List HEXE's agent worktrees with merge state and target/ size, and free disk by deleting the build output of worktrees already merged into main. User-invoked only, because it deletes files.
disable-model-invocation: true
---

# /prune-worktrees — reclaim disk from finished lanes

1. Run the report (it deletes nothing):
   ```sh
   sh .claude/skills/prune-worktrees/prune.sh
   ```
   Each row shows the worktree's `target/` size, whether its branch is `merged` into local
   `main` or still `open`, and why it is protected (`locked`, `coordinator`, `held`, `dirty`,
   `this worktree`, `main checkout`). `SAFE` rows are merged and unprotected.
2. Show the user the SAFE rows and the GiB total. A merged branch can still be a live
   session's working copy, so check the coordinator's `STATUS`/`NOTICE.md` in
   `/home/user/HEXE/.claude/worktrees/coordinator/.coordination/` for lanes still in use.
   **Ask before deleting.**
3. On their yes:
   ```sh
   sh .claude/skills/prune-worktrees/prune.sh --clean-targets
   ```
   This removes only `target/` of SAFE rows (it rebuilds in about 10 minutes if a lane is
   reopened). It never removes a worktree, a branch or source files.
4. Removing whole worktrees is the user's call. Suggest
   `git worktree remove <path> && git branch -d <branch>` for merged rows they no longer want,
   and `git worktree prune` for `gone` rows.

Never touch the coordinator's worktree or a held line (the script's `held` list:
currently `feat/at-foundations`); update that list when a held line lands on main.

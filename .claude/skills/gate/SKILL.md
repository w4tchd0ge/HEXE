---
name: gate
description: Run HEXE's commit gate (check-names, cargo fmt --check, clippy -D warnings, cargo test --workspace) in the current worktree with real exit codes, OOM detection and a short verdict. Use before every commit, before marking a checklist item done or a branch ready, and whenever an agent report needs "the gate result".
---

# /gate — HEXE's commit gate

Runs the same commands as CI's stable/debug job in the **current worktree**, with
its own `target/`, and prints one verdict.

## How to run

```sh
sh .claude/skills/gate/gate.sh                # full gate
sh .claude/skills/gate/gate.sh --no-test      # names + fmt + clippy only (fast check while iterating)
sh .claude/skills/gate/gate.sh -- -p hexe-core  # extra args go to `cargo test` (a narrower test run is NOT the gate)
```

- A full test run takes 10–25 minutes. Start it as one Bash call with
  `run_in_background: true` and wait for its completion notification.
- On the shared dev box, prefix it with `/home/user/.local/bin/hexe-slot` (a build
  limiter; waiting for a slot is normal) and wrap long runs in `timeout 3600`, so a
  hung test can't hold a slot for every session.
- Don't wrap it in a `while pgrep …; sleep` loop or poll its log: a self-matching
  `pgrep` loop hangs forever and the agent never reports.
- Run it once on the finished item; a green gate on an unchanged tree doesn't need
  a second run (the coordinator reads your gate log instead of re-gating).
- Before a large build, read the coordinator's `NOTICE.md`
  (`/home/user/HEXE/.claude/worktrees/coordinator/.coordination/NOTICE.md`). If it says to pause, don't build.

## Reading the result

| Last line | Meaning | What to do |
|---|---|---|
| `GATE: GREEN` (exit 0) | all steps passed | commit, report the test totals line and the log path |
| `GATE: RED` (exit 1) | a step failed; its tail or the failing tests are printed | fix, rerun |
| `GATE: OOM, rerun…` (exit 3) | rustc or a test was SIGKILLed (137): memory, not a bug | `free -g`, then rerun with `CARGO_BUILD_JOBS=2` |

Full logs are in `target/gate/<step>.log`. `DISPLAY` is unset for the run, so tests
never touch the user's live desktop.

## Report

Quote the verdict line and the `test totals` line verbatim in the agent report
("gate: GREEN, 7120 passed, 0 failed, 20 ignored"). Delete your worktree's `target/`
when the branch is finished (disk is shared).

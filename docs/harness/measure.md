# Measuring the harness change

The 2026-12-13 harness change (one owner per item, one check on finished work;
`docs/design/decisions.md`) aims at the same quality for fewer tokens. This is
how to tell whether it did, by comparing the next 2–3 items against 2–3 recent
ones built under the old role process.

## What to compare

| Measure | Why | How |
|---|---|---|
| Tokens per item | the cost the change targets | `item_tokens.py` below: output, cache writes and cache reads per branch |
| Subagent share | how much went into hand-offs | the `subagent_output` column against `output` |
| Issues found later | quality: what the single check missed | `QA-n` entries in `docs/qa/ISSUES.md` (and `CQ-n` in `docs/chaotic-qa/ISSUES.md`) filed against the item **after** it was ticked, up to two weeks later |
| Time to done | wall-clock cost, including waits | first transcript timestamp on the branch → the tick commit (`git log -1 --format=%ci <hash>`) |
| Retry rounds | whether the completion criteria are clear | count of fix rounds after the first full check (from the commits or the owner's report) |

Compare items of similar size and kind (an interactive item against an
interactive one, an engine item against an engine one); a small sample can only
show a large effect, so read it as a direction, not a statistic.

## Tokens per item

```sh
python3 -I docs/harness/item_tokens.py <branch> [<branch> ...]
```

It sums `usage` from the local transcripts (`~/.claude/projects/*HEXE*/**/*.jsonl`,
subagents included), once per API request, for messages recorded on the given
git branches. Caveats:

- An agent started with `isolation: worktree` works on an auto-named branch
  (`worktree-agent-<id>`). Find those for an item with
  `git branch --contains <item commit>` or from the merge commit's parents, and
  pass them too.
- Cache reads are cheap per token but dominate the count; compare output and
  cache writes first.
- The coordinator's merge and gate work is on its own branch; leave it out of
  both sides.

Baseline example (old process, ST0, `feat/st0-remove-classic`, 2026-12-12/13):
3 086 requests, 1.47 M output tokens of which 1.38 M from subagents, 11.4 M cache
writes, 537 M cache reads.

## Recording the result

After the 2–3 new items, add a short table (item, branch, output tokens, cache
writes, later issues, time to done) and one line of judgement to the end of this
file. If quality dropped, say which criterion would have caught it and propose
the change to `CLAUDE.md` "Definition of done" to the user.

| Item | Branch | Output tokens | Cache writes | Later issues | Time to done |
|---|---|---|---|---|---|
| ST0.c part 1 | `feat/st0c-target-lens` | 234 k (206 k subagent) | 1.61 M | – | 1 h 50 (17:33 → 19:23 UTC) |
| ST0.c part 2 | `feat/st0c2-target-port` | 445 k (429 k subagent) | 3.58 M | 2 regressions caught by its own gate (fca9e21b, 7a6d9a15) | ~4 h 30 (19:23 → 23:55 UTC, two main merges) |
| ST3 part 1 | `feat/st3-dispatcher` | ≥ 96 k (one owner agent; transcript read mid-run, 04:08 UTC) | ≥ 0.25 M | – | ~2 h (03:14 → ~05:15 UTC, one main merge) |
| ST3 part 2 | `feat/st3b-tree-help` | not read (one owner agent) | – | – | ~2 h 30 (≈05:50 → ≈08:20 UTC; one main merge, one gate rerun for a fmt-only red) |
| PC7 | `feat/pc7-oracle-provider` | ≥ 147 k (135 k subagent) for the first owner, who ran out of context; a second owner finished (merge, real-app run, gate) | ≥ 0.81 M | 3 found by its own real-app run (QA-3010 fixed, QA-3011/3010 open minor) | ~5 h (09:03 UTC → tick; one main merge) |
| QA-2777 (ST2 follow-up) | `feat/st2c-field-role` | not read (one owner agent) | – | – | ~1 h to the real-app run (≈07:00 → 07:56 UTC), then the gate; no main merge; cell snapshots unchanged on the first run |
| ST5 · Traffic (lane A) | `feat/st5a-roles-traffic` | not read (one owner agent; context summarised once) | – | – | long build-slot waits (often 20–35 min per scoped run with 2 slots machine-wide); one main merge |
| ST5 · Held + sockets (lane C) | `feat/st5c-remaining-lenses` | not read (one owner agent) | – | – | slot waits 5–15 min per scoped run; only 1 of 5 planned lens groups done in one context (Held + sockets); Signals, Comparer, Transmuter/Cauldron, Extensions/Settings left for a fresh agent |
| ST5 · Signals + Comparer (lane C part 2) | `feat/st5c2-signals-comparer` | not read (one owner agent) | – | – | scoped test runs 10–15 min each under load; the disk filled once mid-run (machine-wide, 100 %), truncating one source file (restored from git) |
| ST5 · Transmuter + Extensions/Settings (lane C part 3) | `feat/st5c3-transmuter-settings` | not read (one owner agent; context summarised once) | – | 1 filed (QA-3060, open minor limitation) | build-slot waits 10–20 min per scoped run (2 slots machine-wide, a parallel lane-C agent); one main merge |
| ST5 · Dashboard + Scanner + Apprentice (lane C last views) | `feat/st5d-last-views` | not read (one owner agent; context summarised once) | – | 1 filed (QA-3063, Opaque shim still used by Target/Ritual/plugin tabs) | build-slot waits up to 16 min per scoped run; first gate RED on one clippy `type_complexity` (fixed), one main merge |
| ST5 · Ritual + Target view (lane E) | `feat/st5e-ritual-target` | not read (one owner agent) | – | QA-3063 fixed for Ritual and Target (PluginTab left to ST6); 1 filed (QA-3065, test flake) | scoped runs 8–12 min each (one build at a time, ~15 GB disk free); one main merge |
| ST4 | `feat/st4-export-atspi` | not read (one owner agent) | – | 3 filed by its own spike/run (QA-3029..3031, open minor) | ~5 h (≈04:40 UTC → tick; main had not moved; one gate rerun for two red tests) |
| ST6 part 1 (ST6.1 + ST6.2) | `feat/st6-part1-plugintab` | not read (one owner agent; context summarised once) | – | none filed; the real-app run (native demo `Hosts seen`, keys, mouse, ⋯ menu, row menu, help, 80×24) found nothing | build-slot waits 10–15 min per scoped run; one main merge before the gate |
| ST6 part 2 (ST6.3–ST6.5, plugin API 1.9) | `feat/st6-part2-api19` | not read (one owner agent) | – | follow-ups filed in `docs/qa/ISSUES.md` (see the ST6 checklist line) | build-slot waits 10–25 min per scoped run (2 slots machine-wide, other lanes gating); core-first check, then one workspace clippy and scoped test runs; one main merge before the gate |

Judgement (ST0.c): the port itself was mechanical; most of part 2's cost was a load-only tutorial failure that a scoped test run cannot show, found only by the full gate and by pinning the run to two cores.
| F13 bar slots (+F11/F12/F3/F4) | `feat/bar-slots` | not read (one owner agent; two mid-task API rulings from the coordinator folded into the spec) | – | see the lane report | build-slot waits per scoped run; one main merge before the gate |

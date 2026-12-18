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

Judgement (ST0.c): the port itself was mechanical; most of part 2's cost was a load-only tutorial failure that a scoped test run cannot show, found only by the full gate and by pinning the run to two cores.

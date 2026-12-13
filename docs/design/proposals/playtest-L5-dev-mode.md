# Proposal L5 — a dev mode for gathering performance numbers
Status: approved 2026-12-13 (user: all as recommended). No code. Playtest item L5 (`docs/playtest-2026-12.md`).
L5 comes first; L4 (opt-in statistics) is built on the same counters.

## 1. The ask
A dev mode for the author to gather stats. Triage: "Only log levels and two benches exist;
no frame timing, no overlay."

## 2. Today
- **Loop.** `event_loop` in `crates/hexe-tui/src/app.rs` is one `tokio::select!`: input
  (`apply_queued`), engine notices (`apply_notices`), timers, then a draw (`draw_frame`)
  when `AppState.dirty` is set. There is no periodic tick. Batch caps: 64 input events,
  4096 wheel events, 256 notices. **The cause of a redraw is not recorded. No frame is timed.**
- **Notices.** `crates/hexe-tui/src/engine/notice.rs`: a bounded channel of 1024.
  `NoticeStats` (offered, accepted, delivered, dropped) exists but is only logged at
  shutdown. Queue depth is never read.
- **History.** Every database call runs on `spawn_blocking` (`hexe-core/src/history/mod.rs`);
  the recorder inserts in batches of ≤ 256 rows or 50 ms. `RecorderStats` counts rows and
  batches. No insert or query latency is measured.
- **Logging.** `crates/hexe-tui/src/logging.rs`: a daily file in `<state dir>/logs`, filter
  from `HEXE_LOG`, `[logging] level` or `--debug`. There are no `tracing` spans anywhere.
- **Benches.** Four in `crates/hexe-core/benches/` (`ingest`, `world`, `piece_store`,
  `real_store`). None in `hexe-tui`. The semantic-tree spec sets a budget ("< 1 ms tree
  build and < 2 ms draw at 200×60") that nothing measures in the running app.
- **Headless driver.** The tutorial's headless run (`tutorial/headless_tests.rs`) drives the
  real app on a `TestBackend` with a real engine through `testkit/driver.rs`. All of it is
  `#[cfg(test)]`: it is not in the binary.
- **CLI.** Hand-written parser in `crates/hexe-tui/src/cli.rs`.

## 3. Constraints and earlier decisions
- Rule 4: "Rendering is a pure function of state … it performs no I/O." The overlay reads a
  snapshot of counters held in state; timing wraps the draw call from outside.
- Rule 5: "Never block the UI thread." Dumps are written off the UI thread.
- Logging: "log file only, never stdout".
- Rule 10: the overlay is a node in the tree. Keys: actions only, no default chord.
- "No telemetry" (`docs/BUILD_PROMPT.md`). L5 keeps it: everything here stays on the
  machine. Nothing in this proposal needs a decision reversed.

## 4. Design
### 4.1 Switch
`hexe --dev` or `HEXE_DEV=1`. Not a config key, so a config file or a project cannot turn
it on. Dev mode adds the overlay, the trace buffer and the `dev.*` actions. It changes no
behaviour and opens no test hook.

### 4.2 Counters (one module, used by L4 too)
`crates/hexe-tui/src/perf/`, with the histogram type in `hexe-core` (`hexe_core::perf`, no
terminal types) so the engine can record too.

- **Types.** `Counter` (u64) and `Histogram` (fixed power-of-two buckets, 0.125 ms to 8 s
  plus overflow; an array of u64). Recording is one clock read and one increment. No
  allocation, no lock on the UI thread, no strings.
- **Always compiled, recording only when on** (dev mode, or L4 opted in). When off, a
  measuring point is one branch.

| Id | What | Where it is taken |
|---|---|---|
| `frame.total` | one frame, from dirty to flushed | around `draw_frame` |
| `frame.tree`, `frame.draw`, `frame.flush` | tree build, role renderers, terminal write | inside the draw path |
| `input.to_draw` | input event read → the frame that shows it is flushed | timestamp taken on the `hexe-input` thread |
| `loop.events`, `loop.notices` | events and notices applied before a frame | `apply_queued`, `apply_notices` |
| `redraw.cause` | a count per cause: input, notice, timer, resize, full | a `mark_dirty(Cause)` in place of `dirty = true` |
| `notice.depth`, `notice.dropped`, `notice.resync` | channel fill (capacity − free), drops | `engine/notice.rs` |
| `history.insert`, `history.rows_per_batch` | one recorder batch | `history/recorder.rs` |
| `history.query`, `history.search` | one query, one FTS search | the one `spawn_blocking` wrapper |
| `history.wait` | time a call waited for the blocking pool | same wrapper |
| `action.apply` | time in `apply_action`, per `Category` | the action choke point (rule 3) |
| `startup.ms` | process start → first frame | once |

`redraw.cause` needs every `dirty = true` site changed to a call that names its cause. It
is the largest mechanical change here and also the most useful number.

### 4.3 Overlay
`dev.overlay_toggle` shows a panel in the top-right corner, 38×10, over the content. It
never takes focus and clicks pass through it. It refreshes at most 4 times a second and
only on frames that are drawn anyway: it never makes the app redraw.

80×24:

```
 Traffic  all  in scope  · 12,431                   ┌ dev · 2.1 s window ─────────────┐
━ ▸ Traffic ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━│ frame  p50 1.9  p95 4.2  max 11 │
  #     method host            path          status │  tree 0.6 · draw 1.1 · flush .2 │
▸ 12431 GET    shop.test       /cart         200    │ in→draw p50 3.0  p95 7.5 ms     │
  12430 POST   shop.test       /api/login    302    │ frames 41 · ev/f 1.3 · nt/f 6.0 │
  12429 GET    shop.test       /static/a.js  200    │ cause  in 9 · nt 30 · tm 2      │
  12428 GET    shop.test       /             200    │ notices 12/1024 · drop 0 · rs 0 │
  12427 GET    cdn.test        /lib.css      200    │ hist ins 2.4  qry 0.9  wait 0.1 │
  12426 GET    shop.test       /favicon.ico  404    │ slow >16 ms: 0     trace 4096 ● │
  12425 GET    shop.test       /robots.txt   200    └─────────────────────────────────┘
  …
 Traffic                                     □ open · □ filter · □ peek · DEV
```

- Times are milliseconds. `window` is the time the numbers cover; `dev.overlay_reset`
  clears it. `dev.overlay_detail` cycles: summary (above) → frame histogram → history.
- The status line shows `DEV` in dev mode whether or not the overlay is up.
- At a wide size the panel is the same size in the same corner. Below 60 columns the
  overlay is one line above the status line: `frame 1.9/4.2 · in→draw 3.0 · nt 12`.

### 4.4 Trace buffer
- A guard `perf::span(SpanId)` around render, apply, notice handling and each history call.
  `SpanId` is a closed enum. A record is `{ id, start, duration, a, b }` with two numbers
  (rows returned, bytes, batch size). 24 bytes, in a ring of 4096 per thread.
- In dev mode each record is also emitted as a `tracing` span under the target
  `hexe::perf` at TRACE, so `HEXE_LOG=hexe::perf=trace` puts them in the normal log file.
- `dev.trace_dump` writes the ring to `<state dir>/dev/trace-<time>.jsonl` (0600) off the
  UI thread and toasts the path.
- **Slow-frame capture.** When a frame takes longer than `--dev-slow-ms` (default 50) the
  ring is dumped once, at most one dump per 10 s and 20 per session. This is how a stutter
  seen in a playtest becomes a file.
- The trace holds ids and numbers only. No request bytes, hosts, paths or filter text. An
  action is recorded as its static action id.

### 4.5 Scripted runs
`hexe --bench-scenario <name> [--out <file>]`: start headless (a `TestBackend` of a given
size, a real engine, a temporary project), play a script, write the counters, exit.

- The driver is today's `testkit` driver, which is test-only. Proposal: move the driver
  (not the tests) behind a cargo feature `dev-scenarios`, off by default and off in release
  builds. Scenarios then run against an optimised binary, which a `cargo test` run is not.
- A scenario is data: a seed step (generate N rows, or open `HEXE_BENCH_DB`) and a list of
  `Action`s and input events with pacing. Same vocabulary as the tutorial steps.
- First set: `scroll-traffic-100k`, `filter-typing`, `resize-storm`, `ingest-while-scrolling`
  (the loopback demo shop feeds rows while the list scrolls), `recast-edit-1mib`,
  `tutorial-full` (every tutorial step).
- Output is the L4 stats file format (`hexe.stats/v1`) plus the scenario name. `hexe stats
  diff <a> <b>` prints p50/p95 changes. A scenario never fails on a time by itself; a
  budget check is a separate, opt-in flag, because shared build machines are noisy.

### 4.6 Tree schema (brief)
`Status dev.perf` under the root, state `HIDDEN` when off, children `Term`/`Definition`
pairs per line (`frame p95` → `4.2 ms`). Not a live region. Actions on it:
`dev.overlay_toggle`, `dev.overlay_detail`, `dev.overlay_reset`, `dev.trace_dump`. All
text is HEXE's own. The node and the `dev.*` actions exist only in dev mode, so the
palette and help do not list them otherwise.

## 5. Security and failure modes
- Nothing leaves the machine. Dumps and scenario output are local files, 0600.
- A trace or stats file holds no target data, so it can be attached to a bug report.
- Measuring changes the measured: the overlay's own draw cost is inside `frame.draw`. The
  panel says so in its detail view; scenario runs keep the overlay off.
- A failed dump (disk full, no state dir) is one toast and a log line; the app goes on.
- Clock steps: only the monotonic clock is used.
- `--bench-scenario` in a build without the feature prints one line and exits non-zero.
- A dev-mode panic goes through the same terminal-restoring panic hook as any other.

## 6. Out of scope
Flame graphs and sampling profilers (use `perf` on the scenario binary). Memory profiling
beyond one resident-size reading per dump. Engine-internal network timing (it has its own
`Timings`). CI performance gates. Any upload.

## 7. Plan
| Step | Content | Size |
|---|---|---|
| D1 | `perf` module: counters, histograms, the switch, `frame.*`, `loop.*`, `startup.ms` | S (2–3 days) |
| D2 | `mark_dirty(Cause)` at every dirty site; `input.to_draw` | M (about 1 week, mostly mechanical) |
| D3 | notice and history measuring points in the engine and core | S |
| D4 | overlay: node, renderer, three detail views, actions | M |
| D5 | trace ring, `tracing` target, dump, slow-frame capture | S–M |
| D6 | `dev-scenarios` feature, `--bench-scenario`, first six scenarios, `hexe stats diff` | M–L |

D1–D3 give L4 everything it needs. D6 can come last.

## 8. Decisions for you
1. Switch: `--dev` and `HEXE_DEV=1`, never a config key? **Recommended: yes.**
   → decided: yes, `--dev` and `HEXE_DEV=1`, never a config key.
2. Is dev mode documented for users (so a tester can attach a trace to a bug report), or
   hidden? **Recommended: documented.**
   → decided: documented.
3. Scripted runs: (a) move the headless driver behind a `dev-scenarios` cargo feature so
   scenarios run on an optimised binary (**recommended**); (b) keep it test-only and run
   scenarios as `cargo test`/`cargo bench` targets.
   → decided: (a) the headless driver moves behind a `dev-scenarios` cargo feature.
4. Slow-frame capture on by default in dev mode, at 50 ms? **Recommended: yes.**
   → decided: yes, at 50 ms.
5. Counters always compiled (one branch when off) so L4 can use them without a second
   build? **Recommended: yes.**
   → decided: yes.

# WP-15 — Signals (Oracle, Canary), Jobs, Scans, evidence

**Size:** L · **Depends on:** WP-03, WP-06, WP-08 · **Wave:** 5

## Goal
Oracle keeps its health on screen and links each interaction to the request that planted the
payload; Canary has one empty state; scan tasks show their host and never clear without undo;
evidence uses the exchange view; job output lines pivot.

## REDESIGN sections
§4.26, §4.27, §4.29 (evidence) · §2.6 Severity badge, List/table · P1, P3, P5.

## Files likely touched
`tools/oracle/**`, `tools/canary/**`, `tools/jobs/**`, `tools/scanner/**`, `tools/evidence.rs`,
`testkit/capture/wp_15.rs` (populated Canary, running/failed jobs, scan fixtures).

## Must NOT touch
`crates/hexe-core/src/graph/**` (WP-08 adds `PlantedBy`), `tools/target/**`.

## Tasks
1. Oracle: health glyph and both switcher items never drop; payload bar folds into the context
   line below 100; interactions/payloads as a switcher pair; `Planted by` column + `t`; Off screen
   button `[ Open Settings › Oracle ]` and both backends in the copy; `graph_node` for interactions.
2. Canary: one empty state with no canaries; `Hits · N`; live keys; `t` and graph node on hits;
   populated harness fixture.
3. Scans: Host column, `↻` running only, `←N` reruns, severity badge, state-based hints, `Shift+X`
   clear with undo, rerun shows target + count and confirms above the threshold, `Target` first in
   the Ran card, one empty state, counts once; replace `EvidenceView` with the shared exchange view
   with marks.
4. Jobs: `m map` instead of `s Services`; graph node on output lines with a URL (`t`, `Ctrl+R`);
   populated/failed captures.

## Acceptance criteria
Captures `signals__*` (+ `signals__canary-populated`), `jobs__*` (+ `jobs__tools-running`,
`jobs__tools-failed`), `jobs__scans-*` match §4.26–4.27 at 80/120/200. Tests: Oracle health at
80 cols, `t` from an interaction opens the planting request, scan clear undo, rerun confirm. Gate green.

## Closes
A-367, A-369, A-370, A-371, A-372, A-373, A-374, A-375, A-376, A-377, A-384, A-385 (UI), A-386,
A-387, A-388, A-389, A-390, A-193, A-194, A-591 (Oracle/Jobs), A-609 (rerun); UA3 SCAN-04/06, JOBS-01.

**Also closes / keeps:** A-508 (scan check name flex column), A-509 (Oracle payload/IP cuts).

## Deviations
_(fill in when done)_

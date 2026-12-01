# WP-14 — Map, Run flow, Findings

**Size:** L · **Depends on:** WP-03, WP-06, WP-08 · **Wave:** 5

## Goal
Map shows status as text, keeps `Next` in view, lands pivots on the entity; the Run flow uses the
outbound header with live keys; Findings keeps status visible, keys the evidence → request pivot,
and folds its chip rows.

## REDESIGN sections
§4.22, §4.23, §4.24, §4.25 · §2.6 Card, Severity badge, Outbound confirm · P1, P3.

## Files likely touched
`tools/target/**` (surface, card, scope, creds, run, batch, services URL table), `tools/findings/**`,
`testkit/capture/wp_14.rs` (incl. a real path card with Next, URL table, Run confirm fixtures).

## Must NOT touch
`crates/hexe-core/src/graph/**` (WP-08 owns derivation; this package consumes it), `tools/jobs/**`.

## Tasks
1. Tree: status column as counts text, severity badge component, host/service hints `t · .`,
   chips pinned over the card title, empty-tree hints, minimap rule, unfocused tree without band.
2. Card: `Next` pinned with `↓ N more`; Job row selects its job; Credentials section; node title in
   the status line; row menu titled with `Run ›`.
3. Scope/creds/URLs: grouped rules with match counts and the closing line; disabled Add while
   checking; one verb Remove; graph node on creds; URL table on `fit_columns`.
4. Run: outbound header + scope rule line over the argv review; live key line; remembered run
   toast names target; blocked/not installed in the same frame. Replace the URL-table status
   mapper with the theme helper.
5. Findings: filter-row chips `sev ▾ status ▾`; status column always; evidence row `#id host`,
   `t` traffic, `m` map (finding → host pivot), one empty state, count once, one "on" style.

## Acceptance criteria
Captures `map__*`, new `map__card-next`, `map__urls`, `run__confirm-in-scope`,
`run__confirm-out-of-scope`, `findings__*` match §4.22–4.25 at 80/120/200. Tests: Job row selects
the job; `t` on evidence opens Traffic at that row; status text in `none` mode; run confirm keys
follow a rebinding. Gate green.

## Closes
A-350, A-351, A-352, A-353, A-354, A-355, A-356, A-357, A-358, A-359, A-360, A-361, A-362, A-363,
A-364, A-365, A-366, A-378, A-379, A-380, A-381, A-382, A-383, A-408, A-411, A-520 (URL mapper),
A-521 (findings copy), A-530; UA4 RUN-01..03, FINDINGS-05; UA5 SCOPE-01.

**Also closes / keeps:** A-502, A-507 (Findings title flex column), A-409 (classic Graph: capture or freeze). From the WP-01 UX review: Findings shows **two reverse bars** in 16 colours / `none` (the selected list row and the unfocused detail field); keep one focus cue (REDESIGN §2.3).

## Deviations
_(fill in when done)_

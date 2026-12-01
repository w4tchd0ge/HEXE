# WP-09 — Traffic, Logger, sockets, exchange

**Size:** L · **Depends on:** WP-03, WP-06, WP-08 · **Wave:** 5

## Goal
Traffic keeps its strong frameless base and gains truthful columns, a one-pane exchange under 100
columns, sockets on the same grammar, and the pivot cues of P1.

## REDESIGN sections
§4.1, §4.2, §4.3 · §2.6 List/table · §3.1 verb table (`t`, `x`) · P1, P5, P6.

## Files likely touched
`tools/proxy/{render.rs,lens_list.rs,lens_render.rs,websockets.rs,filter.rs,mod.rs (history parts only),columns.rs}`,
`tools/peek.rs`, `tools/brief.rs`, `tools/logger/**`, `testkit/capture/wp_09.rs`.

## Must NOT touch
`tools/proxy/intercept*.rs` (WP-11), `editor/**` (WP-10), chrome files owned by WP-03.

## Tasks
1. Columns via `fit_columns`: Path flex (Logger: Path outranks Host and Tool), size with units,
   size bar optional (off below `two`), identity columns fold, metric columns never; links
   column `F1 C S` from graph facets; 3 separate marker cells; middle-cut paths; `ERR <cause>`;
   in-flight rows (needs an engine "request started" notice — if the engine has none, add it in
   `hexe-core` proxy events, small).
2. Minimap thumb drawn over status marks; only when > 2 screens.
3. Exchange: one message at a time below `two` with `Tab`; header rules with view switch
   `raw hex render` on every exchange incl. Logger; read-only and caveats last to drop; failed
   exchange copy; `Show in Traffic` lands in the row's own view.
4. Sockets: list │ message from `two`, connection crumb, flag words, `t` = handshake.
5. Filter grammar shared by proxy and Logger (`status:`, `host:`, `method:`, `source:`,
   `session:`); unknown term → context-line error.
6. Selection after filter/delete lands on a surviving row; HTTP status/method via theme helpers
   (delete the mapper at `proxy/render.rs:919`).
7. Logger: `apprentice` source chip; cleared state names the key; one time format.

## Acceptance criteria
Captures `traffic__*` (all states incl. 60×20) match REDESIGN §4.1–4.3; new `traffic__in-flight`,
`traffic__exchange-open` at 80 (one pane), `traffic__sockets` at 120 (two columns). Tests: column
fit at 80/120/200, `status:404` in proxy, selection clamp, `t` from sockets, Shift+wheel in the
exchange. Gate green.

## Closes
A-151, A-153, A-154, A-155, A-156 (Traffic hints), A-158, A-160, A-161, A-162, A-163, A-164, A-166,
A-167, A-168, A-171, A-172, A-173, A-174, A-175, A-176, A-177, A-178, A-179, A-195, A-196, A-198,
A-199, A-200, A-201, A-202, A-203, A-505, A-520 (proxy mapper), A-602; UA3 TRAFFIC-02..04.

**Also closes / keeps:** A-004 (status chips via the filter grammar), A-093, A-094 (Mark rows column, click toggles), A-170 (view switch rows in the pane menu), A-522 (size bar optional, method weight).

## Deviations
_(fill in when done)_

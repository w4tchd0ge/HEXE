# WP-08 — Pivot engine: numbered, cached, send-and-open, new edges

**Size:** L · **Depends on:** WP-02, WP-04 · **Wave:** 3

## Goal
Make pivoting the fastest thing in the app: numbered pivot rows, instant (cached) pivot sections,
useless pivots dropped, send-and-open, new pivots for edges the graph already knows, and the
`PlantedBy` edge for OAST interactions.

## REDESIGN sections
§3.5 (mechanisms P-a … P-f, new counts) · §2.6 Context menu and pivot section · P1.

## Files likely touched
`crates/hexe-core/src/graph/{derive.rs,pivot.rs,edge.rs,node.rs}` (new pivots: finding → host,
host → creds, same session via `session:` filter, params of a request, resent-as; `PlantedBy`
edge from an OAST payload's `origin_ref`), `crates/hexe-core/src/history` filter (`session:`,
`origin:` terms in `logger_text`/structured filter), `crates/hexe-tui/src/menu.rs`
(`pivot_entries*`: numbering, ranking, drop-equals-view, title), `app.rs` **pivot region only**
(`run_pivot`, `complete_pivot`, send-and-open, pivot cache), `crates/hexe-tui/src/engine/` graph
glue (cache per node), `testkit/capture/wp_08.rs` (FakeEngine graph reply so pivot sections render
in the harness — harness follow-up 1).

## Must NOT touch
Tool `graph_node` implementations (each view WP adds its own: Oracle, Ritual, Jobs, Credentials,
plugins); `ui/menu.rs` layout beyond the numbered key column.

## Tasks
1. Ranking and numbering: specific-first; digits `1`–`9` in `[menu]` while a pivot section exists;
   drop a pivot whose result equals the current view's set.
2. Cache: `GraphApi` reply cached per `NodeId` for the session (bounded LRU, invalidated on store
   change notices); section drawn from cache immediately, refreshed in place without moving the
   selected row; uncached rows under one `loading…` row.
3. `recast.send_and_open` / `ritual.send_and_open` behaviour and the pivot rows `Open in Recast`
   / `Open in Ritual`; `[send] follow` config (Q-09).
4. New pivots + filters; remove the "not supported in Logger yet" toast.
5. `PlantedBy`: when an OAST payload is minted from a request/Ritual/Scanner, store `origin_ref`
   on the payload; the graph derives interaction → planting request.
6. Harness: FakeEngine pivot reply; captures of the row menu with pivots.

## Acceptance criteria
- Captures `overlay__row-menu` (with pivots), `map__row-menu` match REDESIGN §2.6/§4.8.
- Tests for each new pivot (core unit tests over a seeded store), ranking, dedupe, cache refresh
  keeps selection, `.`+digit runs pivot N, send-and-open switches tab.
- Pivot counts: a test table encoding REDESIGN §3.5 rows 5–10, 14, 15, 21, 27, 36 (keys pressed in
  testkit) passes.
- Gate green.

## Closes
A-052, A-090 (core: RevealInsertion lands — UI part in WP-12), A-590, A-592, A-593, A-597, A-598,
A-385 (core), A-591 (core part).

**Also closes / keeps:** A-596 (toast `Created F-6 · Enter opens`).

## Deviations
_(fill in when done)_

# WP-02 — Layout kit: tiers, content area, fit_columns, truncation, pane rule

**Size:** M · **Depends on:** WP-01 · **Wave:** 2

## Goal
One set of layout primitives every view and the plugin host use: the five layout tiers instead
of 19 width literals, a content area with fixed padding, a label/value grid, table column fitting
with one flex column, middle-cut truncation for paths, `↓ N more` cues, and a single pane-rule
function (the two copies go).

## REDESIGN sections
§2.1 (spacing, rules, tiers, column fit, truncation) · §2.3 (pane rule, separators) · §2.6 Pane
header rule, List/table (layout part), Card (label column) · P4, P6.

## Files likely touched
- new `crates/hexe-tui/src/ui/kit/{mod.rs,layout.rs,table.rs,truncate.rs,rule.rs}`
- `crates/hexe-tui/src/shell/levels.rs` (`Tier` enum + `Tier::of(width)`, height classes; keep existing constants as the tier boundaries)
- `crates/hexe-tui/src/tools/mod.rs` (`pane_block`/`lens_block` delegate to `ui::kit::rule`; `STACK_BELOW` becomes a tier rule; `RenderCx` carries `tier`)
- `crates/hexe-tui/src/tools/deck.rs` and `tools/findings/render.rs:1145-1175` (delete the copied pane block, call the kit) — only those functions
- `crates/hexe-tui/src/toast.rs` and the copies of the 44 constant (`clipboard.rs:44`, `recast.rs:141`, `ritual/mod.rs:125`, `proxy/intercept.rs:89`, `plugin_tab/mod.rs:95`, `hooks/app.rs:36`, `target/run.rs:882`) → `ui::kit::TOAST_MAX` (one-line edits)
- `crates/hexe-tui/src/testkit/capture/wp_02.rs` (new: adds a 60×20 size to the main scenarios) + `capture/mod.rs` one line

## Must NOT touch
Any tool's render logic beyond the one-line constant swaps and the two pane-block copies; `theme/`
(WP-01 done); `keymap/`; `app.rs`; `ui/status_bar.rs`; `shell/context_line.rs` (WP-03).

## Tasks
1. `Tier` (`narrow` 60–79, `compact` 80–99, `two` 100–149, `three` 150–199, `wide` ≥ 200) and
   `HeightClass`; put `tier` in `RenderCx`; a unit test maps every old breakpoint to a tier.
2. `content(area) -> Rect` (rule row out, 1 cell left/right) and `label_grid(rows) -> (label_w, value_x)` (12, grows to ≤ 16).
3. `fit_columns(&[ColumnSpec], width) -> Vec<u16>`: one flex column (min 32 while an optional
   column remains), fixed columns sized to content max within `[min,max]`, declared give-way order.
4. `truncate::middle_path(s, w)` (keeps last segment and last query param), `truncate::end(s, w)`,
   grapheme- and cell-width-aware, escape-model safe; property tests (proptest) for width and
   never cutting inside an escape.
5. `rule::pane_rule(title, meta, switch, focused, more_below)` with the give-way of §2.6; the
   classic framed form stays in `pane_block` (frozen) but uses the same title builder.
6. Lint test: no `area.width <`/`>` literal comparisons outside `shell/levels.rs` and `ui/kit/`
   (grep-based test with an allow-list for the classic shell); the allow-list starts with today's
   sites and every later WP removes its own.
7. Harness: add size 60×20 for traffic, recast, map, findings, scans, held (wp_02.rs).

## Acceptance criteria
- `--check`: existing captures unchanged **except** findings/deck captures where the copied block
  differed (list each changed file under Deviations, with the reason).
- New 60×20 captures exist for the six views.
- Unit/property tests for tiers, fit_columns (no `…` in the flex column when it fits), middle cut.
- The lint test passes with the allow-list; the allow-list is in the test file with one line per site.
- Gate green.

## Closes
A-500 (helper), A-501, A-503, A-510 (helper), A-600 (mechanism), A-605 (harness), A-621, A-024, A-410 (60-col size).

**Also closes / keeps:** A-023 (one meaning per glyph via the kit), A-604 (max prose width 72), A-506 (minimap rule helper).

## Deviations
_(fill in when done)_

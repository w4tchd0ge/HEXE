# WP-03 — Status line, context line, toasts, event log

**Size:** L · **Depends on:** WP-02 · **Wave:** 3

## Goal
The two chrome lines tell the truth and lead with the pane's verbs; toasts are recorded; the
Dashboard stub becomes the Event log.

## REDESIGN sections
§2.6 Context line, Status line, Toast and event log, Empty/loading/error states · §4.1 (shell
parts), §4.10 · P1, P5.

## Files likely touched
- `crates/hexe-tui/src/shell/context_line.rs`, `shell/context_line/`, `shell/exchange_line.rs`, `shell/rail.rs`, `shell/app_rail.rs`
- `crates/hexe-tui/src/ui/status_bar.rs`
- `crates/hexe-tui/src/toast.rs`, new `crates/hexe-tui/src/ui/event_log.rs` (+ `Overlay::EventLog` in `app.rs`, small)
- `crates/hexe-tui/src/tools/dashboard.rs` (retire: `tab.select.1`/classic tab point to the Event log; Q-11)
- `crates/hexe-tui/src/shell/lens.rs` (named crumbs, count nouns per lens)
- `assets/keymap.default.toml` (`app.event_log` ⓟ, no other edits)
- `crates/hexe-tui/src/testkit/capture/wp_03.rs`

## Must NOT touch
`tools/<tool>/` render code (views supply data through `ToolView::context_line` / hints as today —
if a tool must change its hint ranking, that is its own WP); `keymap/mod.rs`; `menu.rs`; `hit.rs`.

## Tasks
1. Context line: named crumbs (`host 127.0.0.1:9000`), switcher never collapsed above `narrow`
   with a visible `▾`, give-way order with active chips/clear/count/lens chip pinned, spanning list
   + detail columns from `two` until the exchange line needs room, filter-error state.
2. Status line: left `Lens › pane · n/N noun`; middle shown only without a rail; `Proxy stopped ·
   why · Restart` at every width; `◆ no project · in memory`; unread log badge `!N`/`✗N`; right:
   hint ranking = pane verbs first (tool hint priority), ≤ 5, globals folded into `Space more` /
   `Ctrl+P` from `three`; toast beside hints from `two`, replaces them only below `two`; modes and
   overlays show their own keys (A-055, A-058, A-092).
3. One key-label formatter (`keymap::labels`, long form; compact only on status-line give-way) —
   the formatter exists in WP-04; this package uses it everywhere in chrome.
4. Event log: ring buffer per project (persist last 500 to `<project>/events.jsonl`, 0600, off the
   UI thread), every Warn/Error toast appended with source and a target (`Action` to jump);
   overlay with filter by level, Enter jumps, `c` copies; Space ▸ App `l`, Go `l`.
5. Empty states that read the run state (proxy stopped, no project, engine starting) via the shared
   helper; one empty state per lens rule as a helper the tools call.

## Acceptance criteria
- Captures: `traffic__populated`, `traffic__proxy-stopped`, `traffic__filter-applied`,
  `toast__error`, `toast__success`, `mode__mark-rows`, `insertion__checks-menu` match REDESIGN
  §4.1 chrome rows at 80/120/200; new `event-log__populated` / `event-log__empty` captures.
- Tests: chips give-way never drops an active chip (property test over widths 60–220); toast
  appended to the log; badge counts; proxy-stopped chip clickable → `proxy.restart`.
- Gate green; `--check` updated captures committed.

## Closes
A-001, A-002, A-003, A-006, A-007 (chrome part), A-009, A-010, A-013, A-014, A-015, A-016, A-017,
A-018, A-019, A-020, A-150, A-152, A-156 (chrome), A-159, A-197, A-525, A-601, A-617, A-188;
UA3 TRAFFIC-02, UA5 SHELL-01.

**Also closes / keeps:** A-005, A-011, A-022, A-025 (classic tab bar overflow), A-407, A-523, A-524, A-526, A-527, A-572, A-616. Keep: A-560 (live-keymap hints, give-way). From WP-01 (Q-14): `[ui] theme = "bogus"` warns **and keeps the previous theme** on reload: in `AppState::apply_config_with`, keep `theme_inputs.choice` when `ThemeChoice::parse` fails (test with a reload from `nightshade`).

## Deviations
_(fill in when done)_

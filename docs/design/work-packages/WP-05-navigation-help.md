# WP-05 — Navigation and help: Go menu, Space menu, Keys overlay, palette

**Size:** L · **Depends on:** WP-03, WP-04 · **Wave:** 4

## Goal
One navigation surface (Go) with one letter table and one-phrase hints; the Space menu holds
verbs only; help ("Keys") is built from the live chain; the palette ranks Recent/Here first and
speaks lens names.

## REDESIGN sections
§3.1 navigation letters · §3.4 · §2.6 Quick menus, Command palette · §4.5, §4.6, §4.7 · P2, P7.

## Files likely touched
`shell/quick_menu.rs`, `shell/app_quick.rs`, `ui/quick_menu.rs`, `help.rs`, `help/`, `ui/help.rs`,
`palette.rs`, `ui/overlay.rs` (palette render only), `app.rs` (`open_lens_menu` → Go menu; help
chain from `chain()` not `tool_chain()` — two small edits), `assets/keymap.default.toml`
(`[go_menu]`, `[leader]`, `[mode_menu]` tables only), `tools/descriptor.rs` (per-tab one-phrase
`hint` field), `testkit/capture/wp_05.rs`.

## Must NOT touch
`keymap/mod.rs` logic (WP-04), tool render files, `ui/status_bar.rs` (WP-03).

## Tasks
1. Shared letter table (REDESIGN §3.1) used by Go, Space, classic Go rows **and context menus**;
   today's Go letters are the reference (Extensions `x`, Settings `e`); remove the Space Go column;
   lens chip and lens menu open Go; retire `open_lens_menu`'s own rows.
2. Quick-menu component **keeps today's look** (user decision 2026-11-28): one highlighted letter
   inside each name, no letter column, no per-row hint; the highlighted row's one-phrase
   description goes to the status line; centred box for Space (no bottom sheet); disabled rows with
   reasons; chords on every Mode row; Resize disabled with one pane.
2b. **Context menus get in-word quick letters** from the same table (stable per action: Send to
   Recast `r`, Ritual `i`, Compare `p`, Copy as `y`, Highlight `h`, Comment `c`, Delete `d`;
   `menu.rs` letter assignment + `ui/menu.rs` drawing + `[menu]` keymap rows); digits `1`–`9` stay on
   pivot rows (WP-08); a disabled row's letter toasts its reason; the status line shows `letter runs
   · 1–9 pivots · Esc`. Replaces MENU-06's "no letter-jump" rule.
3. Keys overlay: title `Keys · <screen>`, groups This screen (≤ 12 from a per-tool top list) /
   This lens / Everywhere / Mouse / Terminal notes (notation line, selection bypass), built from
   `chain()` (mode/overlay first), `↓ N more · PgDn`.
4. Palette: Recent (5), Here, then lenses; categories = lens names with tool names as keywords;
   score floor; count line; no-match next step; hover selects.
5. Descriptor `hint` strings for every tab and plugin view (P7).

## Acceptance criteria
- Captures `overlay__go-menu`, `overlay__space-menu`, `overlay__mode-menu`, `overlay__help`,
  `overlay__help-filtered`, `overlay__palette-*`, `overlay__lens-menu` (now = Go) match REDESIGN
  §4.5–4.7 at 80/120/200.
- Tests: K6 letter uniqueness across menus; help opened in Mark rows / Resize / Apprentice lists
  that surface's keys as This screen; palette `map` finds Target actions.
- Mouse: rows run on release; wheel scrolls; hover selects in the palette.
- Gate green.

## Closes
A-030, A-031, A-032, A-033, A-034, A-035, A-036, A-037, A-039, A-040, A-041, A-042, A-043, A-044,
A-045, A-046, A-047, A-048, A-050, A-528, A-561, A-562, A-571, A-575, A-579 (palette); UA4 QUICK-02/03.

**Also closes / keeps:** A-038, A-049, A-051, A-053, A-095, A-096. Keep: A-626 (memoise help/palette rows per keymap generation).

## Deviations
_(fill in when done)_

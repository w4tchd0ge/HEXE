# WP-19 — Settings and Extensions

**Size:** S · **Depends on:** WP-03, WP-07 · **Wave:** 5

## Goal
Small truth and consistency fixes in Settings and Extensions, plus drag-resizable Settings.

## REDESIGN sections
§4.28 (Extensions, Settings) · §3.3 M6 · P5.

## Files likely touched
`tools/settings/**`, `tools/extensions/**`, `testkit/capture/wp_19.rs`.

## Must NOT touch
`config/**` schema semantics (only labels/units shown), `keymap/`.

## Tasks
1. Settings: `↓ N more` on the section list, fixed 2-cell letter gutter (kept when unfocused),
   human units, `asks first`, depth + source in Settings › Display, sections │ fields gutter
   (SplitPct) with persistence.
2. Extensions: hints only for a selected plugin; unload via menu with undo (no `x`); plugins
   folder path with copy.

## Acceptance criteria
Captures `settings__*`, `extensions__*` match §4.28 at 80/120/200. Tests: section cue, drag resize,
unload undo. Gate green.

## Closes
A-391, A-392, A-399, A-400, A-401, A-538, A-588 (Settings); UA4 SETTINGS-03.

**Also closes / keeps:** from WP-01 (Q-17): Settings › Display lists the five palettes in `[ui] theme` (`config/schema.rs` `THEMES`: graphite, graphite-light, nightshade, high-contrast, high-contrast-light; dark/light as aliases), updating `tools/settings` tests and, with WP-17, the tutorial Settings step (`MenuRow("light")`).

## Deviations
_(fill in when done)_

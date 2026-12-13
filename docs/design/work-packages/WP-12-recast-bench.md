# WP-12 — Recast, groups, Cast Settings, Quick Cast, insertion mode

**Size:** L · **Depends on:** WP-03, WP-06, WP-08 · **Wave:** 5

## Goal
Recast fires only with its target and scope on screen, shows operation state honestly, stacks
under 100 columns; groups preview their target set; Cast Settings shows values truthfully; Quick
Cast names its target and asks above the threshold; insertion mode is readable and lands from pivots.

## REDESIGN sections
§4.14 (insertion), §4.15, §4.16, §4.17, §4.21 · §2.6 Target chip, Action bar, Outbound confirm · P1, P3.

## Files likely touched
`tools/recast.rs`, `tools/recast/**`, `tools/cast_settings/**`, `tools/quick_cast*.rs`,
`ui/cast_form.rs`, `tools/insertion/**`, `ui/mod.rs` (insertion legend only), `testkit/capture/wp_12.rs`
(incl. failed / cancelled / pending cast fixtures).

## Must NOT touch
`tools/ritual/**` (WP-13, even though Quick Cast runs through Ritual: call its public API only),
`tools/proxy/**`, `editor/**`.

## Tasks
1. Action bar component on Recast: `[ Cast ]` + target chip (scope verdict, options), secondary
   left-packed; single Cast through `OutboundPolicy` (out of scope asks once per target per session).
2. Operation state: pending `↻ Sending · N s · Esc cancels`; cancelled attempt kept; failed copy;
   draft forks (`draft (from 2/3)`, undo keeps the replaced draft).
3. Stack below 100 (`compact`), one pane at a time in `narrow`; attempt shown on the response rule.
4. Menu: title `Request · → host`, anchored under the context line, `Edit ›` submenu, no Send to
   Recast inside Recast; pivot hint and `derived ·` line; target host as a pivot.
5. Groups: chip `Cast group · n → h hosts · mode ▾`, outbound confirm for multi-host/race;
   dialog keys and purpose line; Enter on `▾` opens; classic toast.
6. Cast Settings: full view names, `●/○` values, row cursor, help on its own row, picker key line.
7. Quick Cast: title, target chip footer, threshold confirm, started toast with host and route.
8. Insertion: underlined candidates (no fg insertion), hot reversed, legend owns the label, mode
   name `Insertion points`, Shift+click marks, pivot `RevealInsertion` lands in the mode on the point.
9. Replace the Recast and Cast Settings HTTP status mappers with `theme.http_status`.

## Acceptance criteria
Captures `recast__*` (incl. new `recast__pending`, `recast__cancelled`, `recast__failed`,
`recast__out-of-scope-confirm`), `insertion__*`, `recast__group-dialog`, `recast__cast-settings*`
match §4.14–4.21 at 80/120/200. Tests: single Cast out of scope asks; Quick Cast > 100 asks; Esc
cancels in flight; pivot lands in insertion mode; keyboard + mouse for the bar and chip. Gate green.

## Closes
A-012, A-054, A-055, A-056, A-057, A-088, A-089, A-090 (UI), A-091, A-250, A-254, A-255, A-256,
A-257, A-258, A-259, A-260, A-261, A-262, A-263, A-264, A-265, A-266, A-267, A-268, A-269, A-270,
A-271, A-272, A-273, A-274, A-275, A-276, A-277, A-278, A-301, A-368, A-504, A-534 (view), A-595,
A-603, A-606, A-607; UA3 RECAST-01/05, GROUP-02, INSERT-01; UA4 GROUP-03, CAST-01.

## Deviations
_(fill in when done)_

# WP-13 — Ritual, Transmuter, Comparer, Scry

**Size:** L · **Depends on:** WP-03, WP-06, WP-08 · **Wave:** 5

## Goal
Ritual adopts the bench header (target + scope + volume on every view, Cancel never drops);
Transmuter shows one bar, a next step and its source; Comparer gets one list and an aligned diff;
Scry shares the diff component.

## REDESIGN sections
§4.18, §4.19, §4.20, §4.13 (Scry) · §2.6 Action bar, Diff view · P3, P4.

## Files likely touched
`tools/ritual/**`, `tools/transmuter/**`, `tools/comparer/**`, `scry/**`, `testkit/capture/wp_13.rs`.

## Must NOT touch
`tools/recast/**` (WP-12; reuse the action-bar component from `ui/kit` once WP-12 exposes it — if
WP-12 has not landed, build the bar in `ui/kit/action_bar.rs` here and WP-12 adopts it).

## Tasks
1. Ritual bar: item, `[ ■ Cancel ] [ ⏸ Pause ]`/`▶ Start` + target chip + volume + attack type on
   every view; views as the bar switch; Start through `OutboundPolicy`; progress once.
2. Results: `§n name` headers, empty metric columns hidden, `Filter:` label, bracketed active
   chips, rows in the menu; graph node per row and `t`; status mapper → theme helper.
3. Positions underlined + numbered; zero-width § visible; form row cursor on focus; copy fixes
   (`Replace N results?` → Traffic › all).
4. Transmuter: one bar for the focused panel, ghost next-step row, edited-output mark, undo on
   remove, source named and `t` back.
5. Comparer: one list with A/B marks, filler-aligned diff with `+ − ~` gutter, legend line, even
   split, lens-name origins, `t`; unified at `narrow`.
6. Scry: title `Scry · quick compare`, same diff component, `c` to Comparer.

## Acceptance criteria
Captures `ritual__*`, `transmuter__*`, `comparer__*` (+ new `ritual__running`, `ritual__narrow` at
60×20, `transmuter__chain`, `scry__two-sides`) match §4.18–4.20 at 80/120/200 (+60×20). Tests:
Cancel present at 60 cols while running; Start > threshold asks; diff alignment with one-sided
lines; `t` from a result row. Gate green.

## Closes
A-087, A-252, A-253, A-279, A-280, A-281, A-282, A-283, A-284, A-285, A-286, A-287, A-288, A-289,
A-290, A-291, A-292, A-293, A-294, A-295, A-296, A-297, A-298, A-299, A-300, A-608, A-537 (diff);
UA3 RITUAL-01/02, TRANSMUTER-01; UA4 RITUAL-04.

## Deviations
_(fill in when done)_

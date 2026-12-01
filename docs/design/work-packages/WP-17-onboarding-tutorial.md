# WP-17 — Onboarding, tutorial, tips, dialogs, project picker

**Size:** M · **Depends on:** WP-03, WP-05 · **Wave:** 5

## Goal
First-run and learning surfaces use lens names, fit 80×24, name their keys, and never lose data
silently (quit with in-memory history).

## REDESIGN sections
§4.9 (quit), §4.11, §4.13 (too small) · §2.6 Modal and confirm · P5, P7.

## Files likely touched
`ui/onboarding.rs`, `ui/onboarding/**`, `onboarding/**`, `ui/tutorial.rs` (not the backdrop —
WP-01 changed it), `ui/live.rs`, `tutorial/**` (+ `assets/tutorial/*.toml` copy), `project_picker.rs`,
`ui/overlay.rs` (projects render only), `dialog.rs` (quit builder), `ui/mod.rs` (too-small copy),
`testkit/capture/wp_17.rs`.

## Must NOT touch
`tools/**`, `keymap/mod.rs`.

## Tasks
1. Tutorial step: box form at 80×24 (strip only below 20 rows), anchored away from its rows,
   `Enter next · Esc leave` from the keymap; Continue names the chapter.
2. Tips/tours: pointer never over the title, box away from the anchor, tour takes no edit key,
   provisional `tip.ok`/`tip.dismiss_forever`.
3. Walkthrough and terminal step: lens names, sized to content, keys in the status line, spinner,
   undo toast after applying a terminal, one first-run status format.
4. Project picker: placeholder instruction, `Enter create` only with a name, example-project row.
5. Quit: in-memory history → loss line + Cancel default; destructive class keys.
6. One brand spelling in UI copy.
7. Update the headless tutorial test for changed anchors and text; play it at 80×24 and 160×45.

## Acceptance criteria
Captures `onboarding__*`, `tutorial__*` (step-look at 80×24 = box form), `dialog__quit` (+ new
`dialog__quit-in-memory`), `overlay__projects-*`, `traffic__too-small` match §4.11/§4.9. Tutorial
headless test green. Gate green.

## Closes
A-026, A-059, A-060, A-061, A-062, A-063, A-064, A-065, A-066, A-067, A-068, A-069, A-070, A-071,
A-072, A-073, A-074, A-075, A-076, A-611; UA4 TUTORIAL-02/03; UA5 ONBOARD-02.

## Deviations
_(fill in when done)_

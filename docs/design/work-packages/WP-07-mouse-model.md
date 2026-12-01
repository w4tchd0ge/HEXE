# WP-07 — Mouse model and parity

**Size:** M · **Depends on:** WP-02, WP-04 · **Wave:** 3

## Goal
Make the pointer rules M1–M10 true app-wide.

## REDESIGN sections
§3.3 (M1–M10) · P2.

## Files likely touched
`hit.rs` (release-firing by `consequence()`, grab margins, `click_slop`, modifiers carried into
`Action::Click`), `input.rs`, `terminal.rs` (capture on/off at runtime), `config/settings.rs`
(`[mouse] capture`, `click_slop`), `app.rs` **mouse routing region only** (`~4700-4900`:
right-click policy, wheel → horizontal, tab-bar wheel), `tools/mod.rs` (`wheel_delta` horizontal),
`ui/status_bar.rs` **only** the `mouse off` chip (coordinate with WP-03: land after it or rebase),
`help.rs` Mouse group text, `testkit/capture/wp_07.rs`.

## Must NOT touch
Tool render code except replacing `Button` with `ReleaseButton` for the three press-fired
destructive controls (`apprentice/render.rs:902`, `tools/jobs/render.rs:551`, status `S-F9 halt`)
— if those files are mid-change in another WP, leave a note and do it there.

## Tasks
1. ReleaseButton automatically for actions with `Sends`/`Destroys` consequence (central in
   `HitMap::push`), plus the three explicit sites.
2. Right-click: only the target's own menu; chrome without a menu → no-op.
3. Wheel: horizontal + Shift+wheel sideways (editors, wide tables); over a view switcher cycles
   views; tab bar never switches tools.
4. Multi-click tolerance 1 cell (configurable); double = Enter everywhere (fix Canary); triple =
   double on rows.
5. Grab margin ±1 cell on gutters (and verify the lens `│` drag; A-650 — add a drag scenario to
   the harness); 2-cell minimum for tree arrows/steppers (`HitMap` helper).
6. Capture toggle `mouse.capture_toggle`, `[mouse] capture`, `mouse off` status chip, help text
   naming Shift / Option bypass.
7. Shift+click marks (insertion point, Mark rows) — the hit targets carry modifiers; the marking
   itself is wired in WP-12 / WP-09 if they land later.

## Acceptance criteria
- Testkit mouse tests: right-click on a status hint does nothing; Shift+wheel scrolls an editor
  sideways; double-click on a Canary hit opens it; drag on the list │ exchange gutter moves it at
  120×40 (new capture `traffic__gutter-dragged`); capture toggle disables capture (PTY test in
  `tests/pty_*` style).
- Gate green.

## Closes
A-021, A-027, A-028, A-029, A-580, A-581, A-582, A-583, A-584, A-585, A-586, A-587, A-588 (gutter
part for views without splits stays with their WPs), A-589 (mechanism), A-625, A-650.

**Also closes / keeps:** A-622 (add `app.suspend` through the existing terminal handover; keep the restore guard).

## Deviations
_(fill in when done)_

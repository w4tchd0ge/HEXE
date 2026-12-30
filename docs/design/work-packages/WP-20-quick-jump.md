# WP-20 — Quick jump mode

**Size:** M · **Depends on:** TV6, WP-04, WP-05 · **Wave:** 5

> **Tracked as CC6 in `PROJECT_CHECKLIST.md` (2026-12-30), first item after 0.5.2.** Where this file
> says hit map, CC6 wins: targets come from the semantic tree (rule 10) plus the editor's spans.

## Goal
A visible "jump to anything on screen" mode (user decision 2026-11-28): one key labels every
actionable thing on screen with 1–2 letters; typing a label moves the cursor there; then the
context-menu key or Space (both with in-word letters, WP-05) acts on it. Mouse-free reach for any
visible row, token or control in 2–3 keys, plus 2 for the verb.

## REDESIGN sections
§3.6 (all) · §2.6 Context menu (ways to open it) · §3.1 letters (`q` in Space ▸ Find), proposed
matrix row `nav.jump` · P1, P2.

## Files likely touched
new `crates/hexe-tui/src/ui/jump.rs` (state, label assignment, overlay render), `hit.rs` (read-only
use of the previous frame's `HitMap`; a `HitMap::targets()` iterator if missing), `editor/` (an
`anchors()` iterator over parsed spans: request-line parts, header names/values, cookie/param
names/values, JSON keys/values — read-only), `app.rs` (mode entry/exit and the `[jump]` chain —
small), `action.rs` (`nav.jump` exists from WP-04; add `Action::JumpTo(target)` runtime variant),
`assets/keymap.default.toml` (`[jump]` table: letters are runtime, only `Esc`/`Backspace`; `nav.jump`
ⓟ), `config/settings.rs` (`[jump] alphabet`, `editor_anchors`), `shell/app_quick.rs` (Space ▸ Find
`q`, Mode menu row), `ui/status_bar.rs` (mode line), tutorial data (practice task, tip),
`testkit/capture/wp_20.rs`.

## Must NOT touch
Tool render code (labels come from the hit map and editor spans, not from tools); `menu.rs`
letter logic (WP-05 owns it).

## Tasks
1. Target collection after each frame: hit-map regions (rows, panes, chips, buttons, tabs, rail
   rows, status hints, dialog buttons; not menu rows) + editor anchors of visible lines; dedupe
   overlapping regions (smallest wins); skip off-screen and disabled targets.
2. Label assignment: alphabet from config; focused pane first, then reading order; 1 letter if
   ≤ alphabet length, else 2-letter labels for all (no prefix ambiguity); deterministic for a frame.
3. Overlay: label chips over the first cells of each target (`accent_fg` on `accent`; reverse + bold
   in 16/none), typed prefix keeps matches lit and dims the rest; never shifts text.
4. Completion: row → select + focus pane; pane → focus; editor anchor → caret + select token;
   field → focus for typing; button/chip/tab → focus/hover only (never activates; `Enter` does);
   `Shift` on the last letter also opens the context menu for the target.
5. Exit: `Esc` restores the previous cursor; `Backspace` edits; non-matching letter → status
   `no label w…z`, mode stays; mouse click exits and clicks.
6. Entry: `nav.jump` (ⓟ bare key in non-text contexts + a chord that works in text entry),
   Space ▸ Find `q`, Mode menu row, clickable status hint; help "Keys" lists it.
7. Tutorial: practice task "send the cart request to Recast without the mouse" + live tip after the
   first right-click; tutorial checklist in a new `docs/ux/jump.md`.

## Acceptance criteria
- Captures `jump__traffic`, `jump__traffic-typed`, `jump__recast-editor`, `jump__menu-open` at
  80×24 / 120×40 / 200×60 (+ c16, none) match REDESIGN §3.6.
- Tests: label uniqueness and determinism; > 26 targets → two letters; jump to a row selects it;
  jump to an editor anchor selects the token; jumping to a button never fires it; `Shift`+label opens
  the menu; Esc restores; keyboard-only flow "jump · label · menu · r" sends to Recast (opens a
  preloaded tab, nothing sent); mouse click exits.
- Perf: label assignment for a 200×60 frame with 500 targets < 2 ms (testkit cpu budget).
- Gate green; tutorial headless test green.

## Closes
New feature (no audit ID); supports A-569 (keyless pivots), A-589/A-594 (reach without mouse),
P1/P2.

## Deviations
_(fill in when done)_

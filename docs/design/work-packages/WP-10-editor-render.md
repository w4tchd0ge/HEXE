# WP-10 — Editor find, adaptive hex, render view

**Size:** M · **Depends on:** WP-02, WP-04 · **Wave:** 4

## Goal
The message editor gets find, a hex view that always fits, honest cuts; the render view stops
showing raw dumps and debug errors.

## REDESIGN sections
§2.6 Request/response editor · §4.29 Editor, Render · P5.

## Files likely touched
`editor/{mod.rs,layout.rs,render.rs,status.rs,handle.rs}` + new `editor/find.rs`,
`render_view/{draw.rs,mod.rs}`, `assets/keymap.default.toml` (`[editor]` find rows ⓟ; render
scroll keys into a keymap context), `testkit/capture/wp_10.rs`.

## Must NOT touch
Tool files hosting editors; `theme/`.

## Tasks
1. Find bar inside the focused message pane (`editor.find`, next/prev), `match` overlays,
   `k of n` in the status segment, works on raw bytes (escape model), off-thread above 256 KiB.
2. Hex bytes per row from the pane width (16/8/4) so offset+hex+ASCII fit; cut cells end in `›`.
3. `↓ N more` on the rule while content continues; copy of a cut body names the cut.
4. Render: escaped text instead of a hex dump for stray control bytes; fitting dump with `›`;
   one-sentence errors (details to the event log); scroll keys in the keymap; header gives way whole.
5. Horizontal wheel scrolls no-wrap text (with WP-07's events).

## Acceptance criteria
Captures `traffic__non-utf8` (hex fits at 80 and 120), new `editor__find`, `render__text-control`.
Tests: find on non-UTF-8 bytes, find count capped `N+`, hex width per tier, copy-cut toast. Gate green.

## Closes
A-164, A-165, A-169, A-189, A-190, A-191, A-192, A-204, A-570, A-582 (editor part); UA4 EDITOR-02, RENDER-01.

**Also closes / keeps:** A-623 (escape emoji modifiers U+1F3FB–1F3FF and the second regional indicator in `hexe-core/src/http/display.rs`), A-624 (`is_hidden_char` in previews).

## Deviations
_(fill in when done)_

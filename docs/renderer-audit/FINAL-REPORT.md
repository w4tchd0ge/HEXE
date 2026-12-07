# Renderer audit — final report

Branch `renderer-audit` (base `main` efc18f80, 2026-11-29). Six audit runs, five fix rounds, 2026-11-29 → 2026-11-30.
Every run was done by a fresh audit agent that had not seen the patches, on real terminals under private headless displays,
compared against Chromium's own screenshot. Reports: `run-1/` … `run-6/report.md`; before/after: `run-6/before-after/`.

## Result

| Run | HEAD | Cases | PASS | PASS\* | FAIL | FAIL\* (half blocks by design) |
|---|---|---|---|---|---|---|
| 1 | efc18f80 (main) | 49 | 16 | 8 | **25** | — |
| 2 | 8bc4d1c8 | 92 | 59 | 19 | 6 | 8 |
| 3 | f0eb5e4a | 160 | 108 | 19 | 11 | 22 |
| 4 | 3b70b3a8 | 295 | 235 | 23 | 4 | 33 |
| 5 | c0e05443 | 404 | 334 | 27 | 9 | 34 |
| 6 | 880b2fe0 | 472 | 418 | 12 (+6 debug-only) | **0** | 36 |

PASS\* = usable with a visible flaw. Each run kept every earlier case id (1:1 comparison) and added cases where weaknesses
were expected; from run 4 on every timing case also ran with a release build. Run 6 has no failure; the FAIL\* cases are
terminals where no pixel protocol reaches the screen (plain xterm, forced half blocks, kitty in tmux without passthrough),
which now get a half-block Chromium page instead of no page.

## What was wrong (run 1) and what changed

| Run-1 defect | Cause | Fix |
|---|---|---|
| D1 relative image URLs never loaded (`src="/photo.png"`) | page loaded with `setDocumentContent` on `about:blank` | page navigates to its real URL, the Fetch layer serves the stored body; no network |
| D2 picture sized from `[render] cell_px`, not the real cell: squeezed kitty/iTerm2, oversized Sixel scrolled the whole screen on foot | config value trusted over measurement; measured once | measured cell (CSI 16t → 14t ÷ cells → TIOCGWINSZ) wins, re-measured on resize; a >15 % mismatch is shown; Sixel clamped to its rect; iTerm2 keeps aspect |
| D3 no Chromium picture without a detected pixel protocol (no-graphics terminals, every tmux case) | Chromium required kitty/Sixel/iTerm2 | half-block Chromium pages (`chromium_on_halfblocks`, default on); tmux outer-terminal detection |
| D4 kitty in tmux drawn at the screen's top-left over the UI | cursor-relative placement through passthrough | kitty Unicode placeholders under tmux; `allow-passthrough` probe and notice; footer names the protocol that draws |
| D5 any overlay turned the picture into dimmed striped half blocks | every placement hidden under any overlay | only what an overlay touches is hidden, dimmed evenly |
| D6 Sixel colour loss (216-colour cube): bands, dark greys → black, grey → navy | fixed palette, no dithering | adaptive ≤256-register median-cut palette + Floyd–Steinberg |
| D7 spinner replaced the picture on every resize | every resize a cache miss, old picture dropped | old picture stays at its own pixels, cropped, until the new one lands; same rect reuses the cache |
| D8 soft text (DPR 1, upscaling at 4K) | `deviceScaleFactor` fixed at 1 | DPR from the cell height (`[render.chromium] scale = auto|1|2|3`), PNG width = pane pixels |

Found and fixed in later runs: `scale = auto` cutting long pages (R2), squeeze/blur during resize for every protocol
(R6/R11, S3, S4, R4-1, R5-5), WezTerm under tmux given kitty placeholders it cannot draw (S1), Sixel never picked under
tmux (S5), slow debug slices that looked like dead scroll keys (S2), Sixel crossing the footer in tmux (R4-4),
an inherited `$TMUX` treated as tmux (R4-5), stale strips after font zoom (R4-6, R5-2), pink strip beside the old picture
(R4-2), first frame after PgDn blurred (R4-3), early PgDn dropped (R5-4), and wide pages cut silently (R5-1: now captured to
full width, a width-cut notice, and sideways panning with a footer position hint).

Code: 46 commits (one root cause each, with tests), 49 files in `crates/`, +9 754 / −455. Gate at 880b2fe0: fmt and clippy
(`render-chromium`) clean; `cargo test --workspace` 7 556 passed; core `render::` 206; `render_view` 126; 0 failed.

## Remaining (run 6)

- **R6-1** tab switch while a render is pending cancels it; it renders again on return (~1 s spinner). Deliberate (QA-543) — decision below.
- **R6-3** kitty at 4K after a window grow keeps the old picture until ~2.9 s: 300 ms refit delay + full Chromium re-capture; most of the time is kitty's own (software-GL) drawing.
- Debug builds only: kitty placeholders show a half-block stand-in for 0.25–0.7 s on grow/pan (R6-D2); xterm 4K shrink is empty for ~0.1 s (R6-D1). Release builds are clean.

## Limits of the terminals (not HEXE)

| Terminal | Limit |
|---|---|
| kitty | needs `set -g allow-passthrough on` inside tmux (else half blocks + footer reason); torn stripes in its own first frame after a large resize |
| xterm | Sixel only with `-ti vt340`; default `maxGraphicSize` 1000×1000 clips larger pictures; keeps Shift+wheel for itself; grows its window on font change |
| foot | none found in run 6 |
| WezTerm 20240203 | no kitty Unicode placeholders (HEXE uses iTerm2 through tmux); sends no horizontal-wheel reports; `auto` picks kitty graphics outside tmux |
| tmux 3.5a | kitty/iTerm2 need `allow-passthrough`; wheel needs `mouse on`; HEXE reads the outer terminal and passthrough state once at start (re-attach from another terminal or a changed option needs a restart) |
| no graphics | Chromium page as half blocks: layout and colour, body text not readable |

## Decisions for you

1. **Repository size.** `docs/renderer-audit/` is 853 MB (six runs of screenshots). Recommendation: merge only the
   reports, `before-after/`, `pipeline.md`, `AUDIT-BRIEF.md` and `tools/` into main, and keep the run screenshots out of
   main's history (archive them outside the repo or on a side branch). This needs a rewrite of the branch's docs commits.
2. **Tab switch during a render (R6-1).** Keep cancelling (QA-543, saves a Chromium run), or let a pending render finish in
   the background so the picture is ready on return.
3. **16 Mpx capture budget.** It is shared by width, height and DPR: at scale 2 a page reaches 8 192 CSS px down; a page
   3 000 px wide reaches 5 592 px (16 000 before the wide-page fix). Keep, raise the budget (memory/time), or let `auto`
   step down to DPR 1 for tall pages.
4. **Default chords** for the new `render.pan_left/right/start/end` actions (keymap has `[]`; Left/Right and Shift+Left/Right
   pan inside the Render view).
5. **`cell_px` inside tmux.** With kitty/iTerm2 in tmux a set `cell_px` still wins over tmux's own (guessed) answer; outside
   tmux the measured cell always wins. Keep, or let the measurement win everywhere.
6. **Settings rows** for the new config-only keys `[render.chromium] scale`, `[render] chromium_on_halfblocks`,
   `[render] kitty_placeholders`.

## Notes

- Run 4's harness at first pointed `TMUX` at your real tmux server; HEXE ran two read-only queries (`show-options`,
  `display-message`) there. Nothing was written. The tools now use their own sockets; R4-5 also made HEXE check that the
  server in `$TMUX` really has its terminal as a pane.
- Commit trailers say "Claude Opus 5.5" as briefed; some lanes ran on Fable 5.2 until its limit (resets 2026-12-05).
- Nothing pushed. Not merged to main.

# Renderer audit — brief for each run (run-N)

You audit how pages rendered by HEXE's **Chromium renderer** look inside the TUI, on real
terminal emulators, by **real pixel screenshots**. You do not fix code. You report.

Repo/worktree: `/home/user/HEXE/.claude/worktrees/renderer-audit` (branch `renderer-audit`).
Read `docs/renderer-audit/pipeline.md` first (the code map). Do **not** read the git log or
diffs of the renderer to learn what was changed: judge only what you see. Previous runs'
reports (`docs/renderer-audit/run-*/report.md`) may be read **after** you finished your own
judgement, only to fill the "vs previous run" column.

## Goal you judge against

Images produced by the Chromium renderer and shown inside the TUI are functional and readable:
text in a rendered page is legible, the aspect ratio is correct, and there is no blur, banding,
wrong scaling, clipping, stale leftovers or flicker after resize or tab switch.

## Hard rules

- **Never** use the user's real display. Every X/Wayland program runs on a private display you
  start: `Xvfb :9N -screen 0 <W>x<H>x24 -nolisten tcp` (N = a free number), or
  `WLR_BACKENDS=headless WLR_RENDERER=pixman cage -- foot …` with `WAYLAND_DISPLAY` set from cage.
  Always set `DISPLAY` / `WAYLAND_DISPLAY` explicitly for every command; unset the inherited
  `DISPLAY` (`env -u DISPLAY`) for cargo and anything else. `xdotool` only with your Xvfb display.
- No network except loopback. Serve test pages from a loopback HTTP server you start; get them
  into HEXE through HEXE's proxy (a `--temp` project with its own proxy port) or `--example`.
  Never contact a real host.
- Isolate HEXE: own `HOME`, `XDG_*` dirs, `--config-dir/--data-dir/--log-dir` under the run's
  scratch dir, `HEXE_KEYCHAIN=memory`.
- Stop every process you start **by PID** (never `pkill -f` a pattern that matches your shell).
- One cargo command at a time: `env -u DISPLAY CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0
  CARGO_PROFILE_DEV_DEBUG=0 cargo build -p hexe-tui --features render-chromium`. Binary:
  `target/debug/hexe`.
- If a tool is missing, stop and report what to install. Do not silently skip a case.
- **Look at every screenshot yourself** (open the PNG); a case passes only on what you saw.

## Tools

Write reusable scripts under `docs/renderer-audit/tools/` (create on run 1, reuse/extend later):
a page server, a per-terminal launcher (kitty, xterm `-ti vt340`, foot in cage, WezTerm, a
no-graphics terminal), a HEXE driver (start, send keys with xdotool to the Xvfb window or via tmux
`send-keys`, open the render view, scroll, resize the pane/window, switch tabs), and a capture +
compare step (window screenshot with `xwd -id`/`import -window` on Xvfb, `grim` on cage; crop the
render pane; compare with the Chromium ground truth with ImageMagick `compare -metric` (e.g.
SSIM/PSNR after scaling to the same size) and a text-legibility check (e.g. OCR is not available,
so judge legibility by eye and by edge sharpness/contrast numbers)).

Ground truth: for every content page render the same HTML with Chromium directly
(`chromium --headless=new --hide-scrollbars --force-color-profile=srgb --window-size=<W>,<H>
--screenshot=<file> <loopback url>`, or via CDP) at the **same CSS viewport width HEXE uses**
(cells × cell px) — once at DPR 1 and once at DPR 2 — and save it beside the terminal capture.

## Matrix (minimum)

Use a representative design, not the full product: every row must appear at least once, and every
**pair** of (terminal, other dimension) must appear at least once.

| Dimension | Values |
|---|---|
| Terminal / protocol | kitty (kitty graphics) · xterm `-ti vt340` (Sixel) · foot in cage (Sixel) · WezTerm (iTerm2) · a terminal with no graphics (e.g. xterm without `-ti vt340`, or `[render] protocol = "halfblocks"`) |
| tmux | without · with (`tmux -L <own socket>`; also with `allow-passthrough on` for kitty) |
| Font size | small (8 pt) · default (11–12 pt) · large (20 pt) |
| Window / screen | small (800×600) · 1080p (1920×1080) · 4K/HiDPI (3840×2160, large font) |
| Pane layout | default · render pane resized small · resized large · resized **while** the image is shown · tab switch away and back · an overlay/toast over the picture · scroll down/up |
| Content | text-heavy article · dense dashboard/table · login form · large image (served from history) · very long page (> 16 000 px) · dark page |
| Settings | `[render.chromium] viewport` 320 / auto / 2560 · `[render] cell_px` small (e.g. [6,12]) / auto / max ([64,64]) · `[render] protocol` forced per terminal · `image_backend` builtin (and ratatui-image only if the feature builds) · `[render.chromium] timeout_secs` 1 / 10 / 30 |

## Per case, save (under `docs/renderer-audit/run-N/`)

`<case-id>__terminal.png` (the real window), `<case-id>__pane.png` (crop of the render pane),
`<case-id>__truth-dpr1.png`, `<case-id>__truth-dpr2.png`, `<case-id>__notes.txt` (exact setup:
terminal, version, font, window, tmux, settings, keys sent, timings, metrics).
Case ids are descriptive, e.g. `kitty__1080p__font11__notmux__text__default`.

## Report: `docs/renderer-audit/run-N/report.md`

1. Environment (versions of each terminal, Chromium, HEXE commit).
2. Summary: cases run / passed / failed; ranked defect list.
3. Table: `case → pass/fail → defect (what you saw) → suspected root cause in the pipeline with
   file:line (use pipeline.md) → evidence files`.
4. Defects ranked by impact (how many cases, how bad for reading).
5. Cases you could not run and why (with what to install).
6. "vs previous run" column (fill only after your own judgement): fixed / same / regressed.
7. Limits of the terminal itself (e.g. Sixel palette in that terminal, no graphics in tmux
   without passthrough) — with evidence, separate from HEXE defects.

Reply ≤ 300 words: run number, counts, top defects with ids, regressions, path of the report.

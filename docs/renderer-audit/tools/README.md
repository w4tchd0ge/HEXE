# Renderer-audit tools

Scripts the renderer audit runs (`docs/renderer-audit/AUDIT-BRIEF.md`). Run 1 created them, and later runs reuse them.

| File | What it does |
|---|---|
| `make_pages.py` | Writes the test pages into `pages/` (text, table, login, image + `photo.png`, long 22 000 px, dark). Every page has a **120×120 CSS px magenta aspect marker** at top:8 / right:8. |
| `ralib.py` | Primitives: loopback page server, private Xvfb (`:90`+, behind a lock), headless sway/cage, xdotool, xwd/grim capture, stopping processes by PID (process group). The inherited `DISPLAY`/`WAYLAND_DISPLAY` is always removed. |
| `hexe_session.py` | One isolated HEXE (own `HOME`/`XDG_*`/`--config-dir/--data-dir/--log-dir`, `HEXE_KEYCHAIN=memory`, `--temp`, own proxy port) inside one terminal: kitty, `xterm -ti vt340` (Sixel), `xterm` plain (no graphics), WezTerm, or foot. Optional tmux (`-L` own socket, `plain` / `passthrough`). Handles keys, window resize and screenshots. |
| `ptyrelay.py` | Byte-transparent pty relay with a FIFO for key injection. Used for foot without tmux, because the headless Wayland setup has no input injection. It does no terminal emulation, unlike tmux. |
| `analyze.py` | Finds the marker, then the pane geometry (scale, aspect, viewport W in CSS px), the crop, the Chromium ground truth (DPR 1 and 2, `--window-size=W,visibleH`), and the metrics: SSIM/PSNR against the DPR-1 truth (pane resampled to CSS px) and against the "ideal" (DPR-2 truth downscaled to the pane's pixel size), edge-energy sharpness ratio, and colour count. |
| `matrix.py` | The pairwise case matrix. Writes JSON. |
| `audit.py` | Runs the cases: `audit.py run RUN_DIR MATRIX.json --jobs 3 [--only id,id]`. Writes `<id>__*.png`, `<id>__notes.txt`, `results.json`, `versions.json`. |
| `sheet.py` | Contact sheet per case (step shots + a 1:1 crop of the pane) for viewing; not evidence. Run 2. |
| `mosaic.py` | 2-up tiles of one step (`terminal`, `t0.3s`, …) of several cases, for viewing. Run 3. |
| `explore.py` | Manual helper: start one session, then drive it through `SCRATCH/cmd.fifo` (`key alt+r`, `curl text.html`, `shot name`, `resize w h`, `quit`). |

## How a case runs

1. Start the page server: `python3 -I -m http.server --bind 127.0.0.1`.
2. Start the display: Xvfb, or for foot a headless **sway** (`WLR_BACKENDS=headless WLR_RENDERER=pixman`). cage always gives a fixed 1280×720 output, so sway is used to set and change the output size. cage is still available with `"compositor": "cage"`.
3. Start the terminal, and in it HEXE (`sleep 1.5` first, so that the window has its final size).
4. `curl -x http://127.0.0.1:<proxy>` the page. For the image page, fetch `photo.png` first, because images in Chromium come from history only.
5. Keys: `down`×rows, `enter` (open the flow), `alt+r` (render.toggle). Then wait until the pane is stable twice in a row.
6. Run the layout action: `tab` focuses the Response pane; `ctrl+f11`/`shift+f11` shrink/grow it; window resize (xdotool, or `swaymsg output … mode`); `alt+.`/`alt+,` switch tabs; `ctrl+p` opens the palette overlay; `pgdn`/`pgup`/`end`/`home` scroll.
7. Capture, crop the pane, render the truth and compute the metrics. Keys: xdotool on X; `tmux send-keys` under tmux; the relay FIFO for foot.
8. `ctrl+q`, then stop every PID. Any stray process whose command line names the case's scratch dir is killed.

## Run-2 additions

- `matrix.py --run2` appends `ROWS2`: the newer settings (`scale`, `images`, `binary`, `chromium_on_halfblocks`, `cache_mb`, `enabled`, `cell_px` minimum) and the layouts `resize_grow`, `resize_burst`, `pane_live`, `tabswitch_scrolled`, `tabswitch_resize`, `tabswitch_rapid`, `font_zoom` (implemented in `audit.py`).
- `hexe_session.py` writes those keys only when a case sets them, so run-1 cases keep their exact config.
- `audit.py` makes `--scratch` absolute: WezTerm starts its shell in `$HOME`, so a relative scratch path made HEXE run with a default config.
- Do not delete step shots by comparing mtimes with a log file that is appended at the end of the run.

## Run-3 additions

- `matrix.py --run3` (implies `--run2`) appends `ROWS3`: kitty under tmux with passthrough on/off × auto/forced kitty × {text, long scroll, resize_live, tabswitch, overlay}; WezTerm under tmux passthrough; timed shrink/grow per pixel protocol; `scale` on every terminal; `kitty_placeholders` true/false; `chromium_on_halfblocks` true/false; remaining keys at min/default/max; very long pages at viewport auto/2560/scale 2.
- `audit.py` layouts `shrink_timed` (window to 70 %) and `grow_timed` (from 70 % to 100 %): shots `__t0.1s`, `__t0.3s`, `__t1s` after the resize; the real shot times go to the notes (`shot_times_s`).
- `hexe_session.py` writes `[render] kitty_placeholders` when a case sets it.
- `sheet.py` shows the timed shots; `mosaic.py RUN_DIR OUT.png STEP ID...` tiles one step of several cases 2-up for viewing (not evidence).

## Run-4 additions

- `matrix.py OUT --run4 --rimage BIN --release BIN`: run 3's 160 cases (same ids), `ROWS4` (tmux × every outer terminal under `auto`, Sixel long pages in tmux, 4K shrink/grow, `scroll_timed` at viewport 2560 / scale 2, `tmuxenv`), then a `__rel` copy of every timing-sensitive case that runs the release binary.
- `audit.py` layout `scroll_timed`: PgDn, PgDn, End, Home, wheel down x5, wheel up x5; per step the first changed and the settled frame (`__s<i>-<step>-first.png`, `__s<i>-<step>.png`) and `scroll_timings` in the notes. `shrink_timed`/`grow_timed` also record `settle_poll` (polling after the 1 s shot until stable).
- `ralib.xwd_image`: parses xwd output directly (0.09 s per 4K frame); `xshot` uses it.
- `hexe_session.py`: tmux socket names are unique per session (`--jobs N` is safe with tmux cases); `fake_tmux_env` sets `TMUX` (to a socket path that does **not** exist), `TMUX_PANE`, `TERM_PROGRAM=tmux` for the terminal without running tmux. Never point `TMUX` at `/tmp/tmux-<uid>/default`: HEXE queries the server it names.
- `shrink_run.py RUN_DIR`: step shots (and `__rel` truth/terminal) to 256-colour PNG at full resolution, to keep a run under ~200 MB.

## Skipping onboarding

`config.toml` per case: `[startup] mode = "temporary"`, `walkthrough_seen = true`, `terminal_seen = true`; `[tutorial] mode = "off"`; `[ui] shell = "lens"`; and `--temp`, which skips the walkthrough by itself. No onboarding card appears.

## Environment notes

- kitty under Xvfb needs `LIBGL_ALWAYS_SOFTWARE=1`.
- xterm Sixel runs with `-ti vt340`, `numColorRegisters: 1024` and `maxGraphicSize: 4096x4096`. Without the last one, xterm clips at 1000×1000.
- Under tmux with `protocol = "auto"`, HEXE asks the outer terminal through passthrough (fix D4): kitty is detected in kitty with `allow-passthrough on`; with it off, half blocks and a one-time toast.
- `RA_HEXE=<binary>` picks the HEXE binary. A case with `image_backend = "ratatui-image"` uses its own `hexe_bin`: a build with `--features render-chromium,render-ratatui-image`.
- Scratch goes to `<repo>/.ra-scratch/` (not committed).

## Run-5 additions

- `make_pages.py`: `transparent.html` (no background, rgba panels/text) and `wide.html` (2400 px banner, nowrap line, 30-column table). The older pages are unchanged.
- `matrix.py OUT --run5 --rimage BIN --release BIN`: run 4's 295 cases (same ids), `ROWS5` (60), and `__rel` copies of the new timing cases.
- `audit.py` layouts: `font_zoom` for xterm (`shift+KP_Add`, window put back) and foot (sway output scale 2), `font_zoom_inout` (all four), `resize_rapid5`, `tabswitch_pending`, `scroll_pending`, `overlay_resize`, `pane_min`, `pane_max`, `wheel_fast`, `toggle_rapid`, `hscroll`; helpers `zoom()` and `timed()`.
- `hexe_session.py`: `fake_tmux_env = "dead"` points `TMUX` at a bound-and-closed unix socket in a short temp dir (removed on stop).
- `sheet.py` / `shrink_run.py` know the new step names. Run 5 also palette-converted all truth images and the `__rel` panes to stay under 200 MB.
- HEXE refuses windows smaller than 60x16 cells, so a 20-column pane cannot be made; `narrow` (560x900) gives the 60-column stacked layout.

## Run-6 additions

- `make_pages.py`: `wide3k.html`, `wide20k.html` (laid-out width 3000 / 20 000 px) and `widelong.html` (3000 x 20 000 px), with `x=` labels every 250 px, `LEFT EDGE` / `RIGHT EDGE ▶|` and `y=… x=…` rows, so a pan position can be read off the picture. The aspect marker sits outside the page box (viewport-relative). Older pages unchanged.
- `matrix.py OUT --run6 --rimage BIN --release BIN --reps IDS.txt`: run 5's cases (same ids), run 5's repeat ids, `ROWS6` (pan, pan_scroll, pan_resize, pan_pending, font zoom on a wide page, keys before the first picture) and their `__rel` copies.
- `audit.py` layouts `pan`, `pan_scroll`, `pan_resize`, `pan_pending`; helpers `hwheel()` (X buttons 6/7 and Shift+wheel; SGR 66/67/68/69 through the foot relay) and `timed_steps()` (first changed + settled frame per step: `__p<i>-<step>-first.png`, `__p<i>-<step>.png`, `pan_timings` in the notes). Under tmux keys only (no `mouse on`). Wide pages also get `__truth-full.png`.
- New: `panstrip.py` (pane of every pan step), `timedstrip.py` (timed shots of several cases), `compact.py` (contact sheet, from run 5's scratch), `timings.py` (debug vs release timings), `mouseprobe.py` (raw mouse reports of WezTerm / xterm), `beforeafter.py` (run-1 | run-N | truth sets), `dedupe_run.py` (drops exact duplicate frames and `__rel` truths).
- `shrink_run.py --all`: also truth images, `__rel` panes and every `__terminal.png`.

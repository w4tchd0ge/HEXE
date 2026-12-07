# Renderer audit, run 3 (2026-11-30)

Scope: pages drawn by HEXE's Chromium renderer inside the TUI, captured as real pixel screenshots from real terminals on private displays (Xvfb `:90`+, headless sway for foot). Tools: `docs/renderer-audit/tools/` (run 3 added `matrix.py --run3` (ROWS3), the `shrink_timed` / `grow_timed` layouts in `audit.py`, `kitty_placeholders` in `hexe_session.py`, timed steps in `sheet.py`, and `mosaic.py` for viewing). `make_table.py` and `finalize.py` here rebuild §3 from `verdicts.txt`.

## 1. Environment

| Item | Version / setup |
|---|---|
| HEXE | branch `renderer-audit` at `f0eb5e4a`. `target/debug/hexe` rebuilt with `cargo build -p hexe-tui --features render-chromium` (cargo: up to date for this HEAD). ratatui-image cases: second build from the same HEAD, `--features render-chromium,render-ratatui-image`, `CARGO_TARGET_DIR=.ra-scratch/target-rimage` (recompiled, 04:49). No older binary used. |
| Chromium | 156.0.8078.79 (Debian 13): HEXE's renderer and the ground truth (DPR 1 and 2) |
| kitty | 0.41.1 on Xvfb, `LIBGL_ALWAYS_SOFTWARE=1`, `--config NONE`, DejaVu Sans Mono |
| xterm | XTerm(398) `-ti vt340`, `numColorRegisters 1024`, `maxGraphicSize 4096x4096` (Sixel); plain xterm = no-graphics terminal |
| foot | 1.21.0 in headless sway (pixman); keys through `tools/ptyrelay.py` |
| WezTerm | 20240203-110809-5046fc22, `front_end = Software` |
| tmux | 3.5a, own `-L` socket; `plain` (allow-passthrough off) and `passthrough` (`allow-passthrough on`) |
| Displays / fonts | 800x600, 1920x1080, 3840x2160 at 96 dpi; 8 / 11 / 20 pt |
| Isolation | own `HOME`/`XDG_*`, `--config-dir/--data-dir/--log-dir`, `HEXE_KEYCHAIN=memory`, `--temp`, own proxy port; pages from a loopback `http.server` through HEXE's proxy |

Driving is as in runs 1-2: curl the page (and `photo.png` first), `down`, `Enter`, `Alt+R`, then the layout action; the 120x120 CSS px magenta marker gives scale, aspect, viewport and the pane crop. **Every verdict is from looking at the screenshots** (step shots, final window, 1:1 pane crop; contact sheets and mosaics were built in `.ra-scratch` for viewing only). Verdicts were written before run 2's report was opened; run 2's ids were taken from the case column of its §3 only.

**New in run 3** (68 cases on top of run 2's 92 ids):
- **kitty under tmux**, `allow-passthrough` on and off, `protocol` auto and forced kitty, × {placement (text), scroll (long page), window resize while shown, tab switch, palette overlay} = 20 cases; **WezTerm under tmux passthrough** (auto; iTerm2 placement/scroll/resize) = 4.
- **Timed shrink / grow while shown** per pixel protocol (kitty, kitty in tmux, kitty with placeholders, xterm Sixel, foot Sixel, WezTerm iTerm2): window to 70 % and from 70 % to 100 %, shots at 0.1 / 0.3 / 1.0 s after the resize (each shot within +0.05-0.2 s of its target, `shot_times_s` in the notes) = 12.
- **Settings**: `scale` auto/1/2/3 on xterm, WezTerm, foot and kitty 1080p; `kitty_placeholders` true (text, long scroll, tab switch, overlay, 4K, on Sixel) and false; `chromium_on_halfblocks` true/false on kitty+halfblocks and plain xterm; `cache_mb` 128 and 1 (Sixel); `timeout_secs` 10; `viewport` auto; `cell_px` max on 1080p; `enabled` true; `images` history-only; `allow_tmux_passthrough` with builtin; forced Sixel in tmux without passthrough. With run 2's ids every `[render]` / `[render.chromium]` key in docs/CONFIG.md is at min, default and max at least once.
- **Very long page** (22 051 CSS px) at viewport auto, 2560 and scale 2 (kitty) and 2560 (Sixel).

## 2. Summary

**160 cases (92 run-2 ids 1:1 + 68 new): 108 PASS, 19 PASS\* (usable, visible flaw), 11 FAIL, 22 FAIL\* (half-block page: the documented fallback, or tmux without passthrough, a tmux limit; layout reads, body text does not).** All ran; 3 needed a rerun for terminal/harness flakes (S11).

Outside tmux the renderer is very good on every pixel protocol: crisp, exact aspect, the measured cell wins over a wrong `cell_px` (with a toast), images load from history (root-relative ones too), `scale = auto` sizes page text like terminal text, tab switches and resize bursts leave nothing stale, and a resize now keeps the old picture **cropped, not squeezed** on kitty (and on Sixel/iTerm2 when growing). Under tmux, kitty is found through passthrough and drawn with Unicode placeholders that tmux moves, clips and scrolls correctly; with passthrough off the footer says `tmux passthrough off`. What remains:

| Rank | Id | Defect | Cases | Impact |
|---|---|---|---|---|
| 1 | **S1** | **WezTerm inside tmux, `protocol = auto`: HEXE picks kitty placeholders, which WezTerm 20240203 does not support** → the picture is drawn at the window's top-left **over the Request pane and rail**, the render pane is a grid of placeholder glyphs | 1 FAIL | Misplaced picture over UI; pane unreadable |
| 2 | **S2** | **A page shrunk into the pane (fixed `viewport` wider than the pane) does not scroll**: PgDn x3 and End leave the top slice (only ~2 900 of 6 553 captured CSS px are ever visible). Already in run 2's evidence (scrolled-pane == pane), unreported; scrolling worked in run 1 | 3 FAIL | Most of the page unreachable |
| 3 | **S3** | **kitty placeholders (tmux, or `kitty_placeholders = true`) while the window shrinks: the old picture is squeezed into the smaller placeholder box** (marker 120 → ~88 px, text condensed) with stray half-block cells beside it, ~0.3 s | 2 FAIL | Distortion on every shrink in tmux |
| 4 | **S4** (R6/R11) | **Sixel and iTerm2 on shrink: a blurred half-block frame replaces the picture for 0.1-0.4 s** (window/pane shrink, return after a resize, WezTerm font zoom). Growing keeps the old picture; kitty keeps it both ways | 3 FAIL, 6 PASS\* | Blink; text unreadable meanwhile |
| 5 | **S5** (R4 rest) | **`protocol = auto` inside tmux never picks Sixel** on a Sixel terminal (xterm vt340, foot), though forced `sixel` works through tmux 3.5a without passthrough. tmux answers DA1 `ESC[?1;2;4c` (measured in xterm vt340 **and** in plain xterm), which HEXE rejects as VT100 class; the outer terminal is not asked | 2 FAIL | Half blocks where Sixel works |
| 6 | S6 | Growing the window: the old narrower picture stays, blank strip on the right, for >1 s until the re-render | 6 PASS\* | Cosmetic |
| 7 | S7 | `Page cut at …` mixes units: at scale 2 `16384 px of 44102 px` (device px); at scale 1 CSS px | 1 PASS\* | Misleading numbers |
| 8 | S8 | Footer chip `tmux passthrough off` cut off in narrow footers (after a shrink, at 800x600) | 1 PASS\* (+3 seen) | Explanation lost |
| 9 | S9 (R9) | `scale = 3` on 9x18 cells hits the 320 CSS px minimum, shown at x0.91 (slightly soft) | 1 PASS\* | Minor |
| 10 | S10 | `chromium_on_halfblocks = false` under `auto`: HTML text without the "Chromium unavailable (no terminal graphics)" row that CONFIG.md's `[render.chromium]` prose promises (its key table promises it only for a pinned renderer) | 1 PASS\* | Doc inconsistency |
| 11 | S11 (R10) | kitty window entirely black on a first run (`kphoff` before the render; `cache1024` right after `alt+.`; no panic in HEXE's log) and one WezTerm window that never appeared; all clean on rerun | 3 (rerun PASS) | Unknown; likely kitty software GL under load |
| 12 | R3 | An overlay (palette) replaces kitty/Sixel/iTerm2 pictures by a dimmed half-block copy around it; restored 0.3 s after closing. Placeholder pictures are clipped instead (crisp, undimmed) | 4 PASS\* | Blurry while an overlay is open |
| 13 | R7 | half-block quantiser bands the photo's sky | 1 FAIL\* | Cosmetic |

Also seen, no case failed for it: the 0.1 s shot after a kitty window shrink shows kitty's own torn resize frame (terminal).

**Regressions vs run 2:** one minor: `wezterm__1080p__font11__notmux__text__font_zoom__fiterm2` now shows a 0.4 s blurred half-block frame during the zoom (S4); run 2 saw none. S2 regressed vs run 1 (present but missed in run 2). No run-2 PASS became FAIL.

### Requested checks, in short

- **kitty + tmux, passthrough on** (auto and forced kitty): placed inside the pane via placeholders, crisp (SSIM 1.0 vs DPR 1); scroll and End work; window resize settles at the new width (transient squeeze on shrink, S3); tab switch clean at 0.3 s; the palette clips the picture (crisp, not dimmed; better than R3 outside tmux). Footer: `builtin · kitty placeholders`.
- **kitty + tmux, passthrough off** (auto and forced kitty): half blocks, never a misplaced or garbage picture; footer `builtin · halfblocks · tmux passthrough off` (log `passthrough_off=true`); no toast was visible in the shots (taken ≥ 2 s after start). Truncated in narrow footers (S8).
- **WezTerm + tmux passthrough**: forced iTerm2 works (placement, scroll, resize, overlay); auto breaks (S1).
- **Shrink/grow at 0.1/0.3/1 s**: kitty direct: 0.3 s old picture cropped (good), 1 s new render. kitty placeholders: 0.3 s squeezed (S3). Sixel (xterm, foot) and iTerm2: 0.1-0.3 s blurred half blocks (S4), 1 s old cropped or new. Grow: every protocol keeps the old picture with a blank strip until >1 s (S6). No stale pixels outside the pane in any shot.
- **Long page**: viewport auto: captured to 16 000 CSS px of 22 051 with `Page cut at 16000 px of 22051 px`, scroll/End reach it. viewport 2560: 6 553 CSS px (16 Mpx / 2560) with notice, but not scrollable (S2). scale 2: 8 192 CSS px, notice in device px (S7).

## 3. Cases

Columns: verdict, what I saw, run-3 defect id (§4), comparison with run 2 (§6), metrics `aspect · SSIM vs DPR-1 truth · SSIM vs ideal (DPR-2 truth at pane size) · sharpness ratio`. Evidence per case: `<case>__terminal.png`, `__pane.png`, `__truth-dpr1.png`, `__truth-dpr2.png`, `__compare.png`, `__notes.txt` (setup, keys, timings, HEXE log lines) and step shots (`__before`, `__during`, `__t0.1s`, `__t0.3s`, `__t1s`, `__away`, `__back-0.3s`, `__overlay`, `__closed-0.3s`, `__scrolled(-pane)`, `__end(-pane)`). Verdicts with the same columns: `verdicts.txt`.

| # | case | verdict | what I saw | defect | vs run-2 | aspect · SSIM(DPR1) · SSIM(ideal) · sharpness |
|---|---|---|---|---|---|---|
| 1 | `kitty__1080p__font11__notmux__text__default__default` | **PASS** | crisp, 1:1, SSIM 1.0 vs DPR1 | - | same | 1.0 · 1.0 · 0.851935 · 1.025 |
| 2 | `kitty__small__font8__notmux__table__pane_small__vp320` | **PASS** | 320 CSS page in small pane, sharp, matches truth layout | - | same picture (run 2 noted +1.7 % width; judged acceptable here) | 1.0 · 0.542974 · 0.47539 · 0.897 |
| 3 | `kitty__1080p__font20__tmux-passthrough__login__resize_live__fkitty` | **PASS** | placeholders in pane; at 0.4 s old picture still shown (cropped at new pane edge), settles to a 672 px re-render at scale 2; matches truth | - | fixed R1 (picture stays in the pane after the resize) | 1.0 · 0.96315 · 0.984534 · 0.997 |
| 4 | `kitty__1080p__font8__notmux__image__tabswitch__cellsmall` | **PASS** | history image loads; tab switch back clean at 0.3 s | - | same | 0.9917 · 0.98288 · 0.969512 · 0.971 |
| 5 | `kitty__4k__font20__notmux__long__scroll__vp2560` | **FAIL** | PgDn x3 and End do not move the picture (scrolled/end identical to top) although the 2560x6553 picture is taller than the pane; "Page cut at 6553 px of 22051 px" notice shown | S2 | R2 fixed (cut now 6553 px); S2 scroll dead was already in run-2's evidence (scrolled-pane == pane) but unreported; worked in run 1 | 1.0 · 0.973587 · 0.970053 · 0.925 |
| 6 | `kitty__small__font11__notmux__dark__overlay__cellmax` | **PASS\*** | toast "cell_px 64x64 ignored · terminal says 9x18"; palette hides picture, picture back at 0.3 s; under the palette the picture is replaced by a dimmed half-block copy (blurry), restored at 0.3 s | R3 | same | 1.0 · 1.0 · 0.946077 · 0.951 |
| 7 | `kitty__small__font8__tmux-passthrough__text__default__default` | **PASS** | kitty placeholders under tmux, inside the pane, sharp | - | fixed R4 (kitty found through passthrough) | 1.0 · 1.0 · 0.887646 · 0.999 |
| 8 | `kitty__1080p__font11__tmux-plain__table__scroll__fkitty-to30` | FAIL\* (by design) | passthrough off: half blocks, footer "builtin · halfblocks · tmux passthrough off" explains; page fits pane so no scroll | - | fixed R5 (footer chip 'tmux passthrough off'); half blocks remain (tmux limit) | 1.0 · 0.31313 · 0.328246 · 0.158 |
| 9 | `kitty__4k__font20__notmux__text__pane_large__to1` | **PASS** | scale 2, sharp; pane grow re-renders cleanly | - | same | 1.0 · 0.961149 · 0.907068 · 1.0 |
| 10 | `kitty__1080p__font11__notmux__text__default__fhalf` | FAIL\* (by design) | half blocks as configured (low-res by design) | - | same | 1.0 · 0.646305 · 0.650797 · 0.15 |
| 11 | `xterm__1080p__font11__notmux__text__default__default` | **PASS** | Sixel sharp, readable | - | same | 1.0 · 0.999974 · 0.851825 · 1.026 |
| 12 | `xterm__small__font11__notmux__image__pane_large__vp2560` | **PASS** | vp2560 picture shrunk into a ~420 px pane (tiny text by setting); image from history | - | same (tiny text is the setting) | 0.9231 · 0.93945 · 0.896639 · 0.972 |
| 13 | `xterm__1080p__font11__tmux-plain__table__resize_live__fsixel` | **PASS\*** | final sharp; 0.4 s after the window resize a half-block stand-in (blocky) shows in the pane; faint dither specks in the grey ramp (Sixel palette) | S4 | same | 1.0 · 0.996732 · 0.793821 · 1.088 |
| 14 | `xterm__1080p__font8__notmux__dark__scroll__cellsmall` | **PASS** | dark page fits the pane (no scroll possible); sharp | - | same | 0.9917 · 0.945123 · 0.930744 · 0.951 |
| 15 | `xterm__4k__font20__notmux__login__tabswitch__cellmax` | **PASS** | measured cell wins over cell_px 64x64; clean tab switch | - | same | 1.0 · 0.991399 · 0.994372 · 0.992 |
| 16 | `xterm__small__font8__notmux__long__scroll__vp320` | **PASS** | scroll moves; End reaches the 16000 px cut, notice "Page cut at 16000 px of 22051 px" | - | same | 1.0 · 0.987509 · 0.95357 · 0.917 |
| 17 | `xterm__1080p__font20__notmux__table__overlay__to30` | **PASS\*** | palette over a dimmed stand-in; picture restored at 0.3 s; under the palette the picture is replaced by a dimmed half-block copy (blurry), restored at 0.3 s | R3 | same | 1.0 · 0.933316 · 0.778836 · 0.968 |
| 18 | `xterm__small__font11__tmux-plain__text__tabswitch__default` | **FAIL** | auto under tmux: half blocks although tmux passes Sixel (tmux DA1 ?1;2;4c rejected as VT100 class); footer too narrow to show the passthrough-off chip | S5 | same (R4 remainder for Sixel = S5) | 1.0 · 0.602915 · 0.601683 · 0.39 |
| 19 | `foot__1080p__font11__notmux__text__default__default` | **PASS** | Sixel sharp | - | same | 1.0 · 0.999973 · 0.851868 · 1.026 |
| 20 | `foot__small__font8__notmux__login__overlay__cellmax` | **PASS\*** | toast cell_px ignored; palette dims picture; restored at 0.3 s; under the palette the picture is replaced by a dimmed half-block copy (blurry), restored at 0.3 s | R3 | same | 1.0 · 0.999613 · 0.985556 · 1.036 |
| 21 | `foot__4k__font20__notmux__image__scroll__vp2560` | **PASS** | image page fits pane (no scroll); vp2560 shrunk | - | fixed R2 | 0.988 · 0.960386 · 0.955689 · 0.985 |
| 22 | `foot__1080p__font11__tmux-plain__dark__tabswitch__fsixel` | **PASS** | forced Sixel through tmux works; clean tab switch | - | same | 0.9917 · 0.865615 · 0.867921 · 0.961 |
| 23 | `foot__1080p__font20__notmux__long__pane_large__vp320` | **PASS** | 320 px picture at 1:1, cut notice | - | same | 1.0 · 0.999998 · 0.96944 · 0.941 |
| 24 | `foot__small__font11__notmux__table__resize_live__to1` | **PASS** | re-render at new width, at 0.4 s old picture cropped (not squeezed) | - | same | 1.0 · 0.898309 · 0.867531 · 0.992 |
| 25 | `foot__1080p__font11__notmux__image__resize_live__to30` | **PASS** | as above | - | fixed R6 here (old picture cropped at 0.4 s) | 1.0 · 0.996978 · 0.986449 · 0.962 |
| 26 | `foot__4k__font20__notmux__table__default__cellsmall` | **PASS** | measured cell wins, sharp | - | same | 0.9959 · 0.968594 · 0.976646 · 0.923 |
| 27 | `foot__small__font8__tmux-plain__long__scroll__default` | **FAIL** | auto under tmux on a Sixel terminal: half blocks (tmux DA1 class 1 rejected); scroll works, cut notice shown | S5 | same (R4 remainder for Sixel = S5) | 1.027 · 0.82328 · 0.822713 · 0.295 |
| 28 | `wezterm__1080p__font11__notmux__text__default__fiterm2` | **PASS** | iTerm2 sharp | - | same | 1.0 · 1.0 · 0.851935 · 1.025 |
| 29 | `wezterm__small__font8__notmux__dark__pane_large__fiterm2-vp320` | **PASS** |  | - | same | 1.0 · 0.951891 · 0.930197 · 0.937 |
| 30 | `wezterm__4k__font20__notmux__table__scroll__fiterm2-cellsmall` | **PASS** | page fits pane at 4k | - | same | 0.9959 · 0.96926 · 0.979074 · 0.921 |
| 31 | `wezterm__1080p__font11__tmux-passthrough__image__overlay__fiterm2` | **PASS\*** | iTerm2 through passthrough, inside pane; overlay dims; under the palette the picture is replaced by a dimmed half-block copy (blurry), restored at 0.3 s | R3 | same | 0.9917 · 0.950937 · 0.957533 · 0.928 |
| 32 | `wezterm__1080p__font20__notmux__login__tabswitch__fiterm2-vp2560` | **PASS** | vp2560 shrunk (tiny by setting), clean switch | - | fixed R2 | 0.9167 · 0.989353 · 0.998332 · 0.907 |
| 33 | `wezterm__small__font11__notmux__long__scroll__fiterm2-to30` | **PASS** | scroll + cut notice | - | same | 1.0 · 1.0 · 0.944361 · 0.938 |
| 34 | `wezterm__1080p__font8__notmux__table__resize_live__fiterm2-cellmax` | **PASS\*** | final sharp; at 0.4 s blocky half-block stand-in | S4 | same | 1.0 · 1.0 · 0.785767 · 1.088 |
| 35 | `wezterm__4k__font20__notmux__text__pane_small__fiterm2-to1` | **PASS** | scale 2 sharp | - | same | 1.0 · 0.954006 · 0.893947 · 1.0 |
| 36 | `wezterm__small__font8__tmux-plain__login__default__default` | FAIL\* (by design) | passthrough off: half blocks (iTerm2 needs passthrough: terminal/tmux limit); chip truncated in narrow footer | - | R4 now explained: passthrough off, chip (truncated, S8) | 1.009 · 0.735607 · 0.728782 · 0.42 |
| 37 | `wezterm__1080p__font11__notmux__imageabs__default__fiterm2` | **PASS** |  | - | same | 0.9917 · 0.950726 · 0.957074 · 0.928 |
| 38 | `nogfx__1080p__font11__notmux__text__default__default` | FAIL\* (by design) | half-block Chromium (by design) | - | same | 1.0 · 0.613023 · 0.613901 · 0.292 |
| 39 | `nogfx__1080p__font11__notmux__table__default__chromium` | FAIL\* (by design) | half-block Chromium | - | same | 1.0 · 0.316065 · 0.330165 · 0.162 |
| 40 | `nogfx__4k__font20__notmux__login__overlay__default` | FAIL\* (by design) | half blocks; overlay dims | - | same | 1.0 · 0.932746 · 0.951175 · 0.428 |
| 41 | `kitty__1080p__font11__notmux__imageabs__default__default` | **PASS** |  | - | same | 0.9917 · 0.950726 · 0.957076 · 0.928 |
| 42 | `kitty__1080p__font11__notmux__imageabs__default__imgnone` | **PASS** | image refused, alt text shown, 1 request blocked | - | same | 0.9917 · 0.798905 · 0.79931 · 0.522 |
| 43 | `kitty__1080p__font11__notmux__imageabs__default__imglive` | **PASS** | global history+live = history-only (as documented) | - | same | 0.9917 · 0.950726 · 0.957076 · 0.928 |
| 44 | `kitty__4k__font20__notmux__text__default__sc1` | **PASS** | scale 1 crisp but small | - | same | 1.0 · 0.919297 · 0.973845 · 0.981 |
| 45 | `kitty__4k__font20__notmux__text__default__sc2` | **PASS** |  | - | same | 1.0 · 0.955417 · 0.893683 · 1.0 |
| 46 | `kitty__4k__font20__notmux__text__default__sc3` | **PASS** | scale 3 huge text, sharp | - | same | 1.0 · 0.954001 · 0.893118 · 0.956 |
| 47 | `kitty__4k__font20__notmux__text__default__scauto` | **PASS** | auto=2 | - | same | 1.0 · 0.955417 · 0.893683 · 1.0 |
| 48 | `kitty__1080p__font11__notmux__text__default__sc3` | **PASS\*** | pane 873 px / 3 < 320 -> 960 px picture shrunk ~0.91 into the pane (mild softening) | S9 | same | 1.0 · 0.973167 · 0.96253 · 0.897 |
| 49 | `kitty__1080p__font11__notmux__text__default__cellmin` | **PASS** | cell_px [1,1] ignored, measured wins | - | same | 1.0 · 1.0 · 0.851935 · 1.025 |
| 50 | `kitty__1080p__font11__notmux__text__default__binpath` | **PASS** |  | - | same | 1.0 · 1.0 · 0.851935 · 1.025 |
| 51 | `kitty__1080p__font11__notmux__text__default__binbad` | **PASS** | warning row "Chromium unavailable (/nonexistent/chromium not found) · showing HTML text" | - | same | - |
| 52 | `kitty__1080p__font11__notmux__text__default__disabled` | **PASS** | raw only, no chips | - | same | - |
| 53 | `kitty__1080p__font11__notmux__text__resize_grow__default` | **PASS** | at 0.4 s old narrow picture, blank right; settles sharp | - | same | 1.0 · 1.0 · 0.851935 · 1.025 |
| 54 | `kitty__1080p__font11__notmux__dark__resize_burst__default` | **PASS** | identical after burst | - | same | 0.9917 · 0.866628 · 0.868827 · 0.966 |
| 55 | `kitty__1080p__font11__notmux__text__font_zoom__default` | **PASS** | re-measured cell, re-render at 952 px, sharp | - | same | 1.0 · 1.0 · 0.875504 · 1.024 |
| 56 | `kitty__1080p__font11__notmux__long__tabswitch_scrolled__default` | **PASS** | scroll position kept, back at 0.3 s | - | same | - |
| 57 | `kitty__1080p__font11__notmux__table__pane_live__default` | **PASS** |  | - | same | 1.0 · 0.638987 · 0.663829 · 0.931 |
| 58 | `xterm__1080p__font20__notmux__text__default__sc2` | **PASS** | scale 2 sharp | - | same | 1.0 · 0.94783 · 0.916974 · 0.961 |
| 59 | `xterm__1080p__font11__notmux__imageabs__default__default` | **PASS** |  | - | same | 0.9917 · 0.947039 · 0.952942 · 0.937 |
| 60 | `xterm__1080p__font11__notmux__text__default__cellmin` | **PASS** |  | - | same | 1.0 · 0.999974 · 0.851825 · 1.026 |
| 61 | `xterm__1080p__font11__notmux__text__resize_live__default` | **PASS\*** | final sharp 603 px; at 0.4 s blurry half-block stand-in fills the pane | S4 | same | 1.0 · 0.999969 · 0.886858 · 1.014 |
| 62 | `xterm__1080p__font11__notmux__dark__resize_burst__default` | **PASS** |  | - | same | 0.9917 · 0.865879 · 0.868059 · 0.962 |
| 63 | `xterm__1080p__font11__notmux__table__tabswitch_resize__default` | **PASS\*** | final sharp; back at 0.3 s = half-block stand-in (blurry) | S4 | same | 1.0 · 0.998579 · 0.797686 · 1.086 |
| 64 | `xterm__1080p__font11__notmux__text__tabswitch_rapid__default` | **PASS** | sharp at 0.3 s | - | same | 1.0 · 0.999974 · 0.851825 · 1.026 |
| 65 | `xterm__1080p__font11__notmux__table__pane_live__default` | **PASS\*** | at 0.2 s half-block stand-in; final sharp | S4 | same | 1.0 · 0.636547 · 0.66159 · 0.93 |
| 66 | `foot__1080p__font20__notmux__text__default__sc2` | **PASS** |  | - | same | 1.0 · 0.95755 · 0.929348 · 1.007 |
| 67 | `foot__1080p__font11__notmux__imageabs__default__imgnone` | **PASS** |  | - | same | 0.9917 · 0.798893 · 0.799299 · 0.523 |
| 68 | `foot__1080p__font11__notmux__text__resize_grow__default` | **PASS** | at 0.4 s old picture, narrow; final sharp | - | same | 1.0 · 0.999973 · 0.851868 · 1.026 |
| 69 | `foot__1080p__font11__notmux__dark__resize_burst__default` | **PASS** |  | - | same | 0.9917 · 0.865615 · 0.867921 · 0.961 |
| 70 | `foot__1080p__font11__tmux-passthrough__text__default__fsixel` | **PASS** |  | - | same | 1.0 · 0.999973 · 0.851868 · 1.026 |
| 71 | `foot__1080p__font11__notmux__table__tabswitch__default` | **PASS** |  | - | same | 1.0 · 0.642831 · 0.668803 · 0.93 |
| 72 | `wezterm__4k__font20__notmux__text__default__fiterm2-sc3` | **PASS** |  | - | same | 1.0 · 0.954001 · 0.893118 · 0.956 |
| 73 | `wezterm__1080p__font11__notmux__text__default__default` | **PASS** | auto picks kitty graphics in WezTerm; sharp | - | same | 1.0 · 1.0 · 0.851935 · 1.025 |
| 74 | `wezterm__1080p__font11__notmux__text__resize_live__fiterm2` | **PASS** | at 0.4 s old picture cropped; final sharp | - | fixed R11 (cropped, not squeezed) | 1.0 · 1.0 · 0.886981 · 1.014 |
| 75 | `wezterm__1080p__font11__notmux__text__font_zoom__fiterm2` | **PASS\*** | at 0.4 s blurry half-block stand-in; final re-measured, sharp | S4 | REGRESSED (minor): 0.4 s blurry half-block frame during the zoom (S4); run 2 saw none | 1.0 · 1.0 · 0.861833 · 1.024 |
| 76 | `wezterm__1080p__font11__notmux__long__tabswitch_scrolled__fiterm2` | **PASS** |  | - | same | - |
| 77 | `wezterm__1080p__font11__notmux__table__tabswitch_resize__fiterm2-cache1` | **PASS** | back 0.3 s old picture cropped | - | fixed R11 | 1.0 · 1.0 · 0.798686 · 1.089 |
| 78 | `nogfx__1080p__font11__notmux__text__resize_live__default` | FAIL\* (by design) | half blocks, re-laid out | - | same | 1.0 · 0.602761 · 0.603302 · 0.307 |
| 79 | `nogfx__1080p__font11__tmux-plain__dark__tabswitch__fhalf` | FAIL\* (by design) | half blocks by setting | - | same | 1.0 · 0.708337 · 0.710148 · 0.774 |
| 80 | `nogfx__1080p__font11__notmux__text__default__fhalf-sc2` | FAIL\* (by design) | half blocks; scale 2 makes half-block text larger (still not readable body text, by design) | - | same | 1.0 · 0.552782 · 0.650248 · 0.462 |
| 81 | `nogfx__1080p__font11__notmux__text__default__cohf` | **PASS\*** | HTML text shown; the documented muted row "Chromium unavailable (no terminal graphics)" is not shown (docs/CONFIG.md [render] chromium_on_halfblocks) | S10 | same picture; run 3 also checks the doc promise (S10) | - |
| 82 | `kitty__1080p__font11__tmux-passthrough__text__default__default` | **PASS** | auto finds kitty through passthrough; placeholders, in pane, sharp; footer "kitty placeholders" | - | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 83 | `kitty__1080p__font11__tmux-passthrough__text__resize_live__default` | **PASS** | at 0.4 s old picture cropped by tmux; final 603 px sharp | - | new | 1.0 · 1.0 · 0.886981 · 1.014 |
| 84 | `kitty__1080p__font11__tmux-passthrough__long__scroll__default` | **PASS** | scroll works via placeholders; cut notice | - | new | 1.0 · 1.0 · 0.990077 · 0.93 |
| 85 | `kitty__1080p__font11__tmux-passthrough__table__tabswitch__default` | **PASS** | clean at 0.3 s | - | new | 1.0 · 0.645828 · 0.671781 · 0.928 |
| 86 | `kitty__1080p__font11__tmux-passthrough__dark__overlay__default` | **PASS** | palette clips placeholders cleanly; picture not dimmed (unlike outside tmux) — cosmetic | - | new | 0.9917 · 0.866628 · 0.868827 · 0.966 |
| 87 | `kitty__1080p__font11__tmux-plain__text__default__default` | FAIL\* (by design) | passthrough off: half blocks + footer chip "tmux passthrough off" | - | new | 1.0 · 0.646305 · 0.650797 · 0.15 |
| 88 | `kitty__1080p__font11__tmux-passthrough__text__default__fkitty` | **PASS** | placeholders, sharp | - | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 89 | `kitty__1080p__font11__tmux-passthrough__long__scroll__fkitty` | **PASS** | scroll ok, cut notice | - | new | 1.0 · 1.0 · 0.990077 · 0.93 |
| 90 | `kitty__1080p__font11__tmux-passthrough__text__resize_live__fkitty` | **PASS** | final 603 px sharp | - | new | 1.0 · 1.0 · 0.886981 · 1.014 |
| 91 | `kitty__1080p__font11__tmux-passthrough__table__tabswitch__fkitty` | **PASS** |  | - | new | 1.0 · 0.645828 · 0.671781 · 0.928 |
| 92 | `kitty__1080p__font11__tmux-passthrough__dark__overlay__fkitty` | **PASS** | palette clips placeholders; picture undimmed beside it | - | new | 0.9917 · 0.866628 · 0.868827 · 0.966 |
| 93 | `kitty__1080p__font11__tmux-plain__text__resize_live__default` | FAIL\* (by design) | half blocks (passthrough off); after the resize the footer is too narrow to show "tmux passthrough off" | S8 | new | 1.0 · 0.646374 · 0.647224 · 0.219 |
| 94 | `kitty__1080p__font11__tmux-plain__long__scroll__default` | FAIL\* (by design) | half blocks + "tmux passthrough off" chip; scroll ok | - | new | 1.0 · 0.896064 · 0.897991 · 0.235 |
| 95 | `kitty__1080p__font11__tmux-plain__table__tabswitch__default` | FAIL\* (by design) | half blocks + chip | - | new | 1.0 · 0.31313 · 0.328246 · 0.158 |
| 96 | `kitty__1080p__font11__tmux-plain__dark__overlay__default` | FAIL\* (by design) | half blocks, palette dims | - | new | 1.0 · 0.742956 · 0.743986 · 0.742 |
| 97 | `kitty__1080p__font11__tmux-plain__text__default__fkitty` | FAIL\* (by design) | forced kitty with passthrough off: half blocks + "tmux passthrough off" chip (no garbage, no misplaced picture) | - | new | 1.0 · 0.646305 · 0.650797 · 0.15 |
| 98 | `kitty__1080p__font11__tmux-plain__text__resize_live__fkitty` | FAIL\* (by design) | as above | - | new | 1.0 · 0.646374 · 0.647224 · 0.219 |
| 99 | `kitty__1080p__font11__tmux-plain__long__scroll__fkitty` | FAIL\* (by design) | as above | - | new | 1.0 · 0.896064 · 0.897991 · 0.235 |
| 100 | `kitty__1080p__font11__tmux-plain__table__tabswitch__fkitty` | FAIL\* (by design) | as above | - | new | 1.0 · 0.31313 · 0.328246 · 0.158 |
| 101 | `kitty__1080p__font11__tmux-plain__dark__overlay__fkitty` | FAIL\* (by design) | as above | - | new | 1.0 · 0.742956 · 0.743986 · 0.742 |
| 102 | `kitty__1080p__font11__notmux__text__shrink_timed__default` | **PASS** | 0.1 s: kitty's own torn resize frame (terminal); 0.3 s old picture cropped at pane edge, sharp; 1 s new 666 px render | - | new | 1.0 · 1.0 · 0.895704 · 1.016 |
| 103 | `kitty__1080p__font11__notmux__text__grow_timed__default` | **PASS\*** | 0.3 s and 1 s: old 666 px picture with blank right part; re-render arrives after >1 s; no stretch | S6 | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 104 | `kitty__1080p__font11__tmux-passthrough__text__shrink_timed__default` | **FAIL** | 0.3 s: old 873 px picture SQUEEZED (scaled ~0.75) into the narrower placeholder box + stray half-block cells at the pane's left column and right of the picture; 1 s cropped old picture; final sharp | S3 | new | 1.0 · 1.0 · 0.895704 · 1.016 |
| 105 | `kitty__1080p__font11__tmux-passthrough__text__grow_timed__default` | **PASS\*** | old picture + blank right until >1 s | S6 | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 106 | `kitty__1080p__font11__notmux__text__shrink_timed__kph` | **FAIL** | same as tmux: placeholders squeeze the old picture at 0.3 s (marker 120->~88 px, lines reflow-free but smaller) + stray half-block cells; 1 s new render sharp | S3 | new | 1.0 · 1.0 · 0.895704 · 1.016 |
| 107 | `kitty__1080p__font11__notmux__text__grow_timed__kph` | **PASS\*** | old picture + blank right until >1 s | S6 | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 108 | `xterm__1080p__font11__notmux__text__shrink_timed__default` | **FAIL** | 0.1 s and 0.3 s: blurry half-block stand-in fills the pane (text unreadable); 1 s old picture cropped, sharp; final 666 px | S4 | new | 1.0 · 0.999972 · 0.895569 · 1.016 |
| 109 | `xterm__1080p__font11__notmux__text__grow_timed__default` | **PASS\*** | old picture + blank right at 0.3 and 1 s | S6 | new | 1.0 · 0.999974 · 0.851825 · 1.026 |
| 110 | `foot__1080p__font11__notmux__text__shrink_timed__default` | **FAIL** | 0.1 s and 0.3 s: blurry half-block stand-in; 1 s new render | S4 | new | 1.0 · 0.999972 · 0.895625 · 1.017 |
| 111 | `foot__1080p__font11__notmux__text__grow_timed__default` | **PASS\*** | old picture + blank right at 0.3/1 s | S6 | new | 1.0 · 0.999973 · 0.851868 · 1.026 |
| 112 | `wezterm__1080p__font11__notmux__text__shrink_timed__fiterm2` | **FAIL** | 0.1 s blurry half-block stand-in; 0.3 s old picture cropped; 1 s new render | S4 | new | 1.0 · 1.0 · 0.895704 · 1.016 |
| 113 | `wezterm__1080p__font11__notmux__text__grow_timed__fiterm2` | **PASS\*** | old picture + blank right at 0.3/1 s | S6 | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 114 | `wezterm__1080p__font11__tmux-passthrough__text__default__fiterm2` | **PASS** | iTerm2 through tmux passthrough, inside pane, sharp | - | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 115 | `wezterm__1080p__font11__tmux-passthrough__text__default__default` | **FAIL** | auto under tmux in WezTerm picks "kitty placeholders" (WezTerm answers the passthrough kitty query) but WezTerm 20240203 has no Unicode-placeholder support: the picture is drawn at the outer terminal's top-left OVER the UI (covers the request pane) and the render pane shows a grid of placeholder glyphs | S1 | new | 9.6116 · 0.311793 · 0.352285 · 5.788 |
| 116 | `wezterm__1080p__font11__tmux-passthrough__text__resize_live__fiterm2` | **PASS** | final 603 px sharp | - | new | 1.0 · 1.0 · 0.886981 · 1.014 |
| 117 | `wezterm__1080p__font11__tmux-passthrough__long__scroll__fiterm2` | **PASS** | scroll ok + cut notice | - | new | 1.0 · 1.0 · 0.990077 · 0.93 |
| 118 | `xterm__4k__font20__notmux__text__default__scauto` | **PASS** | auto=2, sharp, text sized like the terminal's | - | new | 1.0 · 0.946531 · 0.884652 · 0.969 |
| 119 | `xterm__4k__font20__notmux__text__default__sc1` | **PASS** | scale 1: 1760 CSS px at 1:1, crisp but small text (as configured) | - | new | 1.0 · 0.918842 · 0.973459 · 0.982 |
| 120 | `xterm__4k__font20__notmux__text__default__sc3` | **PASS** | scale 3: large text, sharp, 586 CSS px layout | - | new | 1.0 · 0.952049 · 0.892169 · 0.956 |
| 121 | `wezterm__4k__font20__notmux__text__default__fiterm2-scauto` | **PASS** |  | - | new | 1.0 · 0.955417 · 0.893683 · 1.0 |
| 122 | `wezterm__4k__font20__notmux__text__default__fiterm2-sc2` | **PASS** |  | - | new | 1.0 · 0.955417 · 0.893683 · 1.0 |
| 123 | `foot__1080p__font20__notmux__text__default__scauto` | **PASS** | auto=2 (cell 15x30?), sharp | - | new | 1.0 · 0.95755 · 0.929348 · 1.007 |
| 124 | `foot__1080p__font20__notmux__text__default__sc3` | **PASS** | scale 3 huge text; 320 CSS min viewport | - | new | 0.9972 · 0.961837 · 0.942962 · 0.906 |
| 125 | `kitty__1080p__font11__notmux__text__default__sc1` | **PASS** |  | - | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 126 | `kitty__1080p__font11__notmux__text__default__sc2` | **PASS** | 436 CSS px layout at 2x, sharp | - | new | 1.0 · 0.944488 · 0.918587 · 1.025 |
| 127 | `kitty__1080p__font11__notmux__text__default__kph` | **PASS** | placeholders outside tmux, sharp, in pane | - | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 128 | `kitty__1080p__font11__notmux__text__default__kphoff` | **PASS** | first run: kitty window stayed black (harness flake, no picture after 30 s); rerun: sharp | S11 | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 129 | `kitty__1080p__font11__notmux__long__scroll__kph` | **PASS** | scroll + End ok, cut notice | - | new | 1.0 · 1.0 · 0.990077 · 0.93 |
| 130 | `kitty__1080p__font11__notmux__table__tabswitch__kph` | **PASS** | clean at 0.3 s | - | new | 1.0 · 0.645828 · 0.671781 · 0.928 |
| 131 | `kitty__1080p__font11__notmux__dark__overlay__kph` | **PASS** | palette clips placeholder picture, not dimmed (cosmetic, same as tmux) | - | new | 0.9917 · 0.866628 · 0.868827 · 0.966 |
| 132 | `kitty__4k__font20__notmux__text__default__kph` | **PASS** | scale 2 via placeholders, sharp | - | new | 1.0 · 0.955417 · 0.893683 · 1.0 |
| 133 | `xterm__1080p__font11__notmux__text__default__kph` | **PASS** | kitty_placeholders ignored on Sixel (footer "sixel") | - | new | 1.0 · 0.999974 · 0.851825 · 1.026 |
| 134 | `nogfx__1080p__font11__notmux__text__default__cohtrue` | FAIL\* (by design) | half-block Chromium (by design) | - | new | 1.0 · 0.613023 · 0.613901 · 0.292 |
| 135 | `kitty__1080p__font11__notmux__text__default__fhalf-cohtrue` | FAIL\* (by design) | half-block Chromium | - | new | 1.0 · 0.646305 · 0.650797 · 0.15 |
| 136 | `kitty__1080p__font11__notmux__text__default__fhalf-cohf` | **PASS** | HTML text under auto (as documented for auto; docs/CONFIG.md [render.chromium] prose promises a muted "Chromium unavailable (no terminal graphics)" row that is not shown — doc inconsistency) | - | new | - |
| 137 | `kitty__1080p__font11__notmux__table__tabswitch__cache128` | **PASS** |  | - | new | 1.0 · 0.645827 · 0.671781 · 0.928 |
| 138 | `xterm__1080p__font11__notmux__table__tabswitch__cache1` | **PASS** | sharp at 0.3 s even with 1 MiB cache | - | new | 1.0 · 0.642717 · 0.668764 · 0.929 |
| 139 | `kitty__1080p__font11__notmux__text__default__to10` | **PASS** |  | - | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 140 | `kitty__1080p__font11__notmux__text__default__vpauto` | **PASS** |  | - | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 141 | `kitty__1080p__font11__notmux__text__default__cellmax` | **PASS** | measured cell wins | - | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 142 | `kitty__1080p__font11__notmux__text__default__enabledtrue` | **PASS** |  | - | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 143 | `kitty__1080p__font11__notmux__imageabs__default__imghist` | **PASS** | 1 image from history | - | new | 0.9917 · 0.950726 · 0.957076 · 0.928 |
| 144 | `kitty__1080p__font11__tmux-passthrough__text__default__fkitty-passopt` | **PASS** | builtin placeholders (allow_tmux_passthrough only affects ratatui-image) | - | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 145 | `foot__1080p__font11__tmux-plain__text__default__fsixel` | **PASS** | forced Sixel works through tmux without passthrough | - | new | 1.0 · 0.999973 · 0.851868 · 1.026 |
| 146 | `kitty__1080p__font11__notmux__long__scroll__default` | **PASS** | scroll + End reach the 16000 px cut; notice "Page cut at 16000 px of 22051 px" | - | new | 1.0 · 1.0 · 0.990077 · 0.93 |
| 147 | `kitty__1080p__font11__notmux__long__scroll__vp2560` | **FAIL** | 2560x6553 picture shrunk to 0.34 into the pane: PgDn x3 and End do not move it (only the top 2900 CSS px are ever visible); text unreadable at that size (by setting); notice "Page cut at 6553 px of 22051 px" | S2 | new | 1.0 · 0.981508 · 0.982445 · 0.877 |
| 148 | `kitty__1080p__font11__notmux__long__scroll__sc2` | **PASS\*** | scroll + End work; End shows MARK y=8000; the notice mixes units: "Page cut at 16384 px of 44102 px" (device px) while scale-1 cases say CSS px | S7 | new | 1.0 · 0.975149 · 0.960638 · 1.087 |
| 149 | `xterm__1080p__font11__notmux__long__scroll__vp2560` | **FAIL** | same as kitty vp2560: shrunk picture does not scroll | S2 | new | 1.0 · 0.981522 · 0.982448 · 0.877 |
| 150 | `kitty__1080p__font11__notmux__image__default__rimage` | **PASS** | ratatui-image kitty; root-relative image now loads from history | - | same | 1.0 · 1.0 · 0.989509 · 0.953 |
| 151 | `foot__1080p__font8__notmux__text__pane_small__rimage` | **PASS** |  | - | same | 1.0 · 0.999782 · 0.853082 · 1.027 |
| 152 | `xterm__4k__font20__notmux__dark__default__rimage` | **PASS** |  | - | same | 1.0 · 0.948736 · 0.956225 · 0.987 |
| 153 | `wezterm__1080p__font11__notmux__dark__default__fiterm2-rimage` | **PASS** |  | - | same | 1.0 · 1.0 · 0.969731 · 0.946 |
| 154 | `kitty__1080p__font11__tmux-passthrough__text__default__rimage-pt` | **PASS** |  | - | same | 1.0 · 1.0 · 0.851935 · 1.025 |
| 155 | `wezterm__1080p__font11__notmux__image__default__default` | **PASS** | first run: WezTerm window did not appear (harness); rerun: auto = kitty in WezTerm, image from history | S11 | same | 0.9917 · 0.950937 · 0.957533 · 0.928 |
| 156 | `xterm__1080p__font8__notmux__login__pane_small__to1` | **PASS** |  | - | same | 0.9917 · 0.988409 · 0.987731 · 0.95 |
| 157 | `foot__1080p__font11__notmux__imageabs__scroll__default` | **PASS** | page fits pane, image from history | - | same | 0.9917 · 0.946939 · 0.952831 · 0.938 |
| 158 | `nogfx__small__font8__tmux-plain__image__scroll__default` | FAIL\* (by design) | half blocks (by design), root-relative image now loads | R7 | same | 1.027 · 0.621492 · 0.610951 · 0.338 |
| 159 | `kitty__1080p__font11__notmux__table__tabswitch__cache1` | **PASS** | sharp at 0.3 s | - | same | 1.0 · 0.645827 · 0.671781 · 0.928 |
| 160 | `kitty__1080p__font11__notmux__table__tabswitch__cache1024` | **PASS** | first run: kitty window went black right after alt+. (no panic in log; harness/kitty flake, kept in .ra-scratch); rerun clean at 0.3 s | S11 | same (R10 black window again on the first run = S11) | 1.0 · 0.645827 · 0.671781 · 0.928 |

## 4. Defects by impact (evidence, suspected cause)

Paths: `tui/` = `crates/hexe-tui/src/`. Causes are suspicions from the pipeline map and a read of the named lines, not verified fixes.

**S1 — WezTerm in tmux, auto → kitty placeholders WezTerm cannot draw (1 FAIL, high).** Evidence: `wezterm__1080p__font11__tmux-passthrough__text__default__default__terminal.png` (page picture at the top-left over the rail and Request pane; render pane = placeholder-glyph grid; footer `builtin · kitty placeholders`); log `kitty_passthrough: true … protocol="kitty" … tmux=true`. Cause: `tui/render_view/graphics.rs:286` takes any answer to the passthrough kitty query as "kitty with placeholders" (`r.kitty || (tmux && r.kitty_passthrough)`); WezTerm 20240203 answers the kitty query but has no Unicode-placeholder support, so the virtual placement (`U=1`, `tui/render_view/image/kitty.rs:113-116`) is shown at the cursor. Needs a placeholder-capability check (or prefer iTerm2/Sixel through passthrough for terminals that are not known to support placeholders); outside tmux WezTerm works with direct kitty placement.

**S2 — shrunk page does not scroll (3 FAIL, high).** Evidence: `kitty__4k__font20__notmux__long__scroll__vp2560__{pane,scrolled-pane,end-pane}.png` (identical), `kitty__1080p__font11__notmux__long__scroll__vp2560__{before,scrolled,end}.png`, `xterm__1080p__font11__notmux__long__scroll__vp2560__*`. The 2560x6553 picture is shown at x0.34 (2 237 px tall in a ~990 px pane), so there are ~70 rows to scroll; PgDn and End do nothing. Run 1's same case scrolled; run 2's evidence already shows no movement. Suspects: `page_top` is reset to 0 whenever a render replaces the state (`tui/render_view/mod.rs:626`, `:742`), and `refit_width()` (`tui/render_view/mod.rs:893-907`) compares the pane's cells with the laid-out width without knowing the viewport is fixed, so it may keep asking for a reflow that resets the scroll; alternatively `page_max` published from the draw (`tui/render_view/draw.rs:720-733`, `page_clip` vs `page_view`) stays 0 for a shrunk page. Scroll clamps to `page_max` in `tui/render_view/mod.rs:1093-1097`.

**S3 — placeholder picture squeezed during a shrink (2 FAIL, medium).** Evidence: `kitty__1080p__font11__tmux-passthrough__text__shrink_timed__default__t0.3s.png`, `kitty__1080p__font11__notmux__text__shrink_timed__kph__t0.3s.png` (old 873 px picture scaled into a ~640 px box, marker ~88 px; half-block cells left of and right of it). Direct kitty placement in the same moment shows the old picture cropped (`kitty__1080p__font11__notmux__text__shrink_timed__default__t0.3s.png`). Cause: the stand-in path crops with a source rectangle (`w=`/`h=` inserted before `c=`/`r=`, `tui/render_view/image/mod.rs:285-310`) and `stale_for` keeps kitty pixels for any smaller rect (`tui/render_view/image/mod.rs:425-427`); for a virtual placement (`U=1`) the image is fitted to the placeholder grid, so the crop does not take effect and the image is scaled (`tui/render_view/image/layer.rs:125-136` sends that escape for virtual placements). The stray half blocks are cells of the new rect not covered by the stand-in's placeholder grid.

**S4 — Sixel/iTerm2 half-block blink on shrink (3 FAIL, 6 PASS\*, medium).** Evidence: `xterm__1080p__font11__notmux__text__shrink_timed__default__t0.1s.png` / `__t0.3s.png`, `foot__1080p__font11__notmux__text__shrink_timed__default__t0.1s.png` / `__t0.3s.png`, `wezterm__1080p__font11__notmux__text__shrink_timed__fiterm2__t0.1s.png`, `xterm__1080p__font11__notmux__text__resize_live__default__during.png`, `xterm__1080p__font11__notmux__table__pane_live__default__during.png`, `xterm__1080p__font11__notmux__table__tabswitch_resize__default__back-0.3s.png`, `wezterm__1080p__font11__notmux__text__font_zoom__fiterm2__during.png`. Cause: `stale_for` keeps pixels for iTerm2 and Sixel only when the old picture fits whole (`tui/render_view/image/mod.rs:428-429`: `Iterm2 => whole`, `Sixel => whole && same cell`); on any shrink the stand-in falls back to half blocks. Cropping the old encoding (re-slicing the cached RGBA, as kitty does with a source rect) would avoid it.

**S5 — auto never chooses Sixel inside tmux (2 FAIL, medium).** Evidence: `xterm__small__font11__tmux-plain__text__tabswitch__default__terminal.png`, `foot__small__font8__tmux-plain__long__scroll__default__terminal.png` (half blocks; log `sixel: false … protocol="halfblocks" … tmux=true`), while `foot__1080p__font11__tmux-plain__text__default__fsixel` and `xterm__1080p__font11__tmux-plain__table__resize_live__fsixel` draw crisp Sixel through the same tmux. Measured (`.ra-scratch/da1/`): tmux 3.5a replies `ESC[?1;2;4c` inside xterm vt340 and inside a plain xterm alike. Cause: `tui/terminal/probe.rs:577-585` accepts the Sixel bit only for class ≥ 60; tmux's class-1 reply is rejected (correctly unreliable), and nothing asks the outer terminal (a DA1 or XTSMGRAPHICS query through passthrough, like the kitty query at `probe.rs:100-104`, would; with passthrough off tmux's `terminal-features`/`client_termfeatures` would be needed). CONFIG.md says "Sixel is left to tmux's own Sixel support", which today means "never under auto".

**S6 — grow keeps the narrow picture >1 s (6 PASS\*, low).** Evidence: `*grow_timed*__t0.3s.png`, `__t1s.png`. The 300 ms refit wait (`REFIT_AFTER`, `tui/render_view/mod.rs:917-927`) plus a ~0.7 s render; nothing wrong is drawn, the strip is just blank.

**S7 — cut notice units (1 PASS\*, low).** `kitty__1080p__font11__notmux__long__scroll__sc2__terminal.png`: `Page cut at 16384 px of 44102 px`. `tui/render_view/draw.rs:640-645` prints `page.height` / `info.full_height` in device px; divide by the scale (or say "device px").

**S8 — passthrough-off chip truncated (1 PASS\*, low).** `kitty__1080p__font11__tmux-plain__text__resize_live__default__terminal.png`, `xterm__small__font11__tmux-plain__text__tabswitch__default__terminal.png`, `wezterm__small__font8__tmux-plain__login__default__default__terminal.png`: footer ends at `builtin · halfblocks`; the chip is the last item and is dropped first. Put it before the size/blocked counts, or show the one-time toast again.

**R3 — overlay dims a half-block copy (4 PASS\*, low-medium).** `kitty__small__font11__notmux__dark__overlay__cellmax__overlay.png`, `xterm__1080p__font20__notmux__table__overlay__to30__overlay.png`, `foot__small__font8__notmux__login__overlay__cellmax__overlay.png`, `wezterm__1080p__font11__tmux-passthrough__image__overlay__fiterm2__overlay.png`. Cause: any covered cell marks the placement occluded and the pixels are dropped for the half-block underlay (`tui/render_view/image/mod.rs:877-912` `mark_occluded`, `tui/render_view/image/layer.rs:156-160` filters `!p.occluded`). Placeholder pictures are clipped by tmux/kitty cell by cell, which is why they stay crisp.

**S9 (R9), S10, S11 (R10), R7**: as in §2. S10 is documentation: `docs/CONFIG.md` `[render.chromium]` paragraph ("the Render view then shows `html.text` and a muted row …") vs the `chromium_on_halfblocks` row (row only for a pinned `html.chromium`).

## 5. Cases that could not run

None skipped. Three first runs failed for the terminal or harness and passed on rerun (S11): `kitty__1080p__font11__notmux__text__default__kphoff` (black kitty window, no picture after 30 s), `kitty__1080p__font11__notmux__table__tabswitch__cache1024` (black right after `alt+.`; first-run shots kept in `.ra-scratch/r3/first-cache1024/`), `wezterm__1080p__font11__notmux__image__default__default` (WezTerm window did not appear in 25 s). The harness's `ctrl+F11` pane shrink does not visibly change `xterm__1080p__font8__notmux__login__pane_small__to1` / `foot__1080p__font8__notmux__text__pane_small__rimage` (as in run 2; focus timing). foot input goes through the pty relay (no Wayland key injection; `wtype` would allow real key events). Nothing needs installing.

## 6. Comparison with run 2

Per case in the `vs run-2` column of §3 (and `verdicts.txt`). Run 2's defects:

| Run-2 id | Status in run 3 | Evidence |
|---|---|---|
| R1 kitty via tmux misplaced after a resize | **fixed** | `kitty__1080p__font20__tmux-passthrough__login__resize_live__fkitty`, all 5 `tmux-passthrough … resize_live` / `shrink_timed` / `grow_timed` kitty cases stay in the pane |
| R2 scale auto with fixed viewport halves the capture | **fixed** (vp2560 captures 6 553 px at scale 1) | `kitty__4k__font20__notmux__long__scroll__vp2560`, `foot__4k__font20__notmux__image__scroll__vp2560` |
| R3 overlay shows a dimmed half-block copy | **same** for kitty direct, Sixel, iTerm2; kitty placeholders (tmux / `kitty_placeholders`) keep the crisp picture, clipped by the overlay | `*overlay*__overlay.png` |
| R4 tmux + auto = half blocks | **fixed for kitty** (passthrough on); **remains for Sixel** (S5); iTerm2 via auto now goes wrong in WezTerm (S1) | `kitty__small__font8__tmux-passthrough__text__default__default` |
| R5 forced kitty, passthrough off, no hint | **fixed** (footer chip; truncated when narrow, S8) | `kitty__1080p__font11__tmux-plain__table__scroll__fkitty-to30` |
| R6 Sixel half-block blink on resize | **partly fixed** (grow and resize_live in foot keep the picture); **remains on shrink** (S4) | §4 S4 |
| R11 iTerm2 squeeze on resize | **fixed** (cropped now) but iTerm2 shrink now blinks half blocks (S4) | `wezterm__1080p__font11__notmux__text__resize_live__fiterm2` |
| R7 half-block banding | same | `nogfx__small__font8__tmux-plain__image__scroll__default` |
| R8 scale auto 2 on half blocks | not re-measured separately (no reading impact seen) | - |
| R9 scale 3 at 320 px minimum | same (S9) | `kitty__1080p__font11__notmux__text__default__sc3` |
| R10 black kitty window | same (S11, 2 first runs) | §5 |

**Regressions:** `wezterm__1080p__font11__notmux__text__font_zoom__fiterm2` PASS → PASS\* (S4 blink during zoom). S2 (dead scroll on shrunk pages) was already present in run 2's screenshots (run 2 judged that case on capture length only) and is a regression since run 1. New in run 3: S1, S3, S7, S8, S10 (cases that did not exist in run 2).

## 7. Limits of the terminals (not HEXE defects)

- **tmux without `allow-passthrough`**: kitty and iTerm2 pictures cannot reach the outer terminal; half blocks are the only option (`kitty__1080p__font11__tmux-plain__*`, `wezterm__small__font8__tmux-plain__login__default__default`). tmux 3.5a does pass Sixel itself (forced `sixel` works).
- **tmux's DA1** (`ESC[?1;2;4c`) claims Sixel regardless of the outer terminal (measured in xterm vt340 and in plain xterm), so it cannot be used to detect Sixel (root of S5; HEXE could ask the outer terminal instead).
- **WezTerm 20240203** answers the kitty graphics query but has no kitty Unicode placeholders (root of S1; newer WezTerm builds may differ).
- **kitty** shows a torn frame for ~0.1 s right after its window is resized (`kitty__1080p__font11__notmux__text__shrink_timed__default__t0.1s.png`), before HEXE draws.
- **xterm Sixel** needs `maxGraphicSize` raised (default 1000x1000) and `-ti vt340`; plain xterm has no graphics.
- **kitty under Xvfb** needs `LIBGL_ALWAYS_SOFTWARE=1`; the black-window events (S11) probably belong here.
- **Xvfb at 96 dpi**: "4K" is more pixels, not a HiDPI scale factor.

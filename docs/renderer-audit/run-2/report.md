# Renderer audit, run 2 (2026-11-30)

Scope: pages that HEXE's Chromium renderer draws inside the TUI, captured as real pixel screenshots from real terminals on private displays (Xvfb `:90`+, headless sway). Tools: `docs/renderer-audit/tools/` (README there; run 2 added `sheet.py`, the `--run2` rows in `matrix.py`, seven new layouts in `audit.py` and the new `[render]` keys in `hexe_session.py`).

## 1. Environment

| Item | Version / setup |
|---|---|
| HEXE | branch `renderer-audit` at `8bc4d1c8`. `target/debug/hexe` (`--features render-chromium`; cargo reported it fresh for this HEAD, binary built 02:26, after the 02:05 commit). ratatui-image cases: a second build from the same HEAD with `--features render-chromium,render-ratatui-image` into `.ra-scratch/target-rimage` (rustc 1.100.0; it builds). No run-1 binary reused. |
| Chromium | 156.0.8078.79 (Debian 13): HEXE's renderer and the ground truth (DPR 1 and 2) |
| kitty | 0.41.1 on Xvfb, `LIBGL_ALWAYS_SOFTWARE=1`, `--config NONE`, DejaVu Sans Mono |
| xterm | XTerm(398), `-ti vt340`, `numColorRegisters 1024`, `maxGraphicSize 4096x4096` (Sixel); plain xterm = the no-graphics terminal |
| foot | 1.21.0 in headless sway (pixman); keys through `tools/ptyrelay.py` |
| WezTerm | 20240203-110809-5046fc22, `front_end = Software` |
| tmux | 3.5a, own `-L` socket; `plain` and `passthrough` (`allow-passthrough on`) |
| Displays / fonts | 800x600, 1920x1080, 3840x2160 at 96 dpi; 8 / 11 / 20 pt |
| Isolation | own `HOME`/`XDG_*`, `--config-dir/--data-dir/--log-dir`, `HEXE_KEYCHAIN=memory`, `--temp`, own proxy port; pages from a loopback `http.server` through HEXE's proxy |

Driving and measuring are as in run 1 (`tools/README.md`): curl the page (and `photo.png` first), `down`, `Enter`, `Alt+R`, then the layout action; the 120x120 CSS px magenta marker gives scale, aspect, viewport width and the pane crop. **Every verdict is from looking at the screenshots** (each case's step shots and final window, plus a 1:1 crop of the pane's top-left). Metrics are support only; they mean nothing where the marker is blurred (half blocks) or absent (by design in `disabled`, `binbad`, `cohf`, and after scrolling).

**New in run 2.** (a) Settings that did not exist in run 1, each at min/default/max: `[render.chromium] scale` (1, auto, 2, 3), `images` (`none`, default `history-only`, and a global `history+live-in-scope`, which must fall back), `binary` (default, absolute path, missing path); `[render] chromium_on_halfblocks` (true default, false), `cache_mb` (1, 128, 1024), `enabled` (false), and the `cell_px` minimum `[1,1]`. (b) Seven extra resize/tab layouts: `resize_grow` (window 70 % to 100 % while shown), `resize_burst` (4 window resizes in 1 s), `pane_live` (pane shrunk while shown), `tabswitch_scrolled` (scroll, away, back), `tabswitch_resize` (window resized while away), `tabswitch_rapid` (8 switches in 1.2 s), `font_zoom` (terminal font +3 steps while shown). The `during` / `back-0.3s` shots are taken 0.3-0.4 s after the action, so flicker shows.

**Disclosure.** While reading the run-1 tooling (`run-1/make_report.py`) to reuse it, before judging, I saw run 1's defect list (D1-D8). I judged every run-2 case from its own screenshots; run 1's case table was read only after all verdicts were written (§6).

## 2. Summary

**92 cases: the 49 run-1 case ids (1:1) + 43 new. 59 PASS, 19 PASS\* (usable, visible flaw), 6 FAIL, 8 FAIL\* (half-block page, the documented fallback: layout and colours read, body text does not).** All 92 ran (the 5 ratatui-image cases on the second build). Every terminal × (tmux none/plain/passthrough, font, window, layout, content, setting) pair appears at least once.

With a pixel protocol outside tmux the renderer is now very good: kitty, WezTerm (iTerm2 and kitty) and both Sixel terminals are crisp; the aspect is exact on every pixel-protocol case; relative image URLs load from history; a wrong `cell_px` is ignored for the measured cell (with a toast); `scale = auto` makes page text about as tall as terminal text on big cells; a live font zoom is re-measured; tab switches, scrolling and resize bursts leave nothing stale. What remains:

| Rank | Id | Defect | Cases | Impact on reading |
|---|---|---|---|---|
| 1 | R4 | **tmux with `protocol = auto` gives only half blocks**, even with `allow-passthrough on` and a graphics terminal outside | 4 FAIL | Text unreadable under tmux unless the user forces a protocol |
| 2 | R1 | **kitty through tmux passthrough: after a window resize the new picture lands at the window's top-left** (over rail and Request pane); the render pane shows only the half-block underlay | 1 FAIL | Misplaced picture covering other UI |
| 3 | R2 | **`scale = auto` (2) is used even when the picture is then shrunk** (fixed `viewport = 2560`), and it halves what is captured: 16 Mpx / 5120 px = 3276 device px = **1638 CSS px of a 22 000 px page** (run 1: 6553 px). Same effect at `vp320` + scale 2: 8192 instead of 16 000 CSS px | 4 (1 regression) | Long pages end much earlier, for no sharpness gain |
| 4 | R5 | **kitty forced under tmux without `allow-passthrough`: no picture and no hint** (footer still says `kitty`) | 1 FAIL | Silent failure |
| 5 | R6 | **Sixel: while resizing / shrinking the pane / returning after a resize, the picture is replaced by a blurred half-block frame for ~0.3-0.4 s** (kitty keeps the old picture) | 5 PASS\* | Visible blink |
| 6 | R11 | **iTerm2 (WezTerm): the old picture is reused squeezed into the new cell box** during a resize, or on return after a resize while away (~0.3-0.4 s, text visibly condensed) | 3 PASS\* | Brief distortion |
| 7 | R3 | **An overlay hides the picture; a dimmed half-block copy shows around the overlay** (evenly dimmed, no stripes; picture back at 0.3 s after closing) | 4 PASS\* | Blurry while an overlay is open |
| 8 | R10 | kitty window entirely black after returning to the tab (1 of 3 runs of `cache1024`; no panic in HEXE's log; not reproduced) | 1 PASS\* | Unknown; possibly kitty software GL under load |
| 9 | R8, R9 | `scale = auto` picks 2 on half blocks (no benefit, shorter capture); `scale = 3` on 9x18 cells hits the 320 CSS px minimum and is then shown at x0.91 (slightly soft) | 2 | Minor |
| 10 | R7 | the half-block quantiser bands smooth gradients (sky in 4-5 bands under tmux) | 1 FAIL\* | Cosmetic |

Harness notes: `ctrl+F11` ×4 did not visibly shrink the pane in `xterm__1080p__font8__notmux__login__pane_small__to1` (the same keys work in the xterm and kitty `pane_live` cases, so this is focus timing in the harness). The first pass of every WezTerm case failed because the scratch path was relative and WezTerm starts its shell in `$HOME` (HEXE then ran with a default config); `audit.py` now makes the path absolute and all WezTerm cases were rerun.

## 3. Cases

Columns: verdict, what I saw, run-2 defect id (§4), comparison with run 1 (§6), and metrics `aspect · SSIM vs DPR-1 truth · SSIM vs ideal (DPR-2 truth at pane size) · sharpness ratio`. Evidence per case: `<case>__terminal.png`, `__pane.png`, `__truth-dpr1.png`, `__truth-dpr2.png`, `__compare.png`, `__notes.txt` (setup, keys, timings, HEXE log lines), and the step shots `__before`, `__during`, `__away`, `__back-0.3s`, `__overlay`, `__closed-0.3s`, `__scrolled(-pane)`, `__end(-pane)`. Verdicts are also in `verdicts.txt`; `make_table.py` rebuilds this table.

| # | case | verdict | what I saw | defect | vs run-1 | aspect · SSIM(DPR1) · SSIM(ideal) · sharpness |
|---|---|---|---|---|---|---|
| 1 | `kitty__1080p__font11__notmux__text__default__default` | **PASS** | pixel-identical to the DPR-1 truth (SSIM 1.0), crisp | - | same | 1.0 · 1.0 · 0.851935 · 1.025 |
| 2 | `kitty__small__font8__notmux__table__pane_small__vp320` | **PASS\*** | fixed 320 px page drawn 324 px wide (+1.7 %, whole cells), aspect 1.0, crisp; the pane shrink keeps the picture | - | same | 1.0 · 0.542974 · 0.47539 · 0.897 |
| 3 | `kitty__4k__font20__notmux__long__scroll__vp2560` | **PASS\*** | scale auto = 2 on a fixed 2560 viewport: 5120x3276 device px, 'Page cut at 3276 px of 44102 px' = 1638 CSS px of 22 000; the picture is shown at x0.34 anyway, so DPR 2 adds nothing and halves what is captured; text small but legible | R2 | REGRESSED: scale auto 2 halves the captured page (run-1 cut at 6553 px, now 3276 device px = 1638 CSS px) | 0.9762 · 0.978487 · 0.975033 · 0.995 |
| 4 | `kitty__1080p__font20__tmux-passthrough__login__resize_live__fkitty` | **FAIL** | before: placed right through passthrough, crisp. After the window resize the new picture lands at the window's top-left over Request/rail, and the pane shows only the blurred half-block underlay | R1 | partly fixed: first placement now right; after the resize still at the window top-left (D4) | 2.8095 · 0.485747 · 0.637647 · 3.724 |
| 5 | `kitty__1080p__font8__notmux__image__tabswitch__cellsmall` | **PASS** | root-relative /photo.png loads (1 images from history); cell_px 6x12 ignored for the measured cell; tab switch clean, identical on return | - | fixed D1 D2 | 0.9917 · 0.98288 · 0.969512 · 0.971 |
| 6 | `kitty__small__font11__notmux__dark__overlay__cellmax` | **PASS\*** | cell_px 64x64 ignored with toast 'terminal says 9x18'; aspect right. Palette: picture hidden, dimmed half-block copy around the palette (blurry, no stripes); restored at 0.3 s | R3 | fixed D2 (aspect); D5 improved (even dim, no stripes) | 1.0 · 1.0 · 0.946077 · 0.951 |
| 7 | `kitty__4k__font20__notmux__text__pane_large__to1` | **PASS** | scale auto 2 (cell 16x32): page text about UI-text size, crisp; 1 s timeout enough; pane grow re-renders | - | same | 1.0 · 0.961149 · 0.907068 · 1.0 |
| 8 | `kitty__1080p__font11__tmux-plain__table__scroll__fkitty-to30` | **FAIL** | kitty forced, tmux without allow-passthrough: the kitty picture never appears, only the half-block underlay; footer says kitty, no hint that passthrough is off | R5 | same (D4: no picture without passthrough, no hint) | 1.0 · 0.31313 · 0.328246 · 0.158 |
| 9 | `kitty__1080p__font11__notmux__image__default__rimage` | **PASS** | ratatui-image kitty: pixel-identical, photo from history | - | fixed D1 | 1.0 · 1.0 · 0.989509 · 0.953 |
| 10 | `kitty__small__font8__tmux-passthrough__text__default__default` | **FAIL** | tmux + auto: no pixel protocol detected, page drawn as half blocks (396x2383): layout visible, text unreadable | R4 | improved D3: page now drawn as half blocks (text still unreadable) | 0.9677 · 0.570307 · 0.577649 · 0.515 |
| 11 | `kitty__1080p__font11__notmux__text__default__fhalf` | FAIL\* (by design) | halfblocks forced: page as half blocks (documented), text unreadable, layout/colours read | by design | improved D3: page now drawn as half blocks (text still unreadable) | 1.0 · 0.646305 · 0.650797 · 0.15 |
| 12 | `xterm__1080p__font11__notmux__text__default__default` | **PASS** | crisp, aspect 1.0, Sixel colours right (SSIM 0.99997 vs DPR-1 truth) | - | fixed D6 | 1.0 · 0.999974 · 0.851825 · 1.026 |
| 13 | `xterm__small__font11__notmux__image__pane_large__vp2560` | **PASS\*** | fixed 2560 viewport in an 800 px window: shown x0.2, text unreadable (setting-inherent); photo loads; footer truncated (size/protocol dropped) | - | fixed D1 (photo loads); tiny text is the setting | 0.9231 · 0.93945 · 0.896639 · 0.972 |
| 14 | `xterm__1080p__font8__notmux__dark__scroll__cellsmall` | **PASS** | Sixel dark page: panels, greys, hues right, crisp; scroll and return fine | - | fixed D6 | 0.9917 · 0.945123 · 0.930744 · 0.951 |
| 15 | `xterm__1080p__font11__tmux-plain__table__resize_live__fsixel` | **PASS\*** | Sixel through tmux into xterm: colours now right (magenta, red/green badges); a few noisy dither pixels in the dark end of the grey ramp; half-block frame during the resize, then crisp | R6 | fixed (L1: colours right now); D7 improved | 1.0 · 0.996732 · 0.793821 · 1.088 |
| 16 | `xterm__4k__font20__notmux__login__tabswitch__cellmax` | **PASS** | Sixel at scale 2, crisp; away: no stale Sixel; back at 0.3 s | - | fixed D2 | 1.0 · 0.991399 · 0.994372 · 0.992 |
| 17 | `xterm__small__font8__notmux__long__scroll__vp320` | **PASS** | 'Page cut at 16000 px of 22051 px' notice; scroll, End, Home work | - | same | 1.0 · 0.987509 · 0.95357 · 0.917 |
| 18 | `xterm__1080p__font20__notmux__table__overlay__to30` | **PASS\*** | as kitty overlay: dimmed half-block copy around the palette; restored | R3 | fixed D6; D5 improved (even dim, no stripes) | 1.0 · 0.933316 · 0.778836 · 0.968 |
| 19 | `xterm__4k__font20__notmux__dark__default__rimage` | **PASS** | ratatui-image Sixel at 4K, scale 2: crisp, dark greys right | - | same | 1.0 · 0.948736 · 0.956225 · 0.987 |
| 20 | `xterm__1080p__font8__notmux__login__pane_small__to1` | **PASS** | crisp. Harness: Ctrl+F11 x4 did not shrink the pane on xterm | - | same | 0.9917 · 0.988409 · 0.987731 · 0.95 |
| 21 | `xterm__small__font11__tmux-plain__text__tabswitch__default` | **FAIL** | tmux + auto: half blocks only, text unreadable; tab switch clean | R4 | improved D3: page now drawn as half blocks (text still unreadable) | 1.0 · 0.602915 · 0.601683 · 0.39 |
| 22 | `foot__1080p__font11__notmux__text__default__default` | **PASS** | crisp, Sixel colours right | - | fixed D6 | 1.0 · 0.999973 · 0.851868 · 1.026 |
| 23 | `foot__small__font8__notmux__login__overlay__cellmax` | **PASS\*** | cell_px 64x64 ignored, toast 'terminal says 6x13'; aspect right, crisp; under the palette a dimmed half-block copy; restored at 0.3 s; no scroll or corruption | R3 | fixed D2 (no scroll, no corruption); D5 improved | 1.0 · 0.999613 · 0.985556 · 1.036 |
| 24 | `foot__4k__font20__notmux__image__scroll__vp2560` | **PASS\*** | fixed 2560 at scale 2 (5120x2300) shown x0.34: photo loads, Sixel gradient smooth, small text tiny (setting-inherent) | R2 | fixed D1 (photo loads); tiny text is the setting | 0.988 · 0.960996 · 0.956716 · 0.958 |
| 25 | `foot__1080p__font11__tmux-plain__dark__tabswitch__fsixel` | **PASS** | Sixel through tmux into foot: colours right, crisp; away clean; back at 0.3 s | - | fixed D6 | 0.9917 · 0.865615 · 0.867921 · 0.961 |
| 26 | `foot__1080p__font20__notmux__long__pane_large__vp320` | **PASS** | scale auto 2: 640x16384 device px, 'Page cut at 16384 px of 44102 px' (8192 CSS px); crisp | - | same verdict; but only 8192 CSS px captured (run-1 16 000) because of scale 2 | 1.0 · 0.979798 · 0.958368 · 1.0 |
| 27 | `foot__small__font11__notmux__table__resize_live__to1` | **PASS** | resize 800x600 -> 576x480: old picture kept during the relayout, new 576 px picture crisp, layout stacks | - | fixed D6 D7 | 1.0 · 0.898309 · 0.867531 · 0.992 |
| 28 | `foot__1080p__font8__notmux__text__pane_small__rimage` | **PASS** | ratatui-image Sixel on foot: crisp, colours right | - | same | 1.0 · 0.999782 · 0.853082 · 1.027 |
| 29 | `foot__4k__font20__notmux__table__default__cellsmall` | **PASS** | cell_px 6x12 ignored for the measured cell; Sixel at scale 2, crisp, badges and colours right | - | fixed D2 | 0.9959 · 0.968594 · 0.976646 · 0.923 |
| 30 | `foot__1080p__font11__notmux__image__resize_live__to30` | **PASS\*** | during the resize a blurred half-block frame replaces the picture (~0.4 s); settled picture crisp, photo loads, Sixel smooth | R6 | fixed D1; D7 improved (half-block frame instead of a spinner) | 1.0 · 0.996978 · 0.986449 · 0.962 |
| 31 | `foot__small__font8__tmux-plain__long__scroll__default` | **FAIL** | tmux + auto: half blocks only (396x16000), text unreadable; cut notice shown; scroll works | R4 | improved D3: page now drawn as half blocks (text still unreadable) | 1.027 · 0.82328 · 0.822713 · 0.295 |
| 32 | `wezterm__1080p__font11__notmux__text__default__fiterm2` | **PASS** | iTerm2: pixel-identical to the DPR-1 truth, crisp | - | same | 1.0 · 1.0 · 0.851935 · 1.025 |
| 33 | `wezterm__small__font8__notmux__dark__pane_large__fiterm2-vp320` | **PASS** | 320 px page 1:1, crisp, dark colours right | - | same | 1.0 · 0.951891 · 0.930197 · 0.937 |
| 34 | `wezterm__4k__font20__notmux__table__scroll__fiterm2-cellsmall` | **PASS** | cell_px 6x12 ignored for the measured cell; scale 2, crisp; scroll/return identical | - | fixed D8 | 0.9959 · 0.96926 · 0.979074 · 0.921 |
| 35 | `wezterm__1080p__font11__tmux-passthrough__image__overlay__fiterm2` | **PASS\*** | iTerm2 through tmux passthrough placed right, photo loads; under the palette a dimmed half-block copy; restored at 0.3 s | R3 | fixed D1; D5 improved | 0.9917 · 0.950937 · 0.957533 · 0.928 |
| 36 | `wezterm__1080p__font20__notmux__login__tabswitch__fiterm2-vp2560` | **PASS\*** | fixed 2560 at scale auto 2 = 5120 px shown x0.19: form unreadable (setting-inherent; DPR 2 wasted); tab switch clean | R2 | same verdict (setting-inherent); now captured at DPR 2 | 0.9167 · 0.989108 · 0.998502 · 0.9 |
| 37 | `wezterm__small__font11__notmux__long__scroll__fiterm2-to30` | **PASS** | 'Page cut at 16000 px' notice; scroll, End, Home work; crisp | - | same | 1.0 · 1.0 · 0.944361 · 0.938 |
| 38 | `wezterm__1080p__font8__notmux__table__resize_live__fiterm2-cellmax` | **PASS\*** | cell_px 64x64 ignored (measured wins); during the resize the old picture is squeezed horizontally into the new cell box (~0.4 s); settled crisp | R11 | fixed D2; D7 improved (squeezed old picture instead of a spinner) | 1.0 · 1.0 · 0.785767 · 1.088 |
| 39 | `wezterm__4k__font20__notmux__text__pane_small__fiterm2-to1` | **PASS** | scale 2, crisp, 1 s timeout enough | - | same | 1.0 · 0.954006 · 0.893947 · 1.0 |
| 40 | `wezterm__1080p__font11__notmux__dark__default__fiterm2-rimage` | **PASS** | ratatui-image iTerm2: crisp, colours right | - | same | 1.0 · 1.0 · 0.969731 · 0.946 |
| 41 | `wezterm__1080p__font11__notmux__image__default__default` | **PASS** | auto picks kitty in WezTerm; photo from history (relative URL), crisp | - | fixed D1 | 0.9917 · 0.950937 · 0.957533 · 0.928 |
| 42 | `wezterm__small__font8__tmux-plain__login__default__default` | **FAIL** | tmux + auto: half blocks only, text unreadable | R4 | improved D3: page now drawn as half blocks (text still unreadable) | 1.009 · 0.735607 · 0.728782 · 0.42 |
| 43 | `kitty__1080p__font11__notmux__imageabs__default__default` | **PASS** | absolute-URL photo from history, crisp, gradient smooth | - | same | 0.9917 · 0.950726 · 0.957076 · 0.928 |
| 44 | `foot__1080p__font11__notmux__imageabs__scroll__default` | **PASS** | photo from history, Sixel gradient smooth, crisp; page fits so scroll is a no-op | - | fixed D6 | 0.9917 · 0.946939 · 0.952831 · 0.938 |
| 45 | `wezterm__1080p__font11__notmux__imageabs__default__fiterm2` | **PASS** | iTerm2, photo from history, crisp | - | same | 0.9917 · 0.950726 · 0.957074 · 0.928 |
| 46 | `nogfx__1080p__font11__notmux__text__default__default` | FAIL\* (by design) | no graphics: Chromium page as half blocks (documented chromium_on_halfblocks = true); layout and colours read, text unreadable | by design | improved D3: page now drawn as half blocks (text still unreadable) | 1.0 · 0.613023 · 0.613901 · 0.292 |
| 47 | `nogfx__1080p__font11__notmux__table__default__chromium` | FAIL\* (by design) | pinned html.chromium on no graphics: half blocks, badges/colours visible, text unreadable | by design | improved D3: page now drawn as half blocks (text still unreadable) | 1.0 · 0.316065 · 0.330165 · 0.162 |
| 48 | `nogfx__small__font8__tmux-plain__image__scroll__default` | FAIL\* (by design) | half blocks under tmux; the photo's sky shows 4-5 hard bands (no dithering in the half-block quantiser); scroll works | R7 | improved D3: page now drawn as half blocks (text still unreadable) | 1.027 · 0.621492 · 0.610951 · 0.338 |
| 49 | `nogfx__4k__font20__notmux__login__overlay__default` | FAIL\* (by design) | half blocks (documented); scale auto picked 2 (1760x1600 device px) although half blocks show ~8 CSS px per cell, so DPR 2 only costs capture length; overlay dims evenly, restored | by design, R8 | improved D3: page now drawn as half blocks (text still unreadable) | 1.0 · 0.932746 · 0.951175 · 0.428 |
| 50 | `kitty__4k__font20__notmux__text__default__sc1` | **PASS** | scale 1: viewport 1760 CSS, 1:1, crisp but small text (as configured) | - | new | 1.0 · 0.919297 · 0.973845 · 0.981 |
| 51 | `kitty__4k__font20__notmux__text__default__scauto` | **PASS** | auto = 2 on 16x32 cells: viewport 880 CSS, 1760 device px drawn 1:1, page text about UI-text size, crisp | - | new | 1.0 · 0.955417 · 0.893683 · 1.0 |
| 52 | `kitty__4k__font20__notmux__text__default__sc2` | **PASS** | identical to auto (880 CSS at DPR 2), crisp | - | new | 1.0 · 0.955417 · 0.893683 · 1.0 |
| 53 | `kitty__4k__font20__notmux__text__default__sc3` | **PASS** | scale 3: viewport 587 CSS, 1:1, very large crisp text (as configured) | - | new | 1.0 · 0.954001 · 0.893118 · 0.956 |
| 54 | `kitty__1080p__font11__notmux__text__default__sc3` | **PASS\*** | scale 3 on 9x18 cells: 873/3 = 291 CSS is clamped to 320, so a 960 px capture is shown at x0.91 (slightly soft, sharpness 0.90); huge text | R9 | new | 1.0 · 0.973167 · 0.96253 · 0.897 |
| 55 | `kitty__1080p__font11__notmux__imageabs__default__imgnone` | **PASS** | images = none: photo refused, alt text shown, footer '1 request blocked' | - | new | 0.9917 · 0.798905 · 0.79931 · 0.522 |
| 56 | `kitty__1080p__font11__notmux__imageabs__default__imglive` | **PASS** | global history+live-in-scope: WARN in log (per-project only) and history-only used; photo from history | - | new | 0.9917 · 0.950726 · 0.957076 · 0.928 |
| 57 | `kitty__1080p__font11__notmux__table__tabswitch__cache1` | **PASS** | cache_mb 1: picture back at 0.3 s after the tab switch, identical | - | new | 1.0 · 0.645827 · 0.671781 · 0.928 |
| 58 | `kitty__1080p__font11__notmux__table__tabswitch__cache1024` | **PASS\*** | 2 of 3 runs clean (back at 0.3 s, identical). First run: the whole kitty window was black after the return (no HEXE frame, no panic in the log); not reproduced | R10 | new | 1.0 · 0.645827 · 0.671781 · 0.928 |
| 59 | `kitty__1080p__font11__notmux__text__default__cellmin` | **PASS** | cell_px [1,1] ignored for the measured 9x18 cell; crisp | - | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 60 | `kitty__1080p__font11__notmux__text__default__binpath` | **PASS** | binary = /usr/bin/chromium: same as default | - | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 61 | `kitty__1080p__font11__notmux__text__default__binbad` | **PASS** | binary missing: warning row 'Chromium unavailable (/nonexistent/chromium not found) · showing HTML text', text shown (expected) | - | new | - |
| 62 | `kitty__1080p__font11__notmux__text__default__disabled` | **PASS** | enabled = false: no render chip, raw response (expected) | - | new | - |
| 63 | `kitty__1080p__font11__tmux-passthrough__text__default__rimage-pt` | **PASS** | ratatui-image + allow_tmux_passthrough: kitty picture through tmux placed right, crisp | - | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 64 | `kitty__1080p__font11__notmux__text__resize_grow__default` | **PASS** | window 70 % -> 100 %: old 606 px picture kept unscaled during the relayout, then an 873 px crisp picture | - | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 65 | `kitty__1080p__font11__notmux__dark__resize_burst__default` | **PASS** | 4 resizes in 1 s: no stale picture, settled picture identical to before | - | new | 0.9917 · 0.866628 · 0.868827 · 0.966 |
| 66 | `kitty__1080p__font11__notmux__long__tabswitch_scrolled__default` | **PASS** | scrolled to MARK y=1000, tab away and back: same scroll position, identical, back at 0.3 s | - | new | - |
| 67 | `kitty__1080p__font11__notmux__text__font_zoom__default` | **PASS** | kitty font 11 -> 14 pt live: cell re-measured each step (10x21, 12x24, 14x28), new 952 px picture crisp, aspect 1.0 | - | new | 1.0 · 1.0 · 0.875504 · 1.024 |
| 68 | `kitty__1080p__font11__notmux__table__pane_live__default` | **PASS** | pane shrunk 3 steps while shown: old picture kept (no blur), new 818 px picture crisp | - | new | 1.0 · 0.638987 · 0.663829 · 0.931 |
| 69 | `xterm__1080p__font20__notmux__text__default__sc2` | **PASS** | scale 2 on 12x26 cells: 944x4160 px Sixel, large crisp text | - | new | 1.0 · 0.94783 · 0.916974 · 0.961 |
| 70 | `xterm__1080p__font11__notmux__imageabs__default__default` | **PASS** | photo from history, Sixel gradient and bars right, crisp | - | new | 0.9917 · 0.947039 · 0.952942 · 0.937 |
| 71 | `xterm__1080p__font11__notmux__text__default__cellmin` | **PASS** | cell_px [1,1] ignored for the measured cell, crisp | - | new | 1.0 · 0.999974 · 0.851825 · 1.026 |
| 72 | `xterm__1080p__font11__notmux__text__resize_live__default` | **PASS\*** | during the window resize a blurred half-block frame shows (~0.4 s); settled picture crisp at the new width | R6 | new | 1.0 · 0.999969 · 0.886858 · 1.014 |
| 73 | `xterm__1080p__font11__notmux__dark__resize_burst__default` | **PASS** | 4 resizes in 1 s: no stale Sixel; settled identical | - | new | 0.9917 · 0.865879 · 0.868059 · 0.962 |
| 74 | `xterm__1080p__font11__notmux__table__tabswitch_resize__default` | **PASS\*** | resized while away: on return a blurred half-block frame for ~0.3 s, then a crisp picture at the new width; no stale Sixel | R6 | new | 1.0 · 0.998579 · 0.797686 · 1.086 |
| 75 | `xterm__1080p__font11__notmux__text__tabswitch_rapid__default` | **PASS** | 8 tab switches in 1.2 s: picture back at 0.3 s, identical | - | new | 1.0 · 0.999974 · 0.851825 · 1.026 |
| 76 | `xterm__1080p__font11__notmux__table__pane_live__default` | **PASS\*** | pane shrink while shown: blurred half-block frame in between, then crisp | R6 | new | 1.0 · 0.636547 · 0.66159 · 0.93 |
| 77 | `foot__1080p__font20__notmux__text__default__sc2` | **PASS** | scale 2: 944x4160 Sixel, large crisp text | - | new | 1.0 · 0.95755 · 0.929348 · 1.007 |
| 78 | `foot__1080p__font11__notmux__imageabs__default__imgnone` | **PASS** | images = none: alt text, '1 request blocked' | - | new | 0.9917 · 0.798893 · 0.799299 · 0.523 |
| 79 | `foot__1080p__font11__notmux__text__resize_grow__default` | **PASS** | output 70 % -> 100 %: old picture kept during relayout, then crisp 873 px | - | new | 1.0 · 0.999973 · 0.851868 · 1.026 |
| 80 | `foot__1080p__font11__notmux__dark__resize_burst__default` | **PASS** | 4 output resizes in 1 s: no stale Sixel, no scroll; settled identical | - | new | 0.9917 · 0.865615 · 0.867921 · 0.961 |
| 81 | `foot__1080p__font11__notmux__table__tabswitch__default` | **PASS** | tab away/back: no stale Sixel, back at 0.3 s, identical | - | new | 1.0 · 0.642831 · 0.668803 · 0.93 |
| 82 | `foot__1080p__font11__tmux-passthrough__text__default__fsixel` | **PASS** | Sixel forced under tmux (passthrough set): crisp, colours right | - | new | 1.0 · 0.999973 · 0.851868 · 1.026 |
| 83 | `wezterm__4k__font20__notmux__text__default__fiterm2-sc3` | **PASS** | scale 3 forced: 587 CSS layout, 1760x5088 px 1:1, large crisp text | - | new | 1.0 · 0.954001 · 0.893118 · 0.956 |
| 84 | `wezterm__1080p__font11__notmux__text__default__default` | **PASS** | auto (kitty in WezTerm): pixel-identical | - | new | 1.0 · 1.0 · 0.851935 · 1.025 |
| 85 | `wezterm__1080p__font11__notmux__text__resize_live__fiterm2` | **PASS\*** | during the resize the old picture is squeezed horizontally (~0.4 s); settled picture crisp | R11 | new | 1.0 · 1.0 · 0.886981 · 1.014 |
| 86 | `wezterm__1080p__font11__notmux__long__tabswitch_scrolled__fiterm2` | **PASS** | scroll position kept across the tab switch; back at 0.3 s | - | new | - |
| 87 | `wezterm__1080p__font11__notmux__text__font_zoom__fiterm2` | **PASS** | WezTerm font zoom x3: cell re-measured, new picture crisp, aspect 1.0 | - | new | 1.0 · 1.0 · 0.861833 · 1.024 |
| 88 | `wezterm__1080p__font11__notmux__table__tabswitch_resize__fiterm2-cache1` | **PASS\*** | resized while away: on return the old picture is squeezed into the narrower pane for ~0.3 s, then crisp | R11 | new | 1.0 · 1.0 · 0.798686 · 1.089 |
| 89 | `nogfx__1080p__font11__notmux__text__default__cohf` | **PASS** | chromium_on_halfblocks = false: html.text shown, readable (header 'HTML text'); no marker by design | - | new | - |
| 90 | `nogfx__1080p__font11__notmux__text__resize_live__default` | FAIL\* (by design) | half blocks (documented); resize re-renders at the new width without stale cells | by design | new | 1.0 · 0.602759 · 0.6033 · 0.307 |
| 91 | `nogfx__1080p__font11__tmux-plain__dark__tabswitch__fhalf` | FAIL\* (by design) | half blocks under tmux: dark page layout reads, text not; tab switch clean, identical | by design | new | 1.0 · 0.708337 · 0.710148 · 0.774 |
| 92 | `nogfx__1080p__font11__notmux__text__default__fhalf-sc2` | FAIL\* (by design) | half blocks with scale 2: 436 CSS layout (bigger text, 873x4256 px) - headings almost readable, body not | by design | new | 1.0 · 0.552782 · 0.650248 · 0.462 |

## 4. Defects ranked by impact (evidence and suspected cause)

Paths: `tui/` = `crates/hexe-tui/src/`, `core/` = `crates/hexe-core/src/`. Line numbers are at `8bc4d1c8`.

**R4: tmux + `protocol = auto` → half blocks only (4 FAIL, high).** Evidence: `kitty__small__font8__tmux-passthrough__text__default__default__terminal.png` (passthrough on, still half blocks), `xterm__small__font11__tmux-plain__text__tabswitch__default__before.png`, `foot__small__font8__tmux-plain__long__scroll__default__terminal.png`, `wezterm__small__font8__tmux-plain__login__default__default__terminal.png`; HEXE's log says `protocol="halfblocks" … tmux=true`. Suspect: `tui/render_view/graphics.rs:79-85` (`tmux()`) and the probe in `tui/terminal/probe.rs` — the kitty `a=q` query and the DA1 Sixel bit are answered by tmux, not by the outer terminal, and nothing asks through passthrough. Forcing a protocol works (`foot__1080p__font11__tmux-passthrough__text__default__fsixel`, `kitty__1080p__font11__tmux-passthrough__text__default__rimage-pt`). Directions: query the outer terminal through `ESC P tmux;` when `allow-passthrough` is on (`tmux show -p allow-passthrough`), trust tmux ≥ 3.4's own Sixel support, or at least show a one-line hint ("set [render] protocol for sharp pages under tmux").

**R1: kitty picture through tmux misplaced after a resize (1 FAIL, high where it happens).** Evidence: `kitty__1080p__font20__tmux-passthrough__login__resize_live__fkitty__before.png` (first picture placed right) vs `…__terminal.png` (after the window resize: picture at the window's top-left over the rail, the pane shows the half-block underlay). Suspect: `tui/render_view/image/layer.rs:107` positions the cursor with `ESC 7 ESC [y;xH` and `image/kitty.rs:82` draws `a=T … C=1` at the cursor; under tmux the passthrough reaches the outer terminal while the outer cursor is wherever tmux last left it (after tmux's full redraw on resize, the top-left). The ratatui-image backend places it right through tmux (`kitty__1080p__font11__tmux-passthrough__text__default__rimage-pt`). Directions: kitty Unicode placeholders (`U=1`) under tmux, or put the cursor move inside the passthrough.

**R2: `scale = auto` ignores that the picture is downscaled, and halves the captured length (4 cases, 1 regression, medium).** Evidence: `kitty__4k__font20__notmux__long__scroll__vp2560__terminal.png` (`Page cut at 3276 px of 44102 px`, picture shown at x0.34), `foot__4k__font20__notmux__image__scroll__vp2560`, `wezterm__1080p__font20__notmux__login__tabswitch__fiterm2-vp2560`, `foot__1080p__font20__notmux__long__pane_large__vp320` (`Page cut at 16384 px of 44102 px` = 8192 CSS px). Suspect: `core/render/chromium/mod.rs:194-205` (`device_scale`) uses only the cell height; `capture()` (`:207`ff) then multiplies a fixed `viewport` by it although the front end will shrink the picture to the pane. Direction: under a fixed viewport (or whenever `viewport × scale` > pane px) use `min(auto, pane px / viewport)`, ≥ 1; consider counting the cap in CSS px for scale > 1 on long pages.

**R5: kitty forced under tmux without passthrough fails silently (1 FAIL, medium).** Evidence: `kitty__1080p__font11__tmux-plain__table__scroll__fkitty-to30__terminal.png` (half-block underlay only, footer `builtin · kitty`). This is a tmux limit (L2) but HEXE could say so: `tmux show -p allow-passthrough` off → muted row "kitty pictures need tmux allow-passthrough". Code: `tui/render_view/graphics.rs:79-82` documents that HEXE never turns it on, but nothing reports it.

**R6: Sixel interim frame is a blurred half-block copy (5 PASS\*, low-medium).** Evidence: `xterm__1080p__font11__notmux__text__resize_live__default__during.png`, `foot__1080p__font11__notmux__image__resize_live__to30__during.png`, `xterm__1080p__font11__notmux__table__pane_live__default__during.png`, `xterm__1080p__font11__notmux__table__tabswitch_resize__default__back-0.3s.png`, `xterm__1080p__font11__tmux-plain__table__resize_live__fsixel__during.png`. Suspect: `tui/render_view/image/mod.rs:361-368` (`stale_for`): a Sixel stale picture is reused only when it still fits and the cell is unchanged, otherwise it is drawn as half blocks. A Sixel can be re-sent cropped (no rescale needed) when the new rect is smaller, which would avoid the blink on shrink.

**R11: kitty/iTerm2 interim picture squeezed (3 PASS\*, low).** Evidence: `wezterm__1080p__font11__notmux__text__resize_live__fiterm2__during.png`, `wezterm__1080p__font8__notmux__table__resize_live__fiterm2-cellmax__during.png`, `wezterm__1080p__font11__notmux__table__tabswitch_resize__fiterm2-cache1__back-0.3s.png` (table text visibly condensed). Suspect: `stale_for` → `fit_cells` (`image/mod.rs:369-371`, `:392-402`) keeps the cell ratio, not the pixel ratio, and the old escape is re-sent with new `c=/r=` (`kitty.rs:99-100`) or iTerm2 `width/height` in cells with `preserveAspectRatio=0` (`image/iterm2.rs:16-26`). Keeping the old cell size (cropping) or `preserveAspectRatio=1` would avoid the distortion.

**R3: overlays hide the picture (4 PASS\*, low).** Evidence: `kitty__small__font11__notmux__dark__overlay__cellmax__overlay.png`, `xterm__1080p__font20__notmux__table__overlay__to30__overlay.png`, `foot__small__font8__notmux__login__overlay__cellmax__overlay.png`, `wezterm__1080p__font11__tmux-passthrough__image__overlay__fiterm2__overlay.png`. By design per `tui/render_view/image/mod.rs:32-37` (a covered picture is shown as evenly dimmed half blocks); now even, no stripes. Only the part actually under the overlay box needs hiding; kitty could keep the uncovered part with a cropped placement.

**R10: black kitty window after a tab return (1 of 3 runs, unknown).** In the first run of `kitty__1080p__font11__notmux__table__tabswitch__cache1024` the `back-0.3s` and final shots were a single black colour (no HEXE frame at all); HEXE's log ended without a panic. The two reruns were clean, and the first run's files were overwritten by the rerun (described here only). Likely kitty under Xvfb software GL with three sessions in parallel; watch for it in run 3.

**R8 / R9 (minor).** `nogfx__4k__font20__notmux__login__overlay__default` (footer `1760 × 1600 px · halfblocks`) and `nogfx__1080p__font11__notmux__text__default__fhalf-sc2`: a DPR-2 capture for ~8 CSS px half-block cells. `kitty__1080p__font11__notmux__text__default__sc3`: 873/3 = 291 CSS px is clamped to 320, so 960 px are shown in 873 px (x0.91, sharpness 0.90). Both in `core/render/chromium/mod.rs:194-230`.

**R7 (cosmetic).** `nogfx__small__font8__tmux-plain__image__scroll__default__terminal.png`: the photo's sky in 4-5 bands. `tui/render_view/image/halfblocks.rs` quantises to the palette without dithering.

## 5. Cases that could not run

None skipped. The ratatui-image feature builds on rustc 1.100.0, so all 5 `rimage` cases ran on the second binary. foot runs in headless sway, not cage (cage has a fixed 1280x720 output); keys reach foot through the pty relay (no Wayland input injection; `wtype` would allow real key events). `tools/explore.py` and `truth_only.py` were not needed.

## 6. Comparison with run 1

Filled after my own verdicts, from `run-1/report.md` §3 (per-case column above). Of the 49 shared cases: **22 fixed or partly fixed, 9 improved but still FAIL\*/FAIL (D3: the page is now drawn as half blocks instead of "Chromium unavailable"), 17 same, 1 regressed.**

| Run-1 defect | Run 2 |
|---|---|
| D1 relative image URLs | **fixed**: `/photo.png` loads from history in every image case (`… 1 images from history`) |
| D2 `cell_px` trusted over the real cell | **fixed**: measured cell wins, toast `cell_px 64x64 ignored · terminal says 9x18`; no Sixel overflow or foot scroll; aspect 1.0 everywhere |
| D3 Chromium unavailable without a pixel protocol | **changed**: Chromium now draws a half-block page (`chromium_on_halfblocks = true`); layout and colours read, text does not. Under tmux this is R4 |
| D4 kitty through tmux | **partly fixed**: the first picture is placed right; after a resize it lands at the top-left (R1); without passthrough still nothing (R5) |
| D5 striped overlays | **improved**: evenly dimmed half blocks (R3) |
| D6 Sixel palette | **fixed**: Sixel gradients, greys and badges smooth on xterm and foot (`foot__4k__font20__notmux__image__scroll__vp2560__pane.png`) |
| D7 resize spinner | **improved**: no spinner; kitty keeps the old picture, Sixel shows a half-block frame (R6), iTerm2 a squeezed one (R11), each ~0.3-0.4 s |
| D8 soft text, DPR 1 | **fixed**: `scale = auto` gives DPR 2 on 16x32 / 12x26 cells, text crisp at terminal size |
| D10 16 Mpx cut | **regressed for wide pages**: at scale 2 the cut is at 1638 CSS px for `vp2560` (run 1: 6553) — R2 |
| L1 tmux→xterm Sixel colours | **gone**: `xterm__1080p__font11__tmux-plain__table__resize_live__fsixel` has correct colours |

**Regression:** `kitty__4k__font20__notmux__long__scroll__vp2560` (R2). No case went from PASS to FAIL.

## 7. Limits of the terminals (not HEXE defects)

- **L2 tmux + kitty graphics need `allow-passthrough on`** (`kitty__1080p__font11__tmux-plain__table__scroll__fkitty-to30`); HEXE's missing hint is R5.
- **tmux answers the graphics probes itself**, so outer-terminal capabilities are invisible to a plain probe (root of R4; HEXE could work around it).
- **xterm Sixel** needs `maxGraphicSize` raised (default 1000x1000) and `-ti vt340`; plain xterm has no graphics at all (half blocks).
- **kitty under Xvfb** needs `LIBGL_ALWAYS_SOFTWARE=1`; the one black-window event (R10) may belong here.
- **Xvfb at 96 dpi**: "4K" is more pixels, not a HiDPI scale factor; on a real HiDPI screen the auto scale would be the same per cell.
- **WezTerm**: `protocol = auto` picks kitty graphics (WezTerm answers the kitty query), so the iTerm2 cases force `iterm2`.

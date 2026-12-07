# Renderer audit, run 1 (2026-11-30)

Auditor: run-1, the first run, so there is no previous run to compare with. Scope: pages that HEXE's Chromium renderer draws inside the TUI, captured as real pixel screenshots from real terminals on private X/Wayland displays. Tools: `docs/renderer-audit/tools/` (see its README).

## 1. Environment

| Item | Version / setup |
|---|---|
| HEXE | branch `renderer-audit` at `e23a829a`, `target/debug/hexe` built with `--features render-chromium`. The ratatui-image cases use a second build with `--features render-chromium,render-ratatui-image` (same commit). |
| Chromium | 156.0.8078.79 (Debian 13). Used both by HEXE and for the ground truth (`--headless=new --force-color-profile=srgb`, DPR 1 and 2). |
| kitty | 0.41.1 on Xvfb (`LIBGL_ALWAYS_SOFTWARE=1`), `--config NONE`, DejaVu Sans Mono |
| xterm | XTerm(398): `-ti vt340` (Sixel; `numColorRegisters 1024`, `maxGraphicSize 4096x4096`); plain xterm is the no-graphics terminal |
| foot | 1.21.0 in headless **sway** (pixman). cage 0.2.0 always gives a fixed 1280x720 output, so it cannot test 800x600 or 4K. Keys reach foot through a byte-transparent pty relay (`tools/ptyrelay.py`). |
| WezTerm | 20240203-110809-5046fc22, `front_end = Software` |
| tmux | 3.5a (`-L` own socket; `allow-passthrough on` for the passthrough cases) |
| Displays | Xvfb `:90`+ at 800x600 / 1920x1080 / 3840x2160, 96 dpi. Fonts at 8 / 11 / 20 pt. |
| HEXE isolation | own `HOME`/`XDG_*`, `--config-dir/--data-dir/--log-dir`, `HEXE_KEYCHAIN=memory`, `--temp`, own proxy port; pages come from a loopback `http.server` through HEXE's proxy |

How each case is driven: curl the page (and `photo.png` first for the image pages) through the proxy, then `down`, `Enter`, `Alt+R` (render.toggle). The pane header confirms the renderer (`HTML · Chromium ▸`), and the footer gives the renderer size and protocol (`873 × 1342 px · builtin · kitty`). The layout action follows (`Tab` + `Ctrl/Shift+F11`, window resize, `Alt+.`/`Alt+,`, `Ctrl+P`, `PgDn`/`End`/`PgUp`/`Home`). Each case is captured once the picture has been stable twice in a row. Every case's exact setup, keys, timings, HEXE's log lines (`render graphics protocol=… cell=…`) and metrics are in `<case>__notes.txt`.

**Measuring.** Every page carries a 120x120 CSS px magenta marker at top:8/right:8. Its on-screen box gives the scale, the aspect ratio and the viewport W that HEXE used. W matched the footer in every case I checked: 873, 900, 2560, 320, 603, 1984. The marker also gives the pane crop. The truth is Chromium at the same W × visible height. SSIM(DPR1) compares the pane, resampled to CSS px, with the DPR-1 truth. SSIM(ideal) compares the pane with the DPR-2 truth scaled to the pane's pixel size. Sharpness is the edge-energy ratio pane/ideal. The metrics only mean something where the marker was found undistorted. **Every verdict is from looking at the PNGs**, the full windows and the `__compare.png` strips (pane | ideal, 1:1).

## 2. Summary

**49 cases: 16 PASS, 8 PASS\* (usable, with a visible flaw), 25 FAIL.** All 49 ran. The pairwise design covers every (terminal × tmux / font / window / layout / content / setting) pair for kitty, xterm-Sixel, foot and WezTerm. Of the no-graphics pairs, only the ones that apply were run, because Chromium never draws there (D3).

When the setup is right (pixel protocol, real cell size, no tmux), the picture is excellent. kitty and WezTerm-iTerm2 are **pixel-identical** to Chromium at DPR 1 (SSIM 1.0), the aspect is exact, scroll and tab switch return pixel-identical, and the 16 000 px cut shows a notice. The failures come from eight defects:

| Rank | Defect | Cases | Impact on reading |
|---|---|---|---|
| D1 | **Root-relative / relative `<img>` URLs never load from history.** `src="/photo.png"` shows a broken-image icon in every image case, even though the photo is in history. The same page with an absolute URL shows `1 images from history` and the photo. | 7 | Every real page's images are missing |
| D2 | **Picture size comes from `cell_px`, not from the real cell.** When `[render] cell_px` ≠ the real cell: kitty/iTerm2 squeeze or stretch the picture (aspect 0.49, 0.52, 0.92). A Sixel picture overflows the pane: clipped, with stale pixels after a tab switch on xterm, and on **foot the whole screen scrolls and the UI is corrupted**. Or it shrinks to 1/3 of the pane with the half-block underlay showing around it. | 6 | Unreadable to UI-breaking |
| D3 | **No Chromium picture without a detected pixel protocol.** No-graphics terminals, `protocol = "halfblocks"`, and **every tmux case under `auto`** (the probe gets no kitty/Sixel answer through tmux, so `tmux=true` falls back to halfblocks) show HTML text. Forcing `html = "html.chromium"` says `Chromium unavailable (no terminal graphics)`. There is no half-block Chromium picture at all. | 9 | No picture |
| D4 | **kitty graphics under tmux.** With `allow-passthrough on`, the picture is drawn at the outer terminal's top-left at 1:1, over the rail and Request pane, while the render pane shows only the blurry half-block underlay. Without passthrough only the underlay shows, unreadable, and the footer still says `kitty` with no notice. | 2 | Picture in the wrong place / unreadable |
| D5 | **Any overlay (palette) turns the picture into dimmed half blocks with alternating dark stripes** (every other pixel row). It comes back after `Esc`. | 3 of 3 overlay cases with a picture | Unreadable while an overlay is open |
| D6 | **Builtin Sixel colour loss** (216-colour cube, no dithering). Gradients fall into 4-6 bands. `#0d1117` and `#161b22` become black, so dark panels vanish. `#21262d` becomes navy (a hue shift). 11-56 colours in total. ratatui-image's Sixel keeps them (SSIM 0.995 on the dark page). | 7 | Text readable, design lost |
| D7 | **Flicker on resize.** The picture is replaced by `⠋ Scaling the picture…` (then re-rendered) on every window or pane resize. | 4 of 5 resize cases | Blink of 0.5-3 s |
| D8 | **Upscale softness / DPR 1.** A render narrower than its on-screen size is upscaled: ×2.67 at 4K with a small `cell_px` (soft text), and ×1.017 from rounding up to whole cells. On 4K, 16 px page text is half the height of the 20 pt UI text. | 3 | Soft but readable |

D10 (information, works as designed): the 16 Mpx cap cuts a 2560 px-wide page at 6553 px. The notice is shown.

**Not reproduced:** H2 (first request at 1024 px). The first picture already had the right width in all cases, after 1.6-7.3 s. H5/H8 (iTerm2 / short-slice vertical stretch): no visible stretch in the matrix. In a pilot shot, the 988 px table was placed in 990 px of cells, which is not visible by eye. H11 (Sixel never tmux-wrapped): tmux 3.5a handles Sixel itself, see §7.

## 3. Cases

PASS\* = usable, with a visible flaw. Evidence for each case is in `<case>__terminal.png`, `__pane.png`, `__truth-dpr1/2.png`, `__compare.png` and `__notes.txt`, plus the step shots `__before`, `__during`, `__away`, `__back-0.3s`, `__overlay`, `__closed-0.3s`, `__scrolled(-pane)` and `__end(-pane)`. Where the marker is distorted or missing, the metrics are not meaningful (marked `-`, or obviously off, e.g. aspect 3.7).

| # | case | verdict | what I saw | defect · suspected cause | aspect · SSIM(DPR1) · SSIM(ideal) · sharpness |
|---|---|---|---|---|---|
| 1 | `kitty__1080p__font11__notmux__text__default__default` | **PASS** | pixel-identical to the DPR-1 truth (SSIM 1.0); text sharp | - | 1.0 · 1.0 · 0.851935 · 1.025 |
| 2 | `kitty__small__font8__notmux__table__pane_small__vp320` | **PASS*** | picture drawn 1.7 % larger than its 320 px render (ceil to whole cells), so slightly soft; readable | D8 `chromium/host.rs:787-797, :994; image/mod.rs:584-609` | 1.0 · 0.542974 · 0.47539 · 0.897 |
| 3 | `kitty__4k__font20__notmux__long__scroll__vp2560` | **PASS** | page cut at 6553 of 22051 px, with a notice (16 Mpx cap at 2560 px); scroll + return pixel-identical | D10 `chromium/lockdown.rs:25-28` | 1.0 · 0.973587 · 0.970053 · 0.925 |
| 4 | `kitty__1080p__font20__tmux-passthrough__login__resize_live__fkitty` | **FAIL** | kitty picture placed at the screen's top-left at 1:1 over the rail/request pane; the render pane shows only the blurry half-block underlay; still wrong after window resize | D4 `image/kitty.rs:39-53; image/layer.rs:42-97` | 3.7778 · 0.458838 · 0.611801 · 0.932 |
| 5 | `kitty__1080p__font8__notmux__image__tabswitch__cellsmall` | **FAIL** | photo missing (broken-image icon); picture stretched 8 % vertically (marker 120x130): cell_px [6,12] vs real 6x13; tab switch clean | D1 `core/render/chromium/host.rs:89-92, :961-968`; D2 `tui/render_view/image/mod.rs:584-609, :658-666; graphics.rs:209-219` | 0.9231 · 0.794227 · 0.79807 · 0.461 |
| 6 | `kitty__small__font11__notmux__dark__overlay__cellmax` | **FAIL** | cell_px [64,64]: 2560 px render squeezed to aspect 0.49 (marker is a tall ellipse), unreadable; palette overlay stripes the picture | D2 `tui/render_view/image/mod.rs:584-609, :658-666; graphics.rs:209-219`; D5 `image/mod.rs:509-525; image/halfblocks.rs:55-116` | 0.4857 · 0.918076 · 0.929716 · 1.005 |
| 7 | `kitty__4k__font20__notmux__text__pane_large__to1` | **PASS** | 1:1 and sharp after pane grow + re-render; 16 px page text is half the height of the 20 pt UI on 4K (DPR 1) | D8 `chromium/host.rs:787-797, :994; image/mod.rs:584-609` | 1.0 · 0.928409 · 0.976797 · 0.981 |
| 8 | `kitty__1080p__font11__tmux-plain__table__scroll__fkitty-to30` | **FAIL** | tmux without passthrough: only the half-block underlay shows (unreadable); footer still says kitty; no notice | D4 `image/kitty.rs:39-53; image/layer.rs:42-97` | 1.0 · 0.31313 · 0.328246 · 0.158 |
| 9 | `kitty__1080p__font11__notmux__image__default__rimage` | **FAIL** | ratatui-image draws the page fine, but the photo is missing | D1 `core/render/chromium/host.rs:89-92, :961-968` | 1.0 · 0.79929 · 0.798596 · 0.494 |
| 10 | `kitty__small__font8__tmux-passthrough__text__default__default` | **FAIL** | tmux + auto: the probe finds no pixel protocol, so HTML text is shown instead of Chromium | D3 `core/render/chromium/mod.rs:243-245; core/render/mod.rs:227-229; graphics.rs:62-92` | - |
| 11 | `kitty__1080p__font11__notmux__text__default__fhalf` | **FAIL** | protocol=halfblocks: no Chromium picture, HTML text only (Chromium not even in the Alt+N cycle) | D3 `core/render/chromium/mod.rs:243-245; core/render/mod.rs:227-229; graphics.rs:62-92` | - |
| 12 | `xterm__1080p__font11__notmux__text__default__default` | **PASS*** | sharp, aspect 1.0; Sixel uses 21 colours, light-grey text still readable | D6 `image/sixel.rs:16-68` | 1.0 · 0.994089 · 0.845658 · 1.034 |
| 13 | `xterm__small__font11__notmux__image__pane_large__vp2560` | **FAIL** | photo missing; a 2560 px page in a small window is unreadable (expected for that setting) | D1 `core/render/chromium/host.rs:89-92, :961-968` | 0.8889 · 0.844415 · 0.781804 · 0.326 |
| 14 | `xterm__1080p__font8__notmux__dark__scroll__cellsmall` | **PASS*** | text readable; #0d1117/#161b22 become pure black (code panel vanishes), #21262d becomes navy (hue shift); scroll return identical | D6 `image/sixel.rs:16-68` | 1.0 · 0.164591 · 0.163591 · 0.979 |
| 15 | `xterm__1080p__font11__tmux-plain__table__resize_live__fsixel` | **FAIL** | Sixel through tmux: magenta becomes black, red/green badges become black/teal; 'Scaling the picture...' spinner replaces the picture during the resize | D7 `image/mod.rs:174-187; render_view/draw.rs:691-742`; L1 `tmux 3.5a Sixel re-encoding into xterm (terminal limit, §7)` | - |
| 16 | `xterm__4k__font20__notmux__login__tabswitch__cellmax` | **FAIL** | cell_px [64,64]: the Sixel is 2560 real px wide, overflows the pane and is clipped by the window edge; on a tab switch its pixels stay over the Recast pane | D2 `tui/render_view/image/mod.rs:584-609, :658-666; graphics.rs:209-219` | - |
| 17 | `xterm__small__font8__notmux__long__scroll__vp320` | **PASS** | cut at 16000 px with a notice; End shows the last slice; return identical | D10 `chromium/lockdown.rs:25-28` | 1.0 · 0.987461 · 0.952351 · 0.909 |
| 18 | `xterm__1080p__font20__notmux__table__overlay__to30` | **FAIL** | palette overlay turns the whole picture into dimmed striped half blocks; gradients in 5-6 bands | D5 `image/mod.rs:509-525; image/halfblocks.rs:55-116`; D6 `image/sixel.rs:16-68` | 1.0 · 0.800354 · 0.796152 · 0.867 |
| 19 | `xterm__4k__font20__notmux__dark__default__rimage` | **PASS** | ratatui-image Sixel keeps the dark greys (SSIM 0.995) | - | 1.0 · 0.995114 · 0.976528 · 0.976 |
| 20 | `xterm__1080p__font8__notmux__login__pane_small__to1` | **PASS** | sharp after pane shrink + re-render; 1 s timeout was enough with a warm browser | - | 0.9917 · 0.97097 · 0.971089 · 0.857 |
| 21 | `xterm__small__font11__tmux-plain__text__tabswitch__default` | **FAIL** | tmux + auto: HTML text, no Chromium | D3 `core/render/chromium/mod.rs:243-245; core/render/mod.rs:227-229; graphics.rs:62-92` | - |
| 22 | `foot__1080p__font11__notmux__text__default__default` | **PASS*** | sharp; Sixel with 21 colours | D6 `image/sixel.rs:16-68` | 1.0 · 0.994089 · 0.845658 · 1.034 |
| 23 | `foot__small__font8__notmux__login__overlay__cellmax` | **FAIL** | cell_px [64,64]: the oversized Sixel scrolls the whole screen: the UI shifts up and a white block covers half the window; only the palette's redraw hides it | D2 `tui/render_view/image/mod.rs:584-609, :658-666; graphics.rs:209-219` | - |
| 24 | `foot__4k__font20__notmux__image__scroll__vp2560` | **FAIL** | photo missing; tiny page (viewport setting) | D1 `core/render/chromium/host.rs:89-92, :961-968` | 0.9535 · 0.842002 · 0.834166 · 0.48 |
| 25 | `foot__1080p__font11__tmux-plain__dark__tabswitch__fsixel` | **PASS*** | Sixel through tmux in foot keeps its colours; dark greys collapse as without tmux; tab switch clean | D6 `image/sixel.rs:16-68` | 0.9917 · 0.123461 · 0.119774 · 0.979 |
| 26 | `foot__1080p__font20__notmux__long__pane_large__vp320` | **PASS** | 320 px render stays 1:1 in the larger pane; cut notice at 16000 px | - | 1.0 · 0.999674 · 0.969014 · 0.939 |
| 27 | `foot__small__font11__notmux__table__resize_live__to1` | **PASS*** | sharp re-render at the new width; picture blinks to a spinner during the resize; gradient bands | D7 `image/mod.rs:174-187; render_view/draw.rs:691-742`; D6 `image/sixel.rs:16-68` | 1.0 · 0.859418 · 0.836013 · 0.876 |
| 28 | `foot__1080p__font8__notmux__text__pane_small__rimage` | **PASS** | ratatui-image Sixel: sharp, 102 colours | - | 1.0 · 0.999782 · 0.853082 · 1.027 |
| 29 | `foot__4k__font20__notmux__table__default__cellsmall` | **FAIL** | cell_px [6,12] on a 16x32 cell: the Sixel covers about 1/3 of the pane at its top-left, with the blurry half-block underlay visible around it | D2 `tui/render_view/image/mod.rs:584-609, :658-666; graphics.rs:209-219` | 3.6951 · 0.254609 · 0.378532 · 1.722 |
| 30 | `foot__1080p__font11__notmux__image__resize_live__to30` | **FAIL** | photo missing; spinner replaces the picture during the resize | D1 `core/render/chromium/host.rs:89-92, :961-968`; D7 `image/mod.rs:174-187; render_view/draw.rs:691-742` | 1.0 · 0.827759 · 0.826772 · 0.625 |
| 31 | `foot__small__font8__tmux-plain__long__scroll__default` | **FAIL** | tmux + auto: HTML text, no Chromium | D3 `core/render/chromium/mod.rs:243-245; core/render/mod.rs:227-229; graphics.rs:62-92` | - |
| 32 | `wezterm__1080p__font11__notmux__text__default__fiterm2` | **PASS** | iTerm2: pixel-identical to the truth | - | 1.0 · 1.0 · 0.851935 · 1.025 |
| 33 | `wezterm__small__font8__notmux__dark__pane_large__fiterm2-vp320` | **PASS** | 320 px render at 1:1; colours exact | - | 1.0 · 0.951891 · 0.930197 · 0.937 |
| 34 | `wezterm__4k__font20__notmux__table__scroll__fiterm2-cellsmall` | **PASS*** | cell_px [6,12] on 4K: 660 px render upscaled x2.67, visibly soft but readable | D8 `chromium/host.rs:787-797, :994; image/mod.rs:584-609` | 1.0 · 0.979706 · 0.88673 · 1.047 |
| 35 | `wezterm__1080p__font11__tmux-passthrough__image__overlay__fiterm2` | **FAIL** | iTerm2 works inside tmux (right place), but the photo is missing and the overlay stripes the picture | D1 `core/render/chromium/host.rs:89-92, :961-968`; D5 `image/mod.rs:509-525; image/halfblocks.rs:55-116` | 0.9917 · 0.799117 · 0.799769 · 0.491 |
| 36 | `wezterm__1080p__font20__notmux__login__tabswitch__fiterm2-vp2560` | **PASS** | 2560 render scaled 0.37 (small by setting); tab switch back instant and clean | - | 0.9167 · 0.989353 · 0.998332 · 0.907 |
| 37 | `wezterm__small__font11__notmux__long__scroll__fiterm2-to30` | **PASS** | cut notice; scroll + return identical | - | 1.0 · 1.0 · 0.944361 · 0.938 |
| 38 | `wezterm__1080p__font8__notmux__table__resize_live__fiterm2-cellmax` | **FAIL** | cell_px [64,64]: aspect 0.52, tiny and unreadable; spinner during the resize | D2 `tui/render_view/image/mod.rs:584-609, :658-666; graphics.rs:209-219`; D7 `image/mod.rs:174-187; render_view/draw.rs:691-742` | 0.52 · 0.64171 · 0.625964 · 1.207 |
| 39 | `wezterm__4k__font20__notmux__text__pane_small__fiterm2-to1` | **PASS** | sharp after shrink + re-render | - | 1.0 · 0.914641 · 0.972336 · 0.981 |
| 40 | `wezterm__1080p__font11__notmux__dark__default__fiterm2-rimage` | **PASS** | ratatui-image iTerm2: pixel-identical | - | 1.0 · 1.0 · 0.969731 · 0.946 |
| 41 | `wezterm__1080p__font11__notmux__image__default__default` | **FAIL** | auto picks kitty graphics in WezTerm (not iTerm2); photo missing | D1 `core/render/chromium/host.rs:89-92, :961-968` | 0.9917 · 0.799117 · 0.799769 · 0.491 |
| 42 | `wezterm__small__font8__tmux-plain__login__default__default` | **FAIL** | tmux + auto: HTML text, no Chromium | D3 `core/render/chromium/mod.rs:243-245; core/render/mod.rs:227-229; graphics.rs:62-92` | - |
| 43 | `kitty__1080p__font11__notmux__imageabs__default__default` | **PASS** | photo with an absolute URL is served from history ('1 images from history'); sharp | - | 0.9917 · 0.950726 · 0.957076 · 0.928 |
| 44 | `foot__1080p__font11__notmux__imageabs__scroll__default` | **PASS*** | photo from history; the sky gradient bands into 4 steps (Sixel) | D6 `image/sixel.rs:16-68` | 0.9836 · 0.9216 · 0.915047 · 0.936 |
| 45 | `wezterm__1080p__font11__notmux__imageabs__default__fiterm2` | **PASS** | photo from history; sharp | - | 0.9917 · 0.950726 · 0.957074 · 0.928 |
| 46 | `nogfx__1080p__font11__notmux__text__default__default` | **FAIL** | no pixel protocol: HTML text instead of a picture | D3 `core/render/chromium/mod.rs:243-245; core/render/mod.rs:227-229; graphics.rs:62-92` | - |
| 47 | `nogfx__1080p__font11__notmux__table__default__chromium` | **FAIL** | html = html.chromium forced: 'Chromium unavailable (no terminal graphics) · showing HTML text' | D3 `core/render/chromium/mod.rs:243-245; core/render/mod.rs:227-229; graphics.rs:62-92` | - |
| 48 | `nogfx__small__font8__tmux-plain__image__scroll__default` | **FAIL** | HTML text | D3 `core/render/chromium/mod.rs:243-245; core/render/mod.rs:227-229; graphics.rs:62-92` | - |
| 49 | `nogfx__4k__font20__notmux__login__overlay__default` | **FAIL** | HTML text | D3 `core/render/chromium/mod.rs:243-245; core/render/mod.rs:227-229; graphics.rs:62-92` | - |

## 4. Defects ranked by impact (with evidence and suspected cause)

**D1: relative image URLs do not resolve (7 cases, high).** Evidence: `kitty__1080p__font8__notmux__image__tabswitch__cellsmall__terminal.png` (broken icon) compared with `kitty__1080p__font11__notmux__imageabs__default__default__terminal.png`, where the footer reads `1 images from history` with the same photo in history. The only difference is `src="/photo.png"` versus `src="http://127.0.0.1:<port>/photo.png"`. Suspect: `Page.setDocumentContent` (`core/render/chromium/host.rs:89-92, :961-968`) loads the body with no base URL, so relative URLs are never matched against the history (the `ImageSource` lookup is by absolute URL). The fix direction is to give the document the response's URL as its base.

**D2: `cell_px` is trusted over reality (6 cases, high; UI-breaking on foot).** Evidence: `foot__small__font8__notmux__login__overlay__cellmax__before.png` (the screen has scrolled and a white block covers it), `xterm__4k__font20__notmux__login__tabswitch__cellmax__away.png` (stale Sixel over Recast), `kitty__small__font11__notmux__dark__overlay__cellmax__pane.png` (aspect 0.49), `foot__4k__font20__notmux__table__default__cellsmall__terminal.png` (Sixel at 1/3 of the pane over the half-block underlay). Suspect: placement and encode sizes are `cols·cw × rows·ch` from the configured `cell_px` (`tui/render_view/image/mod.rs:584-609, :658-666`; precedence `graphics.rs:209-219`). kitty `c=/r=` and iTerm2 cell sizes rescale anisotropically, and Sixel is raw pixels, so it overflows or underfills. The probe's own `CSI 14t` window size ÷ cells (`app.rs:1463-1473`) could validate or override a wrong value. A Sixel image must also never be taller than the rows left below it, or the terminal scrolls.

**D3: Chromium needs a detected pixel protocol (9 cases, high).** Evidence: `nogfx__1080p__font11__notmux__table__default__chromium__terminal.png` (`Chromium unavailable (no terminal graphics) · showing HTML text`), `kitty__1080p__font11__notmux__text__default__fhalf__terminal.png`, and the four tmux-auto cases. HEXE's log shows `protocol="halfblocks" … tmux=true`. Suspect: `core/render/chromium/mod.rs:243-245` and `core/render/mod.rs:227-229` (Chromium is unavailable without pixel graphics); the tmux probe (`graphics.rs:62-92`) gets no kitty/Sixel reply through tmux. HEXE already has a half-block encoder (`halfblocks.rs`), and it draws the underlay in the kitty-tmux cases. A low-resolution half-block page is still usable for layout and colours.

**D4: kitty graphics through tmux (2 cases, high).** Evidence: `kitty__1080p__font20__tmux-passthrough__login__resize_live__fkitty__before.png` (picture at 0,0) and `kitty__1080p__font11__tmux-plain__table__scroll__fkitty-to30__terminal.png` (half blocks only). Suspect: `image/kitty.rs:39-53` wraps `a=T` in DCS passthrough but places the image at the cursor. tmux does not move the outer cursor, so kitty draws at the outer cursor position. Kitty Unicode placeholders (`U=1`) are the tmux-safe placement. `layer.rs:42-97` cannot see the misplacement. Contrast: iTerm2 through tmux passthrough in WezTerm is placed correctly (`wezterm__1080p__font11__tmux-passthrough__image__overlay__fiterm2__terminal.png`).

**D5: overlays stripe the picture (3 cases, medium).** Evidence: `xterm__1080p__font20__notmux__table__overlay__to30__overlay.png`, `kitty__small__font11__notmux__dark__overlay__cellmax__overlay.png` and `wezterm__1080p__font11__tmux-passthrough__image__overlay__fiterm2__overlay.png`. Suspect: `image/mod.rs:509-525` hides every placement under an overlay. The half-block underlay that remains is then dimmed, with only one half of each `▀` cell keeping its colour (`halfblocks.rs:55-116`), which gives alternate dark rows. Keep the picture outside the overlay rect, or dim both halves evenly.

**D6: Sixel palette (7 cases, medium).** Evidence: `xterm__1080p__font8__notmux__dark__scroll__cellsmall__compare.png` (panel lost, navy hue) and `foot__1080p__font11__notmux__imageabs__scroll__default__pane.png` (sky in 4 bands). Suspect: the fixed 6×6×6 cube with floor bucketing and no dithering (`image/sixel.rs:16-68`). An adaptive palette, round-to-nearest, and ordered or error-diffusion dithering would fix it. xterm has 1024 registers, so up to 256 can be used.

**D7: resize flicker (4 cases, low-medium).** Evidence: `*__during.png` (spinner where the picture was). Suspect: every resize is a cache miss and a re-render, and the spinner replaces the old picture (`image/mod.rs:174-187`, `render_view/draw.rs:691-742`). Keeping the stale picture, scaled, until the new one arrives would avoid the blink.

**D8: softness from upscaling and DPR 1 (3 cases, low).** Evidence: `wezterm__4k__font20__notmux__table__scroll__fiterm2-cellsmall__compare.png` and `kitty__4k__font20__notmux__text__pane_large__to1__compare.png` (sharp but small). Suspect: `deviceScaleFactor` is fixed at 1.0 (`host.rs:787-797, :994`), and `page_view` rounds up to whole cells and scales by `s ≠ 1` (`image/mod.rs:584-609`). Rendering at DPR = real cell px ÷ CSS cell, and padding instead of scaling, would keep text sharp.

## 5. Cases that could not run

None were skipped. Deviations:
- foot runs in headless **sway** instead of cage, because cage has a fixed 1280x720 output (`compositor: "cage"` is still supported in the tools). Without tmux, keys reach foot through `tools/ptyrelay.py`, a byte-transparent relay, because the headless Wayland setup has no input injection. `wtype` would allow real Wayland key events; install it to remove the relay.
- No-graphics terminal × layout/settings pairs: not applicable, because Chromium never draws there (D3). 4 cases document that.
- On WezTerm, `protocol = auto` detects **kitty**, not iTerm2, so the iTerm2 cases force `protocol = "iterm2"`. One auto case (kitty) was kept.

## 6. Comparison with the previous run

Run 1 has no previous run; the column is empty.

## 7. Limits of the terminals (not HEXE defects)

- **L1: xterm + tmux 3.5a Sixel.** tmux re-encodes Sixel for xterm with wrong colours: magenta becomes black, and the red/green badges become black or teal (`xterm__1080p__font11__tmux-plain__table__resize_live__fsixel__before.png`). The same HEXE output through tmux into **foot** keeps its colours (`foot__1080p__font11__tmux-plain__dark__tabswitch__fsixel__terminal.png`), so this is the tmux→xterm path.
- kitty graphics in tmux need `allow-passthrough on`. Without it nothing can be shown (HEXE's missing notice is D4).
- xterm clips Sixel at `maxGraphicSize`, 1000x1000 by default. This audit raised it to 4096x4096.
- cage cannot set its headless output size (see §5).
- Under Xvfb at 96 dpi, "4K" means more pixels, not a HiDPI scale factor. A real HiDPI screen with the same cell size would make D8 worse.

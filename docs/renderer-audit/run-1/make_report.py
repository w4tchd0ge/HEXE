#!/usr/bin/env python3
"""Assemble report.md for run 1: head + case table (verdicts.py) + defects.

usage (from run-1/): python3 -I make_report.py
"""
import subprocess
import sys

HEAD = r"""# Renderer audit, run 1 (2026-11-30)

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

"""

TAIL = r"""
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
"""


def main():
    table = subprocess.run([sys.executable, "-I", "verdicts.py", "results.json", "matrix.json"],
                           capture_output=True, text=True, check=True).stdout
    with open("report.md", "w") as fh:
        fh.write(HEAD + table + TAIL)


if __name__ == "__main__":
    main()

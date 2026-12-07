# Before / after: run 1 → run 6

Each PNG shows three panels: the **run-1** shot (HEAD `efc18f80`'s line, 2026-11-29), the **run-6**
shot of the same case id and step (HEAD `880b2fe0`), and the **Chromium ground truth** at DPR 1 for
the same CSS viewport. The cases are the worst run-1 FAILs, one for each of run 1's defects D1–D8
(`../../run-1/report.md` §4). Built by `../../tools/beforeafter.py`; 256-colour PNGs.

| File | Run-1 defect | Case id · step | Run 1 | Run 6 |
|---|---|---|---|---|
| `D1-relative-image-url.png` | D1 relative image URL never loads | `kitty__1080p__font8__notmux__image__tabswitch__cellsmall` · terminal | broken-image icon, photo missing | photo from history, crisp, matches the truth |
| `D2-cell_px-trusted.png` | D2 `cell_px` trusted over the real cell | `foot__small__font8__notmux__login__overlay__cellmax` · before | `cell_px [64,64]`: oversized Sixel scrolled the whole screen, UI gone under a white block | the setting is ignored with `! cell_px 64×64 ignored · terminal says 6×13`; login form crisp in its pane |
| `D3-no-chromium-under-tmux.png` | D3 Chromium only with a detected pixel protocol | `kitty__small__font8__tmux-passthrough__text__default__default` · terminal | tmux + `auto`: HTML text, no picture | kitty placeholders through tmux: the page as pixels, crisp |
| `D4-kitty-in-tmux-placement.png` | D4 kitty graphics in tmux placed at the outer cursor | `kitty__1080p__font20__tmux-passthrough__login__resize_live__fkitty` · before | picture drawn at the screen's top-left over the rail; the pane shows the half-block underlay | picture in its pane (placeholders), crisp |
| `D5-overlay-stripes.png` | D5 overlays stripe / hide every picture | `xterm__1080p__font20__notmux__table__overlay__to30` · overlay | the whole picture turns into dimmed striped half blocks | only the part the palette touches is the evenly dimmed underlay; closes back to the identical picture |
| `D6-sixel-palette.png` | D6 Sixel 216-colour cube, no dithering | `xterm__1080p__font11__tmux-plain__table__resize_live__fsixel` · terminal | through tmux: magenta → black, badges black/teal, grey ramp in bands | adaptive palette: marker magenta, red/green badges, smooth ramps |
| `D7-resize-spinner.png` | D7 spinner replaces the picture on resize | `foot__1080p__font11__notmux__image__resize_live__to30` · during | `Scaling the picture…` in an empty pane (and the photo missing, D1) | the old picture stays at its own pixels during the resize (`↔ 0–603 of 873 px`), photo present |
| `D8-scaling-aspect.png` | D8 scaling softness / wrong aspect | `wezterm__1080p__font8__notmux__table__resize_live__fiterm2-cellmax` · pane | aspect 0.52, table text an unreadable smear | aspect 1.0, every row and badge readable, matches the truth |

#!/usr/bin/env python3
"""Run-1 verdicts (judged by eye from the screenshots) -> the Markdown case table.

usage: verdicts.py results.json matrix.json > table.md
"""
import json
import sys

V = {
    "kitty__1080p__font11__notmux__text__default__default": ("PASS", "pixel-identical to the DPR-1 truth (SSIM 1.0); text sharp", ""),
    "kitty__small__font8__notmux__table__pane_small__vp320": ("PASS*", "picture drawn 1.7 % larger than its 320 px render (ceil to whole cells), so slightly soft; readable", "D8"),
    "kitty__4k__font20__notmux__long__scroll__vp2560": ("PASS", "page cut at 6553 of 22051 px, with a notice (16 Mpx cap at 2560 px); scroll + return pixel-identical", "D10"),
    "kitty__1080p__font20__tmux-passthrough__login__resize_live__fkitty": ("FAIL", "kitty picture placed at the screen's top-left at 1:1 over the rail/request pane; the render pane shows only the blurry half-block underlay; still wrong after window resize", "D4"),
    "kitty__1080p__font8__notmux__image__tabswitch__cellsmall": ("FAIL", "photo missing (broken-image icon); picture stretched 8 % vertically (marker 120x130): cell_px [6,12] vs real 6x13; tab switch clean", "D1,D2"),
    "kitty__small__font11__notmux__dark__overlay__cellmax": ("FAIL", "cell_px [64,64]: 2560 px render squeezed to aspect 0.49 (marker is a tall ellipse), unreadable; palette overlay stripes the picture", "D2,D5"),
    "kitty__4k__font20__notmux__text__pane_large__to1": ("PASS", "1:1 and sharp after pane grow + re-render; 16 px page text is half the height of the 20 pt UI on 4K (DPR 1)", "D8"),
    "kitty__1080p__font11__tmux-plain__table__scroll__fkitty-to30": ("FAIL", "tmux without passthrough: only the half-block underlay shows (unreadable); footer still says kitty; no notice", "D4"),
    "kitty__1080p__font11__notmux__image__default__rimage": ("FAIL", "ratatui-image draws the page fine, but the photo is missing", "D1"),
    "kitty__small__font8__tmux-passthrough__text__default__default": ("FAIL", "tmux + auto: the probe finds no pixel protocol, so HTML text is shown instead of Chromium", "D3"),
    "kitty__1080p__font11__notmux__text__default__fhalf": ("FAIL", "protocol=halfblocks: no Chromium picture, HTML text only (Chromium not even in the Alt+N cycle)", "D3"),
    "kitty__1080p__font11__notmux__imageabs__default__default": ("PASS", "photo with an absolute URL is served from history ('1 images from history'); sharp", ""),
    "xterm__1080p__font11__notmux__text__default__default": ("PASS*", "sharp, aspect 1.0; Sixel uses 21 colours, light-grey text still readable", "D6"),
    "xterm__small__font11__notmux__image__pane_large__vp2560": ("FAIL", "photo missing; a 2560 px page in a small window is unreadable (expected for that setting)", "D1"),
    "xterm__1080p__font8__notmux__dark__scroll__cellsmall": ("PASS*", "text readable; #0d1117/#161b22 become pure black (code panel vanishes), #21262d becomes navy (hue shift); scroll return identical", "D6"),
    "xterm__1080p__font11__tmux-plain__table__resize_live__fsixel": ("FAIL", "Sixel through tmux: magenta becomes black, red/green badges become black/teal; 'Scaling the picture...' spinner replaces the picture during the resize", "D7,L1"),
    "xterm__4k__font20__notmux__login__tabswitch__cellmax": ("FAIL", "cell_px [64,64]: the Sixel is 2560 real px wide, overflows the pane and is clipped by the window edge; on a tab switch its pixels stay over the Recast pane", "D2"),
    "xterm__small__font8__notmux__long__scroll__vp320": ("PASS", "cut at 16000 px with a notice; End shows the last slice; return identical", "D10"),
    "xterm__1080p__font20__notmux__table__overlay__to30": ("FAIL", "palette overlay turns the whole picture into dimmed striped half blocks; gradients in 5-6 bands", "D5,D6"),
    "xterm__4k__font20__notmux__dark__default__rimage": ("PASS", "ratatui-image Sixel keeps the dark greys (SSIM 0.995)", ""),
    "xterm__1080p__font8__notmux__login__pane_small__to1": ("PASS", "sharp after pane shrink + re-render; 1 s timeout was enough with a warm browser", ""),
    "xterm__small__font11__tmux-plain__text__tabswitch__default": ("FAIL", "tmux + auto: HTML text, no Chromium", "D3"),
    "foot__1080p__font11__notmux__text__default__default": ("PASS*", "sharp; Sixel with 21 colours", "D6"),
    "foot__small__font8__notmux__login__overlay__cellmax": ("FAIL", "cell_px [64,64]: the oversized Sixel scrolls the whole screen: the UI shifts up and a white block covers half the window; only the palette's redraw hides it", "D2"),
    "foot__4k__font20__notmux__image__scroll__vp2560": ("FAIL", "photo missing; tiny page (viewport setting)", "D1"),
    "foot__1080p__font11__tmux-plain__dark__tabswitch__fsixel": ("PASS*", "Sixel through tmux in foot keeps its colours; dark greys collapse as without tmux; tab switch clean", "D6"),
    "foot__1080p__font20__notmux__long__pane_large__vp320": ("PASS", "320 px render stays 1:1 in the larger pane; cut notice at 16000 px", ""),
    "foot__small__font11__notmux__table__resize_live__to1": ("PASS*", "sharp re-render at the new width; picture blinks to a spinner during the resize; gradient bands", "D7,D6"),
    "foot__1080p__font8__notmux__text__pane_small__rimage": ("PASS", "ratatui-image Sixel: sharp, 102 colours", ""),
    "foot__4k__font20__notmux__table__default__cellsmall": ("FAIL", "cell_px [6,12] on a 16x32 cell: the Sixel covers about 1/3 of the pane at its top-left, with the blurry half-block underlay visible around it", "D2"),
    "foot__1080p__font11__notmux__image__resize_live__to30": ("FAIL", "photo missing; spinner replaces the picture during the resize", "D1,D7"),
    "foot__small__font8__tmux-plain__long__scroll__default": ("FAIL", "tmux + auto: HTML text, no Chromium", "D3"),
    "foot__1080p__font11__notmux__imageabs__scroll__default": ("PASS*", "photo from history; the sky gradient bands into 4 steps (Sixel)", "D6"),
    "wezterm__1080p__font11__notmux__text__default__fiterm2": ("PASS", "iTerm2: pixel-identical to the truth", ""),
    "wezterm__small__font8__notmux__dark__pane_large__fiterm2-vp320": ("PASS", "320 px render at 1:1; colours exact", ""),
    "wezterm__4k__font20__notmux__table__scroll__fiterm2-cellsmall": ("PASS*", "cell_px [6,12] on 4K: 660 px render upscaled x2.67, visibly soft but readable", "D8"),
    "wezterm__1080p__font11__tmux-passthrough__image__overlay__fiterm2": ("FAIL", "iTerm2 works inside tmux (right place), but the photo is missing and the overlay stripes the picture", "D1,D5"),
    "wezterm__1080p__font20__notmux__login__tabswitch__fiterm2-vp2560": ("PASS", "2560 render scaled 0.37 (small by setting); tab switch back instant and clean", ""),
    "wezterm__small__font11__notmux__long__scroll__fiterm2-to30": ("PASS", "cut notice; scroll + return identical", ""),
    "wezterm__1080p__font8__notmux__table__resize_live__fiterm2-cellmax": ("FAIL", "cell_px [64,64]: aspect 0.52, tiny and unreadable; spinner during the resize", "D2,D7"),
    "wezterm__4k__font20__notmux__text__pane_small__fiterm2-to1": ("PASS", "sharp after shrink + re-render", ""),
    "wezterm__1080p__font11__notmux__dark__default__fiterm2-rimage": ("PASS", "ratatui-image iTerm2: pixel-identical", ""),
    "wezterm__1080p__font11__notmux__image__default__default": ("FAIL", "auto picks kitty graphics in WezTerm (not iTerm2); photo missing", "D1"),
    "wezterm__small__font8__tmux-plain__login__default__default": ("FAIL", "tmux + auto: HTML text, no Chromium", "D3"),
    "wezterm__1080p__font11__notmux__imageabs__default__fiterm2": ("PASS", "photo from history; sharp", ""),
    "nogfx__1080p__font11__notmux__text__default__default": ("FAIL", "no pixel protocol: HTML text instead of a picture", "D3"),
    "nogfx__1080p__font11__notmux__table__default__chromium": ("FAIL", "html = html.chromium forced: 'Chromium unavailable (no terminal graphics) · showing HTML text'", "D3"),
    "nogfx__small__font8__tmux-plain__image__scroll__default": ("FAIL", "HTML text", "D3"),
    "nogfx__4k__font20__notmux__login__overlay__default": ("FAIL", "HTML text", "D3"),
}
CAUSE = {
    "D1": "core/render/chromium/host.rs:89-92, :961-968",
    "D2": "tui/render_view/image/mod.rs:584-609, :658-666; graphics.rs:209-219",
    "D3": "core/render/chromium/mod.rs:243-245; core/render/mod.rs:227-229; graphics.rs:62-92",
    "D4": "image/kitty.rs:39-53; image/layer.rs:42-97",
    "D5": "image/mod.rs:509-525; image/halfblocks.rs:55-116",
    "D6": "image/sixel.rs:16-68",
    "D7": "image/mod.rs:174-187; render_view/draw.rs:691-742",
    "D8": "chromium/host.rs:787-797, :994; image/mod.rs:584-609",
    "D10": "chromium/lockdown.rs:25-28",
    "L1": "tmux 3.5a Sixel re-encoding into xterm (terminal limit, §7)",
}


def main():
    r = json.load(open(sys.argv[1]))
    order = [c["id"] for c in json.load(open(sys.argv[2]))]
    assert set(order) == set(V), set(order) ^ set(V)
    print("| # | case | verdict | what I saw | defect · suspected cause | aspect · SSIM(DPR1) · SSIM(ideal) · sharpness |")
    print("|---|---|---|---|---|---|")
    n = {"PASS": 0, "PASS*": 0, "FAIL": 0}
    for i, k in enumerate(order, 1):
        v, s, d = V[k]
        n[v] += 1
        x = r.get(k, {})
        g = x.get("geometry") or {}
        mm = x.get("metrics") or {}
        met = (f"{g.get('aspect', '-')} · {mm.get('ssim_vs_dpr1', '-')} · {mm.get('ssim_vs_ideal', '-')} · "
               f"{mm.get('sharpness_ratio', '-')}") if mm else "-"
        dc = "; ".join(f"{t} `{CAUSE[t]}`" for t in d.split(",") if t) or "-"
        print(f"| {i} | `{k}` | **{v}** | {s} | {dc} | {met} |")
    print(json.dumps(n), file=sys.stderr)


if __name__ == "__main__":
    main()

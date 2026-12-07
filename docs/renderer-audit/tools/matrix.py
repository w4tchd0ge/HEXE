#!/usr/bin/env python3
"""The pairwise case matrix (brief section Matrix). Writes JSON for audit.py.

usage: matrix.py OUT.json [--rimage PATH_TO_HEXE_WITH_render-ratatui-image] [--run2] [--run3]
       matrix.py OUT.json --run4 --rimage PATH --release PATH_TO_RELEASE_HEXE
       matrix.py OUT.json --run5 --rimage PATH --release PATH  (run 4 + ROWS5)

--run3 = --run2 + ROWS3 (tmux kitty passthrough on/off, timed shrink/grow, placeholders, ...).

--run2 appends ROWS2: the run-2 cases for settings that did not exist in run 1
(`[render.chromium] scale`, `images`, `binary`; `[render] chromium_on_halfblocks`,
`cache_mb`, `enabled`, `cell_px` minimum) and extra resize-while-shown / tab-switch
layouts (resize_grow, resize_burst, tabswitch_scrolled, tabswitch_resize,
tabswitch_rapid, font_zoom, pane_live).

Every (terminal, other dimension) pair appears at least once for the four
pixel-protocol terminals. The no-graphics terminal gets a few cases only:
Chromium needs a pixel protocol, so it never draws there (see report).
"""
import json
import os
import sys

WIN = {"small": (800, 600), "1080p": (1920, 1080), "4k": (3840, 2160)}
SET = {
    "default": {}, "vp320": {"viewport": 320}, "vp2560": {"viewport": 2560},
    "cellsmall": {"cell_px": [6, 12]}, "cellmax": {"cell_px": [64, 64]},
    "to1": {"timeout": 1}, "to30": {"timeout": 30}, "rimage": {"image_backend": "ratatui-image"},
    "fkitty": {"protocol": "kitty"}, "fsixel": {"protocol": "sixel"}, "fiterm2": {"protocol": "iterm2"},
    "fhalf": {"protocol": "halfblocks"}, "chromium": {"html_renderer": "html.chromium"},
    # run 2
    "sc1": {"scale": 1}, "sc2": {"scale": 2}, "sc3": {"scale": 3}, "scauto": {"scale": "auto"},
    "imgnone": {"images": "none"}, "imglive": {"images": "history+live-in-scope"},
    "cohf": {"chromium_on_halfblocks": False}, "cache1": {"cache_mb": 1},
    "cache1024": {"cache_mb": 1024}, "disabled": {"enabled": False},
    "binpath": {"binary": "/usr/bin/chromium"}, "binbad": {"binary": "/nonexistent/chromium"},
    "cellmin": {"cell_px": [1, 1]}, "passopt": {"passthrough_opt": True},
}
TERM_SHORT = {"kitty": "kitty", "xterm-sixel": "xterm", "foot": "foot", "wezterm": "wezterm",
              "xterm-plain": "nogfx"}

# terminal, window, font, tmux, content, layout, settings (+ joined)
ROWS = [
    ("kitty", "1080p", 11, "none", "text", "default", "default"),
    ("kitty", "small", 8, "none", "table", "pane_small", "vp320"),
    ("kitty", "4k", 20, "none", "long", "scroll", "vp2560"),
    ("kitty", "1080p", 20, "passthrough", "login", "resize_live", "fkitty"),
    ("kitty", "1080p", 8, "none", "image", "tabswitch", "cellsmall"),
    ("kitty", "small", 11, "none", "dark", "overlay", "cellmax"),
    ("kitty", "4k", 20, "none", "text", "pane_large", "to1"),
    ("kitty", "1080p", 11, "plain", "table", "scroll", "fkitty+to30"),
    ("kitty", "1080p", 11, "none", "image", "default", "rimage"),
    ("kitty", "small", 8, "passthrough", "text", "default", "default"),
    ("kitty", "1080p", 11, "none", "text", "default", "fhalf"),

    ("xterm-sixel", "1080p", 11, "none", "text", "default", "default"),
    ("xterm-sixel", "small", 11, "none", "image", "pane_large", "vp2560"),
    ("xterm-sixel", "1080p", 8, "none", "dark", "scroll", "cellsmall"),
    ("xterm-sixel", "1080p", 11, "plain", "table", "resize_live", "fsixel"),
    ("xterm-sixel", "4k", 20, "none", "login", "tabswitch", "cellmax"),
    ("xterm-sixel", "small", 8, "none", "long", "scroll", "vp320"),
    ("xterm-sixel", "1080p", 20, "none", "table", "overlay", "to30"),
    ("xterm-sixel", "4k", 20, "none", "dark", "default", "rimage"),
    ("xterm-sixel", "1080p", 8, "none", "login", "pane_small", "to1"),
    ("xterm-sixel", "small", 11, "plain", "text", "tabswitch", "default"),

    ("foot", "1080p", 11, "none", "text", "default", "default"),
    ("foot", "small", 8, "none", "login", "overlay", "cellmax"),
    ("foot", "4k", 20, "none", "image", "scroll", "vp2560"),
    ("foot", "1080p", 11, "plain", "dark", "tabswitch", "fsixel"),
    ("foot", "1080p", 20, "none", "long", "pane_large", "vp320"),
    ("foot", "small", 11, "none", "table", "resize_live", "to1"),
    ("foot", "1080p", 8, "none", "text", "pane_small", "rimage"),
    ("foot", "4k", 20, "none", "table", "default", "cellsmall"),
    ("foot", "1080p", 11, "none", "image", "resize_live", "to30"),
    ("foot", "small", 8, "plain", "long", "scroll", "default"),

    ("wezterm", "1080p", 11, "none", "text", "default", "fiterm2"),
    ("wezterm", "small", 8, "none", "dark", "pane_large", "fiterm2+vp320"),
    ("wezterm", "4k", 20, "none", "table", "scroll", "fiterm2+cellsmall"),
    ("wezterm", "1080p", 11, "passthrough", "image", "overlay", "fiterm2"),
    ("wezterm", "1080p", 20, "none", "login", "tabswitch", "fiterm2+vp2560"),
    ("wezterm", "small", 11, "none", "long", "scroll", "fiterm2+to30"),
    ("wezterm", "1080p", 8, "none", "table", "resize_live", "fiterm2+cellmax"),
    ("wezterm", "4k", 20, "none", "text", "pane_small", "fiterm2+to1"),
    ("wezterm", "1080p", 11, "none", "dark", "default", "fiterm2+rimage"),
    ("wezterm", "1080p", 11, "none", "image", "default", "default"),
    ("wezterm", "small", 8, "plain", "login", "default", "default"),

    # the image page with an absolute image URL (the root-relative one never loads)
    ("kitty", "1080p", 11, "none", "imageabs", "default", "default"),
    ("foot", "1080p", 11, "none", "imageabs", "scroll", "default"),
    ("wezterm", "1080p", 11, "none", "imageabs", "default", "fiterm2"),

    ("xterm-plain", "1080p", 11, "none", "text", "default", "default"),
    ("xterm-plain", "1080p", 11, "none", "table", "default", "chromium"),
    ("xterm-plain", "small", 8, "plain", "image", "scroll", "default"),
    ("xterm-plain", "4k", 20, "none", "login", "overlay", "default"),
]


# run 2: new settings at min/default/max and extra resize / tab-switch layouts
ROWS2 = [
    ("kitty", "4k", 20, "none", "text", "default", "sc1"),
    ("kitty", "4k", 20, "none", "text", "default", "scauto"),
    ("kitty", "4k", 20, "none", "text", "default", "sc2"),
    ("kitty", "4k", 20, "none", "text", "default", "sc3"),
    ("kitty", "1080p", 11, "none", "text", "default", "sc3"),
    ("kitty", "1080p", 11, "none", "imageabs", "default", "imgnone"),
    ("kitty", "1080p", 11, "none", "imageabs", "default", "imglive"),
    ("kitty", "1080p", 11, "none", "table", "tabswitch", "cache1"),
    ("kitty", "1080p", 11, "none", "table", "tabswitch", "cache1024"),
    ("kitty", "1080p", 11, "none", "text", "default", "cellmin"),
    ("kitty", "1080p", 11, "none", "text", "default", "binpath"),
    ("kitty", "1080p", 11, "none", "text", "default", "binbad"),
    ("kitty", "1080p", 11, "none", "text", "default", "disabled"),
    ("kitty", "1080p", 11, "passthrough", "text", "default", "rimage-pt"),
    ("kitty", "1080p", 11, "none", "text", "resize_grow", "default"),
    ("kitty", "1080p", 11, "none", "dark", "resize_burst", "default"),
    ("kitty", "1080p", 11, "none", "long", "tabswitch_scrolled", "default"),
    ("kitty", "1080p", 11, "none", "text", "font_zoom", "default"),
    ("kitty", "1080p", 11, "none", "table", "pane_live", "default"),

    ("xterm-sixel", "1080p", 20, "none", "text", "default", "sc2"),
    ("xterm-sixel", "1080p", 11, "none", "imageabs", "default", "default"),
    ("xterm-sixel", "1080p", 11, "none", "text", "default", "cellmin"),
    ("xterm-sixel", "1080p", 11, "none", "text", "resize_live", "default"),
    ("xterm-sixel", "1080p", 11, "none", "dark", "resize_burst", "default"),
    ("xterm-sixel", "1080p", 11, "none", "table", "tabswitch_resize", "default"),
    ("xterm-sixel", "1080p", 11, "none", "text", "tabswitch_rapid", "default"),
    ("xterm-sixel", "1080p", 11, "none", "table", "pane_live", "default"),

    ("foot", "1080p", 20, "none", "text", "default", "sc2"),
    ("foot", "1080p", 11, "none", "imageabs", "default", "imgnone"),
    ("foot", "1080p", 11, "none", "text", "resize_grow", "default"),
    ("foot", "1080p", 11, "none", "dark", "resize_burst", "default"),
    ("foot", "1080p", 11, "none", "table", "tabswitch", "default"),
    ("foot", "1080p", 11, "passthrough", "text", "default", "fsixel"),

    ("wezterm", "4k", 20, "none", "text", "default", "fiterm2+sc3"),
    ("wezterm", "1080p", 11, "none", "text", "default", "default"),
    ("wezterm", "1080p", 11, "none", "text", "resize_live", "fiterm2"),
    ("wezterm", "1080p", 11, "none", "long", "tabswitch_scrolled", "fiterm2"),
    ("wezterm", "1080p", 11, "none", "text", "font_zoom", "fiterm2"),
    ("wezterm", "1080p", 11, "none", "table", "tabswitch_resize", "fiterm2+cache1"),

    ("xterm-plain", "1080p", 11, "none", "text", "default", "cohf"),
    ("xterm-plain", "1080p", 11, "none", "text", "resize_live", "default"),
    ("xterm-plain", "1080p", 11, "plain", "dark", "tabswitch", "fhalf"),
    ("xterm-plain", "1080p", 11, "none", "text", "default", "fhalf+sc2"),
]
# run 3: tmux kitty with passthrough on/off (auto and forced kitty), iTerm2 under tmux, timed
# shrink/grow while shown per pixel protocol, scale per terminal, kitty_placeholders outside tmux,
# chromium_on_halfblocks true/false, the remaining keys at min/default/max, very long pages.
ROWS3 = []
for tm in ("passthrough", "plain"):
    for proto in ("default", "fkitty"):
        ROWS3 += [("kitty", "1080p", 11, tm, "text", "default", proto),
                  ("kitty", "1080p", 11, tm, "long", "scroll", proto),
                  ("kitty", "1080p", 11, tm, "text", "resize_live", proto),
                  ("kitty", "1080p", 11, tm, "table", "tabswitch", proto),
                  ("kitty", "1080p", 11, tm, "dark", "overlay", proto)]
ROWS3 += [
    ("wezterm", "1080p", 11, "passthrough", "text", "default", "default"),
    ("wezterm", "1080p", 11, "passthrough", "text", "default", "fiterm2"),
    ("wezterm", "1080p", 11, "passthrough", "long", "scroll", "fiterm2"),
    ("wezterm", "1080p", 11, "passthrough", "text", "resize_live", "fiterm2"),
    # timed shrink / grow while shown (0.1 / 0.3 / 1 s after the resize)
    ("kitty", "1080p", 11, "none", "text", "shrink_timed", "default"),
    ("kitty", "1080p", 11, "none", "text", "grow_timed", "default"),
    ("kitty", "1080p", 11, "passthrough", "text", "shrink_timed", "default"),
    ("kitty", "1080p", 11, "passthrough", "text", "grow_timed", "default"),
    ("kitty", "1080p", 11, "none", "text", "shrink_timed", "kph"),
    ("kitty", "1080p", 11, "none", "text", "grow_timed", "kph"),
    ("xterm-sixel", "1080p", 11, "none", "text", "shrink_timed", "default"),
    ("xterm-sixel", "1080p", 11, "none", "text", "grow_timed", "default"),
    ("foot", "1080p", 11, "none", "text", "shrink_timed", "default"),
    ("foot", "1080p", 11, "none", "text", "grow_timed", "default"),
    ("wezterm", "1080p", 11, "none", "text", "shrink_timed", "fiterm2"),
    ("wezterm", "1080p", 11, "none", "text", "grow_timed", "fiterm2"),
    # [render.chromium] scale on the other terminals
    ("xterm-sixel", "4k", 20, "none", "text", "default", "scauto"),
    ("xterm-sixel", "4k", 20, "none", "text", "default", "sc1"),
    ("xterm-sixel", "4k", 20, "none", "text", "default", "sc3"),
    ("wezterm", "4k", 20, "none", "text", "default", "fiterm2+scauto"),
    ("wezterm", "4k", 20, "none", "text", "default", "fiterm2+sc2"),
    ("foot", "1080p", 20, "none", "text", "default", "scauto"),
    ("foot", "1080p", 20, "none", "text", "default", "sc3"),
    ("kitty", "1080p", 11, "none", "text", "default", "sc1"),
    ("kitty", "1080p", 11, "none", "text", "default", "sc2"),
    # [render] kitty_placeholders = true outside tmux (and its default false explicitly)
    ("kitty", "1080p", 11, "none", "text", "default", "kph"),
    ("kitty", "1080p", 11, "none", "text", "default", "kphoff"),
    ("kitty", "1080p", 11, "none", "long", "scroll", "kph"),
    ("kitty", "1080p", 11, "none", "table", "tabswitch", "kph"),
    ("kitty", "1080p", 11, "none", "dark", "overlay", "kph"),
    ("kitty", "4k", 20, "none", "text", "default", "kph"),
    ("xterm-sixel", "1080p", 11, "none", "text", "default", "kph"),
    # [render] chromium_on_halfblocks true / false
    ("xterm-plain", "1080p", 11, "none", "text", "default", "cohtrue"),
    ("kitty", "1080p", 11, "none", "text", "default", "fhalf+cohf"),
    ("kitty", "1080p", 11, "none", "text", "default", "fhalf+cohtrue"),
    # remaining keys at min / default / max
    ("kitty", "1080p", 11, "none", "table", "tabswitch", "cache128"),
    ("xterm-sixel", "1080p", 11, "none", "table", "tabswitch", "cache1"),
    ("kitty", "1080p", 11, "none", "text", "default", "to10"),
    ("kitty", "1080p", 11, "none", "text", "default", "vpauto"),
    ("kitty", "1080p", 11, "none", "text", "default", "cellmax"),
    ("kitty", "1080p", 11, "none", "text", "default", "enabledtrue"),
    ("kitty", "1080p", 11, "none", "imageabs", "default", "imghist"),
    ("kitty", "1080p", 11, "passthrough", "text", "default", "fkitty+passopt"),
    ("foot", "1080p", 11, "plain", "text", "default", "fsixel"),
    # very long page: how far is it captured, is there a notice
    ("kitty", "1080p", 11, "none", "long", "scroll", "default"),
    ("kitty", "1080p", 11, "none", "long", "scroll", "vp2560"),
    ("kitty", "1080p", 11, "none", "long", "scroll", "sc2"),
    ("xterm-sixel", "1080p", 11, "none", "long", "scroll", "vp2560"),
]
SET.update({"kph": {"kitty_placeholders": True}, "kphoff": {"kitty_placeholders": False},
            "cohtrue": {"chromium_on_halfblocks": True}, "cache128": {"cache_mb": 128},
            "to10": {"timeout": 10}, "vpauto": {"viewport": "auto"},
            "enabledtrue": {"enabled": True}, "imghist": {"images": "history-only"}})
SET["rimage-pt"] = {"image_backend": "ratatui-image", "passthrough_opt": True, "protocol": "kitty"}


# run 4: tmux with every outer terminal under protocol auto (passthrough on / off); Sixel long
# pages under tmux; large pictures shrinking while shown; timed scroll at viewport 2560 and
# scale 2; a terminal started from a tmux pane that does not run tmux itself (TMUX inherited).
ROWS4 = []
for term in ("kitty", "wezterm", "foot", "xterm-sixel", "xterm-plain"):
    for tm in ("passthrough", "plain"):
        ROWS4.append((term, "1080p", 11, tm, "text", "default", "default"))
for term in ("foot", "xterm-sixel"):
    for tm in ("passthrough", "plain"):
        ROWS4.append((term, "1080p", 11, tm, "long", "scroll", "default"))
ROWS4 += [
    ("kitty", "4k", 20, "none", "text", "shrink_timed", "default"),
    ("kitty", "4k", 20, "none", "long", "shrink_timed", "sc2"),
    ("kitty", "4k", 20, "none", "text", "grow_timed", "default"),
    ("xterm-sixel", "4k", 20, "none", "text", "shrink_timed", "default"),
    ("xterm-sixel", "4k", 20, "none", "long", "shrink_timed", "sc2"),
    ("foot", "4k", 20, "none", "text", "shrink_timed", "default"),
    ("wezterm", "4k", 20, "none", "text", "shrink_timed", "fiterm2"),
]
for term, sets in (("kitty", "default"), ("xterm-sixel", "default"), ("wezterm", "fiterm2"),
                   ("foot", "default")):
    for extra in ("vp2560", "sc2"):
        ROWS4.append((term, "1080p", 11, "none", "long", "scroll_timed",
                      extra if sets == "default" else sets + "+" + extra))
ROWS4.append(("kitty", "4k", 20, "none", "long", "scroll_timed", "sc2"))
# "tmuxenv": TMUX / TMUX_PANE / TERM_PROGRAM=tmux inherited, no tmux running
ROWS4 += [("kitty", "1080p", 11, "tmuxenv", "text", "default", "default"),
          ("kitty", "1080p", 11, "tmuxenv", "long", "scroll", "default"),
          ("wezterm", "1080p", 11, "tmuxenv", "text", "default", "default"),
          ("xterm-sixel", "1080p", 11, "tmuxenv", "text", "default", "default"),
          ("foot", "1080p", 11, "tmuxenv", "text", "default", "default")]
TIMING_LAYOUTS = {"scroll", "scroll_timed", "tabswitch", "tabswitch_scrolled", "tabswitch_resize",
                  "tabswitch_rapid", "resize_live", "resize_grow", "resize_burst", "pane_live",
                  "pane_small", "pane_large", "shrink_timed", "grow_timed", "font_zoom"}


def build4(rimage_bin, release_bin):
    """Run 4: the run-3 cases (same ids), ROWS4, then a release-binary copy (`__rel`) of every
    timing-sensitive case (no release build of the ratatui-image backend: those stay debug)."""
    base = build(rimage_bin, True, True)
    seen = {c["id"] for c in base}
    extra = []
    for row in ROWS4:
        term, win, font, tmux, content, layout, sets = row
        c = build_rows([(term, win, font, "none" if tmux == "tmuxenv" else tmux, content, layout, sets)],
                       rimage_bin)[0]
        if tmux == "tmuxenv":
            c["id"] = c["id"].replace("__notmux__", "__tmuxenv__")
            c["fake_tmux_env"] = True
        if c["id"] not in seen:
            seen.add(c["id"])
            extra.append(c)
    out = base + extra
    rel = []
    for c in out:
        if c["layout"] in TIMING_LAYOUTS and not c.get("hexe_bin"):
            r = json.loads(json.dumps(c))
            r["id"] = c["id"] + "__rel"
            r["hexe_bin"] = release_bin
            rel.append(r)
    return out + rel


# run 5: new weak spots. Cell-size change in every pixel terminal (zoom in, and in + out),
# 5 resizes in ~1 s, a tab switch while the render is pending, an overlay opened during a
# resize, the narrowest / widest pane HEXE allows (it refuses < 60x16 cells, so 20 cols cannot
# be reached: 60-col window and the minimum split pane instead; 4K font 8 + pane grown for
# > 300 cols), pages without a background and wider than the viewport, cache_mb = 1 while
# scrolling, TMUX inherited pointing at a dead socket, scroll before the first picture, a fast
# wheel burst, render.toggle x4.
WIN["narrow"] = (560, 900)
SET.update({"vp2560c": {"viewport": 2560}, "cellsmall2": {"cell_px": [6, 12]}})
ROWS5 = [
    ("xterm-sixel", "1080p", 11, "none", "text", "font_zoom", "default"),
    ("foot", "1080p", 11, "none", "text", "font_zoom", "default"),
    ("kitty", "1080p", 11, "none", "text", "font_zoom_inout", "default"),
    ("wezterm", "1080p", 11, "none", "text", "font_zoom_inout", "fiterm2"),
    ("xterm-sixel", "1080p", 11, "none", "text", "font_zoom_inout", "default"),
    ("foot", "1080p", 11, "none", "text", "font_zoom_inout", "default"),
    ("kitty", "4k", 20, "none", "text", "font_zoom_inout", "default"),
    ("kitty", "1080p", 11, "none", "text", "resize_rapid5", "default"),
    ("xterm-sixel", "1080p", 11, "none", "text", "resize_rapid5", "default"),
    ("wezterm", "1080p", 11, "none", "text", "resize_rapid5", "fiterm2"),
    ("foot", "1080p", 11, "none", "text", "resize_rapid5", "default"),
    ("kitty", "1080p", 11, "passthrough", "text", "resize_rapid5", "default"),
    ("kitty", "1080p", 11, "none", "text", "resize_rapid5", "rimage"),
    ("kitty", "1080p", 11, "none", "table", "tabswitch_pending", "default"),
    ("xterm-sixel", "1080p", 11, "none", "table", "tabswitch_pending", "default"),
    ("wezterm", "1080p", 11, "none", "table", "tabswitch_pending", "fiterm2"),
    ("foot", "1080p", 11, "none", "table", "tabswitch_pending", "default"),
    ("kitty", "1080p", 11, "passthrough", "table", "tabswitch_pending", "default"),
    ("kitty", "1080p", 11, "none", "dark", "overlay_resize", "default"),
    ("xterm-sixel", "1080p", 11, "none", "dark", "overlay_resize", "default"),
    ("wezterm", "1080p", 11, "none", "dark", "overlay_resize", "fiterm2"),
    ("foot", "1080p", 11, "none", "dark", "overlay_resize", "default"),
    ("kitty", "narrow", 11, "none", "text", "default", "default"),
    ("xterm-sixel", "narrow", 11, "none", "text", "default", "default"),
    ("wezterm", "narrow", 11, "none", "text", "default", "fiterm2"),
    ("kitty", "narrow", 11, "none", "text", "default", "cellsmall2"),
    ("kitty", "1080p", 11, "none", "text", "pane_min", "default"),
    ("xterm-sixel", "1080p", 11, "none", "text", "pane_min", "default"),
    ("wezterm", "1080p", 11, "none", "text", "pane_min", "fiterm2"),
    ("kitty", "4k", 8, "none", "table", "pane_max", "default"),
    ("xterm-sixel", "4k", 8, "none", "table", "pane_max", "default"),
    ("wezterm", "4k", 8, "none", "table", "pane_max", "fiterm2"),
    ("foot", "4k", 8, "none", "table", "pane_max", "default"),
    ("kitty", "1080p", 11, "none", "transparent", "default", "default"),
    ("xterm-sixel", "1080p", 11, "none", "transparent", "default", "default"),
    ("wezterm", "1080p", 11, "none", "transparent", "default", "fiterm2"),
    ("foot", "1080p", 11, "none", "transparent", "default", "default"),
    ("xterm-plain", "1080p", 11, "none", "transparent", "default", "cohtrue"),
    ("kitty", "1080p", 11, "none", "wide", "default", "default"),
    ("xterm-sixel", "1080p", 11, "none", "wide", "default", "default"),
    ("wezterm", "1080p", 11, "none", "wide", "default", "fiterm2"),
    ("foot", "1080p", 11, "none", "wide", "hscroll", "default"),
    ("kitty", "1080p", 11, "none", "wide", "hscroll", "default"),
    ("kitty", "1080p", 11, "none", "long", "scroll_timed", "cache1"),
    ("xterm-sixel", "1080p", 11, "none", "long", "scroll_timed", "cache1"),
    ("wezterm", "1080p", 11, "none", "long", "scroll_timed", "fiterm2+cache1"),
    ("foot", "1080p", 11, "none", "long", "scroll_timed", "cache1"),
    ("kitty", "1080p", 11, "tmuxdead", "text", "default", "default"),
    ("xterm-sixel", "1080p", 11, "tmuxdead", "text", "default", "default"),
    ("wezterm", "1080p", 11, "tmuxdead", "text", "default", "default"),
    ("foot", "1080p", 11, "tmuxdead", "text", "default", "default"),
    ("kitty", "1080p", 11, "none", "long", "scroll_pending", "default"),
    ("xterm-sixel", "1080p", 11, "none", "long", "scroll_pending", "default"),
    ("wezterm", "1080p", 11, "none", "long", "scroll_pending", "fiterm2"),
    ("kitty", "1080p", 11, "none", "long", "wheel_fast", "default"),
    ("xterm-sixel", "1080p", 11, "none", "long", "wheel_fast", "default"),
    ("wezterm", "1080p", 11, "none", "long", "wheel_fast", "fiterm2"),
    ("kitty", "1080p", 11, "none", "text", "toggle_rapid", "default"),
    ("xterm-sixel", "1080p", 11, "none", "text", "toggle_rapid", "default"),
    ("wezterm", "1080p", 11, "none", "text", "toggle_rapid", "fiterm2"),
]
TIMING_LAYOUTS |= {"font_zoom_inout", "resize_rapid5", "tabswitch_pending", "overlay_resize",
                   "pane_min", "pane_max", "scroll_pending", "wheel_fast", "toggle_rapid", "hscroll"}


def build5(rimage_bin, release_bin):
    """Run 5: run 4's cases (same ids, same __rel copies), then ROWS5 and their __rel copies."""
    base = build4(rimage_bin, release_bin)
    seen = {c["id"] for c in base}
    extra = []
    for term, win, font, tmux, content, layout, sets in ROWS5:
        fake = tmux in ("tmuxenv", "tmuxdead")
        c = build_rows([(term, win, font, "none" if fake else tmux, content, layout, sets)], rimage_bin)[0]
        if fake:
            c["id"] = c["id"].replace("__notmux__", f"__{tmux}__")
            c["fake_tmux_env"] = "dead" if tmux == "tmuxdead" else True
        if c["id"] not in seen:
            seen.add(c["id"])
            extra.append(c)
    rel = []
    for c in extra:
        if c["layout"] in TIMING_LAYOUTS and not c.get("hexe_bin"):
            r = json.loads(json.dumps(c))
            r["id"] = c["id"] + "__rel"
            r["hexe_bin"] = release_bin
            rel.append(r)
    return base + extra + rel


# run 6 (final): sideways panning of pages 3000 / 20 000 CSS px wide in every pixel terminal
# (keys, edges, horizontal wheel, Shift+wheel), a page wide AND long, panning while the re-render
# after a resize is pending, panning under tmux (kitty placeholders, Sixel, iTerm2), font zoom on a
# wide page, pan / scroll keys pressed before the first picture.
ROWS6 = []
for term, sets in (("kitty", "default"), ("xterm-sixel", "default"), ("foot", "default"),
                   ("wezterm", "fiterm2")):
    for page in ("wide3k", "wide20k"):
        ROWS6.append((term, "1080p", 11, "none", page, "pan", sets))
    ROWS6 += [(term, "1080p", 11, "none", "wide3k", "pan_resize", sets),
              (term, "1080p", 11, "none", "wide3k", "pan_pending", sets),
              (term, "1080p", 11, "none", "wide3k", "font_zoom_inout", sets),
              (term, "1080p", 11, "passthrough", "wide3k", "pan", sets)]
ROWS6 += [
    ("kitty", "1080p", 11, "none", "widelong", "pan_scroll", "default"),
    ("xterm-sixel", "1080p", 11, "none", "widelong", "pan_scroll", "default"),
    ("wezterm", "1080p", 11, "none", "widelong", "pan_scroll", "fiterm2"),
    ("foot", "1080p", 11, "none", "widelong", "pan_scroll", "default"),
    ("kitty", "4k", 20, "none", "wide20k", "pan", "default"),
    ("kitty", "1080p", 11, "passthrough", "wide20k", "pan", "kph"),
    ("kitty", "1080p", 11, "plain", "wide3k", "pan", "default"),
    ("foot", "1080p", 11, "none", "long", "scroll_pending", "default"),
    ("kitty", "1080p", 11, "passthrough", "long", "scroll_pending", "default"),
    ("kitty", "1080p", 11, "none", "wide3k", "pan", "sc2"),
]
TIMING_LAYOUTS |= {"pan", "pan_scroll", "pan_resize", "pan_pending"}


def build6(rimage_bin, release_bin, rep_ids=()):
    """Run 6: run 5's cases (same ids, same __rel copies), the run-5 repeat cases (`__repN`),
    ROWS6 and their __rel copies."""
    base = build5(rimage_bin, release_bin)
    byid = {c["id"]: c for c in base}
    seen = set(byid)
    reps = []
    for rid in rep_ids:
        root, n = rid.rsplit("__rep", 1)
        if root in byid:
            r = json.loads(json.dumps(byid[root]))
            r["id"] = rid
            reps.append(r)
            seen.add(rid)
    extra = []
    for term, win, font, tmux, content, layout, sets in ROWS6:
        c = build_rows([(term, win, font, tmux, content, layout, sets)], rimage_bin)[0]
        if c["id"] not in seen:
            seen.add(c["id"])
            extra.append(c)
    rel = []
    for c in extra:
        if c["layout"] in TIMING_LAYOUTS and not c.get("hexe_bin"):
            r = json.loads(json.dumps(c))
            r["id"] = c["id"] + "__rel"
            r["hexe_bin"] = release_bin
            rel.append(r)
    return base + reps + extra + rel


def build(rimage_bin=None, run2=False, run3=False):
    return build_rows(ROWS + (ROWS2 if run2 else []) + (ROWS3 if run3 else []), rimage_bin)


def build_rows(rows, rimage_bin=None):
    cases = []
    for term, win, font, tmux, content, layout, sets in rows:
        settings = {}
        for k in sets.split("+"):
            settings.update(SET[k])
        cid = (f"{TERM_SHORT[term]}__{win}__font{font}__{'notmux' if tmux == 'none' else 'tmux-' + tmux}"
               f"__{content}__{layout}__{sets.replace('+', '-')}")
        c = {"id": cid, "terminal": term, "tmux": tmux, "font": font, "screen": list(WIN[win]),
             "content": content, "layout": layout, "settings": settings}
        if settings.get("image_backend") == "ratatui-image":
            c["hexe_bin"] = rimage_bin
        if layout in ("resize_grow", "grow_timed"):  # start at 70 % and grow to the full screen while shown
            W, H = WIN[win]
            c["win"] = [int(W * 0.7), int(H * 0.7)]
            c["grow_to"] = [W, H]
            if term == "foot":  # sway: the output is the window
                c["screen"] = c["win"]
        cases.append(c)
    return cases


def main():
    out = sys.argv[1]
    rb = sys.argv[sys.argv.index("--rimage") + 1] if "--rimage" in sys.argv else None
    if "--run6" in sys.argv:
        rel = sys.argv[sys.argv.index("--release") + 1]
        reps = []
        if "--reps" in sys.argv:  # file with the run-5 repeat ids (`<id>__repN`)
            reps = [ln.strip() for ln in open(sys.argv[sys.argv.index("--reps") + 1]) if "__rep" in ln]
        cases = build6(rb and os.path.abspath(rb), os.path.abspath(rel), reps)
    elif "--run5" in sys.argv:
        rel = sys.argv[sys.argv.index("--release") + 1]
        cases = build5(rb and os.path.abspath(rb), os.path.abspath(rel))
    elif "--run4" in sys.argv:
        rel = sys.argv[sys.argv.index("--release") + 1]
        cases = build4(rb and os.path.abspath(rb), os.path.abspath(rel))
    else:
        cases = build(rb and os.path.abspath(rb), "--run2" in sys.argv or "--run3" in sys.argv,
                      "--run3" in sys.argv)
    with open(out, "w") as fh:
        json.dump(cases, fh, indent=1)
    print(len(cases), "cases ->", out)


if __name__ == "__main__":
    main()

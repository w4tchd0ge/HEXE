#!/usr/bin/env python3
"""Run-5 verdicts, written from the screenshots (grids / contact sheets viewed case by case)
BEFORE run 4's per-case verdicts were opened. Output: verdicts.txt  id|verdict|what I saw|defect

usage (from run-5/): python3 -I make_verdicts.py > verdicts.txt
Rules first (by layout / setting), then per-case overrides for what the shots showed.
"""
import json

cases = [c["id"] for c in json.load(open("matrix.json"))]
cases += [c for c in ("wezterm__1080p__font11__notmux__text__font_zoom__fiterm2__rel__rep1",
                      "wezterm__1080p__font11__notmux__text__font_zoom__fiterm2__rel__rep2",
                      "wezterm__1080p__font11__notmux__text__font_zoom__fiterm2__rel__rep3",
                      "kitty__1080p__font11__tmux-passthrough__text__resize_live__default__rep1",
                      "kitty__1080p__font11__tmux-passthrough__text__resize_live__default__rep2",
                      "kitty__1080p__font11__tmux-passthrough__text__resize_live__default__rep3")]

SAW = {
    "default": "crisp, aspect 1.0, matches the DPR-1 truth",
    "pane_small": "pane resized small: picture crisp in the new rect",
    "pane_large": "pane resized large: picture crisp, refit to the new width",
    "pane_live": "pane shrunk while shown: old picture cropped to the pane, then crisp refit",
    "pane_min": "split pane at its minimum (~74 cols): crisp refit, no stale pixels",
    "pane_max": "pane grown to 380+ cols on 4K: crisp, viewport clamped at 2560 px",
    "resize_live": "window shrunk while shown: old picture cropped to the pane, settles crisp at the new width",
    "resize_grow": "window grown while shown: settles crisp at the new width",
    "resize_burst": "4 resizes: settles crisp, identical to before",
    "resize_rapid5": "5 resizes in ~1 s: final by the 1 s shot, crisp, identical to before",
    "shrink_timed": "shrink: old picture cropped inside the pane at 0.1/0.3 s, crisp new fit by 1 s",
    "grow_timed": "grow: old picture inside the pane, full width by 1 s, crisp",
    "tabswitch": "away and back: picture back crisp at 0.3 s, identical to before",
    "tabswitch_scrolled": "away and back while scrolled: same scroll position, crisp at 0.3 s",
    "tabswitch_resize": "resized while away: back shows the refit picture, crisp",
    "tabswitch_rapid": "4 quick switches: back crisp at 0.3 s, identical",
    "tabswitch_pending": "switched away 0.2 s after render.toggle: on return the render starts again ('Rendering… 0s'), picture after ~1 s (release) / ~2 s (debug)",
    "overlay": "palette over a dimmed stand-in, picture back crisp at 0.3 s after Esc",
    "overlay_resize": "palette opened during a resize: palette on top, no picture over it; picture crisp 0.3 s after Esc",
    "scroll": "PgDn / End / Home: right section shown, crisp; back at the top identical",
    "scroll_timed": "PgDn, End, Home, wheel: one frame per step (no blink, no half blocks), right section",
    "scroll_pending": "PgDn x2 sent before the first picture: ignored, picture opens at the top (crisp)",
    "wheel_fast": "30 wheel notches down then up: lands, back at the top identical, crisp",
    "toggle_rapid": "render.toggle x4: picture back crisp at 0.3 s, identical",
    "font_zoom": "cell size changed while shown: re-measured, crisp re-render at the new cell size",
    "font_zoom_inout": "zoom in then out: re-measured both ways, back identical to before",
    "hscroll": "page wider than the viewport: right part cut, Right/Left keys do nothing, no notice",
}


def verdict(cid):
    p = cid.split("__")
    term, layout, sets = p[0], p[5], p[6]
    rel = "__rel" in cid
    saw, v, d = SAW.get(layout, "crisp"), "PASS", "-"
    if term == "nogfx" or "fhalf" in sets:
        if "cohf" in sets:
            return "PASS", "Chromium off on half blocks: text renderer as configured", "-"
        return "FAIL*", "half blocks by design (no pixel protocol): blurred text", "-"
    if term == "kitty" and "tmux-plain" in cid:
        return "FAIL*", "kitty in tmux without allow-passthrough: half blocks + footer reason", "-"
    if sets == "binbad":
        return "PASS", "Chromium missing: text view with a notice", "-"
    if sets == "disabled":
        return "PASS", "renderer disabled: raw view", "-"
    if "vp2560" in sets and layout in ("default", "tabswitch", "scroll", "pane_large"):
        saw += "; 2560 px page shrunk into the pane: small text by the setting"
    if "vp320" in sets:
        saw += "; 320 px page at 1:1 (not stretched)"
    if p[4] == "wide":
        return "FAIL", ("page wider than the viewport: captured only to the viewport width, the rest is "
                        "unreachable and no notice says so" + ("; Right/Left keys do nothing" if layout == "hscroll" else "")), "R5-1"
    if layout == "tabswitch_pending":
        return "PASS*", saw, "R5-3"
    if layout == "scroll_pending":
        return "PASS*", saw, "R5-4"
    if p[4] == "transparent":
        saw = "no page background: white like Chromium's own default (truth), rgba panels and alpha text right"
    if "tmuxdead" in cid or "tmuxenv" in cid:
        saw += "; TMUX inherited (" + ("dead socket" if "tmuxdead" in cid else "no socket") + "): tmux=false, own protocol"
    if p[1] == "narrow":
        saw = "60-col window (HEXE's minimum; 20 cols cannot be reached: 'needs at least 60x16'): stacked layout, crisp"
    if layout == "overlay" and ("tmux-passthrough" in cid or sets == "kph"):
        saw = "palette over the crisp placeholder picture (clipped), back crisp after Esc"
    return v, saw, d


OVR = {
    "wezterm__1080p__font11__notmux__text__font_zoom__fiterm2__rel": (
        "FAIL", "font zoom: a one-row strip of the pre-zoom picture ('4. More body') stays over the bottom key-hint row, still there in the settled shot", "R5-2"),
    "wezterm__1080p__font11__notmux__text__font_zoom__fiterm2__rel__rep1": (
        "FAIL", "repeat 1: same stale strip over the key-hint row (during and settled)", "R5-2"),
    "wezterm__1080p__font11__notmux__text__font_zoom__fiterm2__rel__rep2": ("PASS", "repeat 2: clean", "-"),
    "wezterm__1080p__font11__notmux__text__font_zoom__fiterm2__rel__rep3": ("PASS", "repeat 3: clean", "-"),
    "kitty__1080p__font11__tmux-passthrough__text__resize_live__default": (
        "PASS*", "debug only: the 0.4 s shot is torn (top kitty placeholder picture, lower half half blocks); settles crisp; release and 3 debug repeats clean", "R5-D2"),
    "xterm__4k__font20__notmux__text__shrink_timed__default": (
        "PASS*", "debug only: pane blank (no picture) in the 0.1-0.6 s shot, crisp from 0.6 s; release crisp throughout", "R5-D1"),
    "wezterm__4k__font20__notmux__text__shrink_timed__fiterm2": (
        "PASS*", "debug only: pane blank in the 0.1-0.7 s shot, crisp from 0.74 s; release keeps the old picture", "R5-D1"),
    "wezterm__4k__font20__notmux__text__shrink_timed__fiterm2__rel": (
        "PASS", "0.1-0.8 s shot is WezTerm's own reflow (content shifted up, no UI) before HEXE redraws; crisp from 0.8 s", "-"),
    "kitty__4k__font20__notmux__text__shrink_timed__default__rel": (
        "PASS", "0.1 s shot is kitty's own torn resize frame (stripes); crisp cropped picture after", "-"),
    "kitty__4k__font20__notmux__text__grow_timed__default": (
        "PASS*", "4K grow: old narrow picture (1184 px) left in the wider pane until ~2.4 s, then crisp full width", "R5-6"),
    "kitty__4k__font20__notmux__text__grow_timed__default__rel": (
        "PASS*", "4K grow: old narrow picture in the wider pane at 1 s, full width at 2.4 s (release)", "R5-6"),
    "foot__1080p__font11__notmux__text__font_zoom__default": (
        "PASS*", "sway scale 2: blurred half-block stand-in with 'Rendering… 0s' at 0.4-1 s, then crisp at the new cell size", "R5-5"),
    "foot__1080p__font11__notmux__text__font_zoom__default__rel": (
        "PASS*", "sway scale 2: blurred half-block stand-in at 0.4 s, crisp by 1 s (release)", "R5-5"),
    "foot__1080p__font11__notmux__text__font_zoom_inout__default": (
        "PASS*", "scale 2 then 1: half-block stand-in after each change, oversized old picture at 0.4 s after zoom-out; settles identical", "R5-5"),
    "foot__1080p__font11__notmux__text__font_zoom_inout__default__rel": (
        "PASS*", "scale 2 then 1: half-block stand-in at 0.4 s after zoom-in; settles identical (release)", "R5-5"),
    "xterm__1080p__font11__notmux__text__font_zoom__default": (
        "PASS*", "debug: blurred half-block stand-in for ~1 s after the zoom; then cell (13,25) re-measured, crisp 1:1", "R5-5"),
    "xterm__1080p__font11__notmux__text__font_zoom_inout__default": (
        "PASS*", "debug: half-block stand-in ~1 s after zoom-in and zoom-out; settles identical", "R5-5"),
}

for cid in cases:
    v, saw, d = OVR.get(cid) or verdict(cid)
    print(f"{cid}|{v}|{saw}|{d}")

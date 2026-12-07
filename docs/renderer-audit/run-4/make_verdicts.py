#!/usr/bin/env python3
"""Run-4 verdicts, as judged by eye (grids/sheets of every step shot), written as data.

usage (from run-4/): python3 -I make_verdicts.py > verdicts.txt
Lines: id|verdict|what I saw|run-4 defect ids|vs run 3
Rules first (classes of cases that looked the same), then per-case overrides.
`vs run 3` was filled after the verdicts, from run-3/report.md §3 (verdict column only).
"""
import json

m = json.load(open("matrix.json"))
r3 = json.load(open("run3_verdicts.json"))  # id -> [verdict, defect]

BY_DESIGN_HB = "half blocks by design (no pixel protocol reaches the terminal); footer names it"


def rule(c):
    cid, s, lay = c["id"], c.get("settings", {}), c["layout"]
    base = cid[:-5] if cid.endswith("__rel") else cid
    if s.get("chromium_on_halfblocks") is False:
        return ("PASS", "chromium_on_halfblocks=false: HTML text view, no picture (as configured)", "-")
    if cid.startswith("nogfx__") or s.get("protocol") == "halfblocks":
        return ("FAIL*", BY_DESIGN_HB, "-")
    if c["terminal"] == "kitty" and c.get("tmux") == "plain":
        return ("FAIL*", "kitty under tmux with allow-passthrough off: half blocks, footer "
                "`halfblocks · tmux passthrough off`", "-")
    if base.endswith("__binbad"):
        return ("PASS", "no Chromium: HTML text with `Chromium unavailable (/nonexistent/chromium not found)`", "-")
    if base.endswith("__disabled"):
        return ("PASS", "[render] enabled=false: raw response, no render view (as configured)", "-")
    if lay == "overlay":
        if c["terminal"] == "kitty" and (c.get("tmux") == "passthrough" or "kph" in base):
            return ("PASS", "palette clips the placeholder picture (crisp, not dimmed); restored at 0.3 s", "-")
        return ("PASS*", "while the palette is open the picture is a dimmed half-block copy; crisp again 0.3 s "
                "after Esc", "R3")
    what = {
        "default": "crisp, aspect 1.0, matches the DPR-1 truth",
        "scroll": "PgDn/End/Home move the page; picture crisp at every step; footer intact",
        "scroll_timed": "PgDn, End, Home, wheel: each step lands crisp, one changed frame (no spinner)",
        "tabswitch": "away and back: picture back crisp at 0.3 s, identical to before",
        "tabswitch_scrolled": "scrolled position kept after the tab switch, crisp at 0.3 s",
        "tabswitch_resize": "resized while away: new size crisp at 0.3 s after return",
        "tabswitch_rapid": "4 rapid switches: picture identical after return",
        "resize_live": "old picture kept cropped during the resize, settles to the new width",
        "resize_grow": "grow while shown: old picture kept, new width settles",
        "resize_burst": "4 resizes in 1 s: identical picture after return, nothing stale",
        "pane_live": "pane shrunk live: old picture cropped, then re-render; crisp",
        "pane_small": "pane resized small: picture crisp in the new rect",
        "pane_large": "pane resized large: picture crisp in the new rect",
        "font_zoom": "font zoom while shown: re-measured cell, picture crisp",
        "shrink_timed": "0.1/0.3/1 s after shrink: old picture cropped (crisp), new render by 1 s",
        "grow_timed": "0.1/0.3/1 s after grow: old picture kept, full-width render by 1 s",
    }[lay]
    return ("PASS", what, "-")


OVR = {
    # ---- R4-1: large picture shrink -> blurred half-block frame (Sixel > 2 MiB, iTerm2 > 1 Mpx)
    "xterm__4k__font20__notmux__text__shrink_timed__default":
        ("FAIL", "0.1 s shot (taken 0.10-0.24 s): blurred half blocks in place of the picture; 0.3 s old picture "
                 "cropped crisp; new render by 1 s", "R4-1"),
    "wezterm__4k__font20__notmux__text__shrink_timed__fiterm2":
        ("FAIL", "0.1 s shot (0.10-0.75 s): blurred half blocks; 0.3 s / 1 s crisp", "R4-1"),
    "kitty__4k__font20__notmux__text__shrink_timed__default":
        ("PASS", "0.1 s shot: kitty's own torn resize frame (stripes over the whole window, terminal); 0.3 s old "
                 "picture cropped crisp", "-"),
    "kitty__4k__font20__notmux__long__shrink_timed__sc2":
        ("PASS", "0.1 s shot (0.1-0.7 s): kitty's torn resize frame (terminal); 0.3 s crisp", "-"),
    "kitty__4k__font20__notmux__text__grow_timed__default":
        ("PASS*", "0.3 s and 1 s: old narrow picture, blank strip to the right; full width at ~2.2 s", "S6"),
    "kitty__1080p__font11__tmux-passthrough__text__grow_timed__default":
        ("PASS*", "debug only: 1 s shot = new placeholder picture half drawn (top crisp, lower part blurred half "
                  "blocks); settles 1.5 s. Release clean", "R4-7"),
    "kitty__1080p__font11__tmux-passthrough__text__shrink_timed__default":
        ("PASS*", "debug: first pass (3 jobs) showed a blurred half-block frame at 0.3 s; rerun at 1 job clean. "
                  "Release clean", "R4-7"),
    "xterm__1080p__font11__notmux__text__grow_timed__default":
        ("PASS*", "debug: 1 s shot still the old narrow picture (final at 1.6 s). Release full width by 1 s", "S6"),
    # ---- R4-2: foot Sixel live resize -> pink block beside the stale picture
    "foot__small__font11__notmux__table__resize_live__to1":
        ("PASS*", "during (0.4 s): old 387 px picture plus a flat light-pink (255,201,255) block filling the rest "
                  "of the wider pane; settles crisp", "R4-2"),
    # ---- R4-3: Sixel scroll -> one blurred half-block frame on xterm
    "xterm__1080p__font11__notmux__long__scroll_timed__vp2560":
        ("PASS*", "every step lands crisp in 0.3-0.4 s (release); the first changed frame after PgDn/End is blurred "
                  "half blocks for one capture (~0.1-0.2 s)", "R4-3"),
    "xterm__1080p__font11__notmux__long__scroll_timed__sc2":
        ("PASS*", "steps crisp in ~0.3 s (release); End/Home first frame = blurred half blocks for one capture",
         "R4-3"),
    # ---- R4-4: Sixel in tmux, black strip at the bottom of the picture
    "foot__small__font8__tmux-plain__long__scroll__default":
        ("PASS*", "auto picks Sixel inside tmux (footer `sixel`); crisp, scroll/End work; 3 px black strip between "
                  "picture and footer", "R4-4"),
    "wezterm__small__font8__tmux-plain__login__default__default":
        ("PASS*", "auto picks Sixel through tmux; crisp; 4 px black strip between picture and footer", "R4-4"),
    # ---- R4-5: inherited $TMUX
    "foot__1080p__font11__tmuxenv__text__default__default":
        ("PASS*", "picture crisp, but log `tmux=true` without any tmux ($TMUX inherited); kitty/WezTerm/xterm say "
                  "tmux=false", "R4-5"),
    # ---- R4-6: iTerm2 picture over the footer after font zoom (debug)
    "wezterm__1080p__font11__notmux__text__font_zoom__fiterm2":
        ("PASS*", "debug: during and in the final shot the picture runs one row past the pane, the pane footer is "
                  "drawn inside the picture and `4. More body` covers the status bar. Release clean", "R4-6"),
    "wezterm__1080p__font11__notmux__table__tabswitch_resize__fiterm2-cache1":
        ("PASS*", "debug: back-0.3s is a blurred half-block frame (cache 1 MiB); release crisp at 0.3 s", "R4-7"),
    # ---- known / same as run 3
    "kitty__1080p__font11__notmux__text__default__sc3":
        ("PASS*", "scale 3 hits the 320 CSS px minimum, shown at x0.91 (slightly soft)", "S9"),
    "nogfx__1080p__font11__notmux__text__default__cohf":
        ("PASS*", "HTML text view without the `Chromium unavailable` row CONFIG.md prose mentions (doc)", "S10"),
    "kitty__1080p__font11__notmux__text__default__kphoff":
        ("PASS", "first attempt: no picture within 30 s (harness/kitty flake); rerun crisp", "S11"),
    "nogfx__small__font8__tmux-plain__image__scroll__default":
        ("FAIL*", BY_DESIGN_HB + "; sky bands in the half-block quantiser", "R7"),
    # ---- tmux outer terminals, auto
    "kitty__1080p__font11__tmux-passthrough__text__default__default":
        ("PASS", "auto in tmux+passthrough: kitty placeholders inside the pane, footer `kitty placeholders`", "-"),
    "wezterm__1080p__font11__tmux-passthrough__text__default__default":
        ("PASS", "auto in tmux+passthrough: iTerm2 (footer `iterm2`), inside the pane, crisp", "-"),
    "wezterm__1080p__font11__tmux-plain__text__default__default":
        ("PASS", "auto in tmux without passthrough: Sixel through tmux, crisp, footer `sixel`", "-"),
    "foot__1080p__font11__tmux-passthrough__text__default__default":
        ("PASS", "auto in tmux: Sixel, crisp, footer `sixel`, footer/status rows clear", "-"),
    "foot__1080p__font11__tmux-plain__text__default__default":
        ("PASS", "auto in tmux without passthrough: Sixel, crisp, footer `sixel`", "-"),
    "xterm__1080p__font11__tmux-passthrough__text__default__default":
        ("PASS", "auto in tmux: Sixel, crisp, footer `sixel`", "-"),
    "xterm__1080p__font11__tmux-plain__text__default__default":
        ("PASS", "auto in tmux without passthrough: Sixel, crisp, footer `sixel`", "-"),
    "xterm__small__font11__tmux-plain__text__tabswitch__default":
        ("PASS", "auto picks Sixel inside tmux; tab switch back crisp at 0.3 s", "-"),
    "nogfx__1080p__font11__tmux-plain__text__default__default":
        ("FAIL*", BY_DESIGN_HB + " (`halfblocks · tmux passthrough off`)", "-"),
    "nogfx__1080p__font11__tmux-passthrough__text__default__default":
        ("FAIL*", BY_DESIGN_HB + " (`halfblocks`)", "-"),
    "kitty__4k__font20__notmux__long__scroll__vp2560":
        ("PASS", "2560 px page shrunk into the pane now scrolls (PgDn, End reach later sections); cut notice", "-"),
    "kitty__1080p__font11__notmux__long__scroll__vp2560":
        ("PASS", "shrunk 2560 px page scrolls; `Page cut at 6553 px of 22051 px`", "-"),
    "xterm__1080p__font11__notmux__long__scroll__vp2560":
        ("PASS", "shrunk 2560 px page scrolls on Sixel; cut notice", "-"),
    "kitty__1080p__font11__notmux__long__scroll__sc2":
        ("PASS", "scale 2: `Page cut at 8192 px of 22051 px` (CSS px now); scrolls", "-"),
    "foot__1080p__font11__tmux-passthrough__long__scroll__default":
        ("PASS", "Sixel long page in tmux: PgDn/End/Home crisp, bottom edge ends at the pane, footer row intact", "-"),
    "foot__1080p__font11__tmux-plain__long__scroll__default":
        ("PASS", "Sixel long page in tmux (no passthrough): crisp, bottom edge at the pane, footer intact", "-"),
    "xterm__1080p__font11__tmux-passthrough__long__scroll__default":
        ("PASS", "Sixel long page in tmux: crisp, bottom edge at the pane, footer intact", "-"),
    "xterm__1080p__font11__tmux-plain__long__scroll__default":
        ("PASS", "Sixel long page in tmux (no passthrough): crisp, footer intact", "-"),
}
# the release copy shares the verdict unless a debug-only issue is named above
REL_CLEAN = {k for k, v in OVR.items() if v[1].startswith("debug")}

for c in m:
    cid = c["id"]
    rel = cid.endswith("__rel")
    base = cid[:-5] if rel else cid
    if base in OVR and not (rel and base in REL_CLEAN):
        v = OVR[base]
    elif base in OVR and rel:
        v = ("PASS", "release: clean (the debug-only issue does not occur)", "-")
    else:
        v = rule(c)
    prev = r3.get(base)
    if rel:
        vs = "release copy (new)"
    elif prev is None:
        vs = "new"
    else:
        pv, pd = prev
        a, b = pv.split(" ")[0], v[0]
        rank = {"PASS": 0, "PASS*": 1, "FAIL*": 2, "FAIL": 3}
        if a == b:
            vs = "same" if pd in ("-", v[2]) or v[2] == "-" and pd in ("-",) else f"same verdict (run 3: {pd})"
            if a == b and pd != "-" and v[2] == "-":
                vs = f"fixed ({pd})"
        elif rank[b] < rank[a]:
            vs = f"fixed ({pd})" if pd != "-" else "better"
        else:
            vs = f"**regressed** (run 3 {a})"
    print("|".join([cid, v[0], v[1], v[2], vs]))

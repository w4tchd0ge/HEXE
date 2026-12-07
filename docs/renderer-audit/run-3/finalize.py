"""Builds run-3/verdicts.txt (id|verdict|what I saw|defect|vs run-2) from the raw verdicts
written while judging (.ra-scratch/r3/verdicts.txt), the defect ids and run-2's table."""
import re
import sys

ra = sys.argv[1]
raw = {}
order = []
for line in open(sys.argv[2]):
    p = line.rstrip("\n").split("|", 2)
    if len(p) == 3:
        if p[0] not in raw:
            order.append(p[0])
        raw[p[0]] = [p[1], p[2]]

# half-block pages (documented fallback): FAIL* as in run 2
HB = """kitty__1080p__font11__notmux__text__default__fhalf
nogfx__1080p__font11__notmux__text__default__default
nogfx__1080p__font11__notmux__table__default__chromium
nogfx__4k__font20__notmux__login__overlay__default
nogfx__small__font8__tmux-plain__image__scroll__default
nogfx__1080p__font11__notmux__text__resize_live__default
nogfx__1080p__font11__tmux-plain__dark__tabswitch__fhalf
nogfx__1080p__font11__notmux__text__default__fhalf-sc2
nogfx__1080p__font11__notmux__text__default__cohtrue
kitty__1080p__font11__notmux__text__default__fhalf-cohtrue
wezterm__small__font8__tmux-plain__login__default__default
kitty__1080p__font11__tmux-plain__table__scroll__fkitty-to30""".split()
HB += [c for c in raw if c.startswith("kitty__1080p__font11__tmux-plain__")]

DEF = {
    "S1": ["wezterm__1080p__font11__tmux-passthrough__text__default__default"],
    "S2": ["kitty__4k__font20__notmux__long__scroll__vp2560", "kitty__1080p__font11__notmux__long__scroll__vp2560",
           "xterm__1080p__font11__notmux__long__scroll__vp2560"],
    "S3": ["kitty__1080p__font11__tmux-passthrough__text__shrink_timed__default",
           "kitty__1080p__font11__notmux__text__shrink_timed__kph"],
    "S4": ["xterm__1080p__font11__notmux__text__shrink_timed__default", "foot__1080p__font11__notmux__text__shrink_timed__default",
           "wezterm__1080p__font11__notmux__text__shrink_timed__fiterm2", "xterm__1080p__font11__notmux__text__resize_live__default",
           "xterm__1080p__font11__notmux__table__tabswitch_resize__default", "xterm__1080p__font11__notmux__table__pane_live__default",
           "xterm__1080p__font11__tmux-plain__table__resize_live__fsixel", "wezterm__1080p__font8__notmux__table__resize_live__fiterm2-cellmax",
           "wezterm__1080p__font11__notmux__text__font_zoom__fiterm2"],
    "S5": ["xterm__small__font11__tmux-plain__text__tabswitch__default", "foot__small__font8__tmux-plain__long__scroll__default"],
    "S6": [c for c in raw if "grow_timed" in c],
    "S7": ["kitty__1080p__font11__notmux__long__scroll__sc2"],
    "S8": ["kitty__1080p__font11__tmux-plain__text__resize_live__default"],
    "S9": ["kitty__1080p__font11__notmux__text__default__sc3"],
    "S10": ["nogfx__1080p__font11__notmux__text__default__cohf"],
    "S11": ["kitty__1080p__font11__notmux__text__default__kphoff", "kitty__1080p__font11__notmux__table__tabswitch__cache1024",
            "wezterm__1080p__font11__notmux__image__default__default"],
    "R7": ["nogfx__small__font8__tmux-plain__image__scroll__default"],
    "R3": ['foot__small__font8__notmux__login__overlay__cellmax', 'kitty__small__font11__notmux__dark__overlay__cellmax', 'wezterm__1080p__font11__tmux-passthrough__image__overlay__fiterm2', 'xterm__1080p__font20__notmux__table__overlay__to30'],
}
dmap = {}
for d, ids in DEF.items():
    for c in ids:
        dmap.setdefault(c, []).append(d)

# run-2 table
r2 = {}
sec = False
for line in open(f"{ra}/run-2/report.md"):
    if line.startswith("## 3"):
        sec = True
        continue
    if line.startswith("## 4"):
        break
    if sec and re.match(r"^\| \d", line):
        cols = [c.strip() for c in line.split("|")]
        cid = cols[2].strip("`")
        v = cols[3]
        verdict = ("FAIL*" if "by design" in v else "PASS*" if "PASS\\*" in v else
                   "FAIL" if "FAIL" in v else "PASS")
        r2[cid] = (verdict, cols[5])

VS = {  # hand-written comparisons where the class alone says too little
    "kitty__4k__font20__notmux__long__scroll__vp2560": "R2 fixed (cut now 6553 px); S2 scroll dead was already in run-2's evidence (scrolled-pane == pane) but unreported; worked in run 1",
    "kitty__1080p__font20__tmux-passthrough__login__resize_live__fkitty": "fixed R1 (picture stays in the pane after the resize)",
    "kitty__small__font8__tmux-passthrough__text__default__default": "fixed R4 (kitty found through passthrough)",
    "kitty__1080p__font11__tmux-plain__table__scroll__fkitty-to30": "fixed R5 (footer chip 'tmux passthrough off'); half blocks remain (tmux limit)",
    "wezterm__small__font8__tmux-plain__login__default__default": "R4 now explained: passthrough off, chip (truncated, S8)",
    "xterm__small__font11__tmux-plain__text__tabswitch__default": "same (R4 remainder for Sixel = S5)",
    "foot__small__font8__tmux-plain__long__scroll__default": "same (R4 remainder for Sixel = S5)",
    "foot__4k__font20__notmux__image__scroll__vp2560": "fixed R2",
    "wezterm__1080p__font20__notmux__login__tabswitch__fiterm2-vp2560": "fixed R2",
    "foot__1080p__font11__notmux__image__resize_live__to30": "fixed R6 here (old picture cropped at 0.4 s)",
    "wezterm__1080p__font11__notmux__text__resize_live__fiterm2": "fixed R11 (cropped, not squeezed)",
    "wezterm__1080p__font11__notmux__table__tabswitch_resize__fiterm2-cache1": "fixed R11",
    "wezterm__1080p__font11__notmux__text__font_zoom__fiterm2": "REGRESSED (minor): 0.4 s blurry half-block frame during the zoom (S4); run 2 saw none",
    "nogfx__1080p__font11__notmux__text__default__cohf": "same picture; run 3 also checks the doc promise (S10)",
    "kitty__1080p__font11__notmux__table__tabswitch__cache1024": "same (R10 black window again on the first run = S11)",
    "kitty__small__font8__notmux__table__pane_small__vp320": "same picture (run 2 noted +1.7 % width; judged acceptable here)",
    "xterm__small__font11__notmux__image__pane_large__vp2560": "same (tiny text is the setting)",
    "nogfx__4k__font20__notmux__login__overlay__default": "same",
}

out = ["# id|verdict|what I saw|defect ids (run-3)|vs run-2"]
for c in order:
    v, saw = raw[c]
    if c in HB and v.startswith("PASS"):
        v = "FAIL*"
    d = ",".join(dmap.get(c, [])) or "-"
    if c in VS:
        vs = VS[c]
    elif c in r2:
        v2 = r2[c][0]
        if v2 == v:
            vs = "same"
        elif v2.startswith("FAIL") and v.startswith("PASS"):
            vs = f"fixed ({r2[c][1]})"
        elif v2 == "PASS" and v != "PASS":
            vs = f"REGRESSED ({v2} -> {v})"
        else:
            vs = f"{v2} -> {v}"
    else:
        vs = "new"
    out.append("|".join([c, v, saw.replace("|", "/"), d, vs]))
open(sys.argv[3], "w").write("\n".join(out) + "\n")

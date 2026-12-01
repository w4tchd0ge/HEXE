"""R3 hostile pictures: one session, each fixture; report time to settle, peak rss, liveness, terminal state."""
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
names = sys.argv[1].split(",")
extra = sys.argv[2] if len(sys.argv) > 2 else ""
s = boot(paths=["/" + n for n in names], rows=40, cols=120, extra_cfg=extra)
sel(s, 0); s.send(ALT_R, .8)
ext0 = os.path.exists(EXTLOG) and open(EXTLOG).read()
for i, n in enumerate(names):
    if i: sel(s, i, t=.6)
    t0 = time.time(); peak = 0; settled = None
    while time.time() - t0 < 25:
        s.pump(.25); peak = max(peak, s.rss())
        txt = "\n".join(l[60:] for l in s.sc.lines()[22:])
        if not s.alive(): break
        if settled is None and "Rendering" not in txt and "Scaling" not in txt:
            settled = time.time() - t0
            if settled > 0.6: pass
            break
    # responsiveness probe
    s.pump(.1)
    req = s.sc.lines()[23][:40].strip("│ "); print("=====", n, "[req: %s]" % req, "alive", s.alive(), "settled %.1fs" % (settled or -1), "peak rss MB", peak, "ctl", s.sc.ctl)
    if s.alive():
        lines = pane(s, 23, 39, 60).split("\n")
        print("\n".join(l for l in lines if "▀▀▀" not in l and "░░░" not in l)[:900])
        if any("▀" in l for l in lines): print("   [picture drawn]")
    else:
        print("DEAD status", getattr(s, "status", None)); break
print("EXT fetches:", open(EXTLOG).read() if os.path.exists(EXTLOG) else "")
s.kill()

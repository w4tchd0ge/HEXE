#!/usr/bin/env python3
"""R5 fix re-check: python3 -I R5b_check.py <pending|status|longtmp|unavail|tab|egress>. Reuses R5_run.py helpers. 127.0.0.1 only."""
import os, sys
_src = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "R5_run.py")).read().split("sc = sys.argv[1]")[0]
exec(_src)
sc = sys.argv[1]


def cpu():
    return pg("top -b -n 2 -d 1 | awk '/^top -/{n++} n==2 && /chrom/ {s+=$9} END {print s+0}'")


def pane(s):
    return [l[58:].strip(" │") for l in s.sc.lines()[23:40]]


if sc == "pending":
    s = start(["/heavy", "/normal"], timeout=12)
    s.click(30, 6, t=.3); s.send(ALT_R, .3)
    s.pump(14); print("after auto timeout:", [x for x in pane(s) if x][:3])
    for i in range(3):
        s.send(ALT_N, 2.0); print("alt+n", i, [x for x in pane(s) if x][:3])
    s.send(F6, 2.0); print("F6", [x for x in pane(s) if x][:3])
    print("status:", s.sc.lines()[39]); s.kill()
elif sc == "status":
    s = start(["/normal"]); open_render(s, 0); s.pump(2)
    print("status(render open):", s.sc.lines()[39]); s.click(90, 30, t=.5); print("status(render focused):", s.sc.lines()[39]); s.kill()
elif sc == "longtmp":
    d = "/tmp/" + "x" * 55 + "/" + "y" * 55
    os.makedirs(d, exist_ok=True)
    print("TMPDIR len", len(d))
    s = start(["/normal"], env={"TMPDIR": d}); open_render(s, 0); s.pump(3)
    print([x for x in pane(s) if x][:4]); print("procs", chroms()); s.kill()
elif sc == "unavail":
    s = start(["/normal"], env={"PATH": "/tmp/r5bin"}); open_render(s, 0); s.pump(2)
    print([x for x in pane(s) if x][:4]); s.kill()
elif sc == "tab":
    s = start(["/heavy", "/normal"], timeout=30)
    s.click(30, 6, t=.3); s.send(ALT_R, 4.0)
    print("during: cpu", cpu(), "pending:", "Render" in s.text())
    s.click(25, 1, t=1.5); s.pump(3); print("after leaving: cpu", cpu())
    s.click(16, 1, t=1.5); s.pump(2); print("back:", [x for x in pane(s) if x][:3], "cpu", cpu()); s.kill()
elif sc == "egress":
    s = start(["/egress"]); open_render(s, 0); s.pump(3)
    for i in range(3):
        if "Chromium" in "".join(pane(s)): break
        s.send(ALT_N, 3.0)
    print([x for x in pane(s) if x][:4]); time.sleep(2)
    print("LISTENER:", open(s.lf).read() if os.path.exists(s.lf) else "(no connections)"); s.kill()

#!/usr/bin/env python3
"""A6: late replies (after the 1 s cap) in every shape, split across writes, with the palette open: nothing may be typed."""
import sys, os; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import *
REPL = {
 "osc11 ST": [b"\x1b]11;rgb:0000/0000/0000\x1b\\"], "osc11 BEL": [b"\x1b]11;rgb:ffff/ffff/ffff\x07"],
 "osc11 split": [b"\x1b]11;rgb:ff", b"ff/ffff/", b"ffff\x1b", b"\\"], "kitty gfx": [b"\x1b_Gi=31;OK\x1b\\"], "gfx split": [b"\x1b_Gi=3", b"1;OK", b"\x1b", b"\\"],
 "kbd ?0u": [b"\x1b[?0u"], "DA1": [b"\x1b[?62;4c"], "all": [b"\x1b]11;rgb:aaaa/bbbb/cccc\x1b\\\x1b_Gi=31;OK\x1b\\\x1b[?0u\x1b[?62;c"],
 "real Alt+]": [b"\x1b]"],
}
for name, parts in REPL.items():
    t = T(); t.pump(1.6)
    if os.environ.get("PAL"): t.send(b"\x10", .4)
    n = len(t.raw)
    for p in parts: t.send(p, .08)
    t.pump(.5)
    new = re.sub(rb"\x1b\[[0-9;?<>=:]*[ -/]*[@-~]", b"", t.raw[n:]).decode("utf8", "replace")
    leaked = [w for w in ("rgb:", "Gi=31", "62;", "OK", "0u", "cccc", "ffff") if w in new]
    bgs = re.findall(rb"48;2;(\d+);(\d+);(\d+)", t.raw[n:])
    print("   bgs seen:", sorted(set(bgs))[:6])
    print("%-12s leaked-into-UI: %-10s last bg %s" % (name, leaked, bgs[-1] if bgs else None))
    t.kill()

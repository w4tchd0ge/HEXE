#!/usr/bin/env python3
"""A6: which late-reply combinations still re-theme (OSC 11 white after the cap)? light bg = 232;235;240"""
import sys, os; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import *
O = b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\"
G = b"\x1b_Gi=31;OK\x1b\\"
K = b"\x1b[?0u"; D = b"\x1b[?62;c"
CASES = {
 "osc": ([O], .08), "osc+DA1 one write": ([O + D], .08), "osc+gfx one write": ([O + G], .08), "gfx+osc one write": ([G + O], .08),
 "kbd+osc+DA1 one write": ([K + O + D], .08), "kbd,osc,gfx,DA1 one write": ([K + O + G + D], .08),
 "osc split 3 gaps 20ms": ([O[:8], O[8:16], O[16:]], .02), "osc split 3 gaps 80ms": ([O[:8], O[8:16], O[16:]], .08), "osc split 3 gaps 150ms": ([O[:8], O[8:16], O[16:]], .15),
 "osc 1 byte at a time 10ms": ([O[i:i+1] for i in range(len(O))], .01),
}
for name, (parts, gap) in CASES.items():
    t = T(); t.pump(1.6); n = len(t.raw)
    for p in parts: t.send(p, gap)
    t.pump(.6)
    bgs = set(re.findall(rb"48;2;232;235;240", t.raw[n:]))
    print("%-30s re-themed light: %s" % (name, bool(bgs)))
    t.kill()

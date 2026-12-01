#!/usr/bin/env python3
"""A6: a late OSC 11 reply that trickles in slower than the 200 ms hold: does any of it reach the palette as text?"""
import sys, os; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import *
O = b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\"
for name, parts, gap in (("1 byte / 10ms", [O[i:i+1] for i in range(len(O))], .01), ("3 parts / 150ms", [O[:8], O[8:16], O[16:]], .15), ("1 byte / 50ms", [O[i:i+1] for i in range(len(O))], .05)):
    t = T(); t.pump(1.6); t.send(b"\x10", .4); n = len(t.raw)
    for p in parts: t.send(p, gap)
    t.pump(.6)
    new = re.sub(rb"\x1b\[[0-9;?<>=:]*[ -/]*[@-~]", b"", t.raw[n:]).decode("utf8", "replace")
    print("%-16s palette text after: %r  light=%s" % (name, re.sub(r"[─│┌┐└┘━┃┏┓┗┛ ]+", " ", new)[:200], b"232;235;240" in t.raw[n:]))
    t.kill()

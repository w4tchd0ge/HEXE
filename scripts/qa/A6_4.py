#!/usr/bin/env python3
"""A6: Esc then ? / Esc then j during and after the probe."""
import sys, os; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import *
for label, pre, gap in (("during probe, no Esc", b"", .3), ("during probe, Esc first", b"\x1b", .3), ("after probe, no Esc", b"", 1.6), ("after probe, Esc first", b"\x1b", 1.6)):
    t = T(); t.pump(gap)
    if pre: t.send(pre, .3)
    n = len(t.raw); t.send(b"?", .5)
    new = re.sub(rb"\x1b\[[0-9;?<>=:]*[ -/]*[@-~]", b"", t.raw[n:]).decode("utf8", "replace")
    print("%-26s ? -> new text: %r" % (label, new[:150]))
    t.kill()

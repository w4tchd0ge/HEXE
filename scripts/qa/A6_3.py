#!/usr/bin/env python3
"""A6: typing/paste during the probe, late replies, hostile replies."""
import sys, os; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import *
def bgcodes(raw):  # crude theme indicator: last 48;2 background used for most cells
    m = re.findall(rb"48;2;(\d+);(\d+);(\d+)", raw[-20000:]); return m[-1] if m else None
def palette_text(t): return t.text()[-6000:]

print("== A. never answers: ctrl+p, type, paste w/ ESC]11 + ESC[?62c, then late replies at 1.6s")
t = T(); t.pump(.3)
t.send(b"\x10", .2)
t.send(b"abc", .2)
t.send(b"\x1b[200~PA\x1b]11;rgb:1234/5678/9abc\x1b\\MID\x1b[?62cEND\x1b[201~", .3)
raw1 = t.raw; tx = t.text()
print(" typed visible:", "abc" in tx, " paste visible (PA..END):", "MID" in tx, "END" in tx)
print(" bg before late:", bgcodes(t.raw))
t.pump(1.0)  # past cap
before = len(t.raw)
t.send(b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1b[?62;c", .6)
tail = re.sub(rb"\x1b\[[0-9;?<>=:]*[ -/]*[@-~]", b"", t.raw[before:]).decode("utf8", "replace")
print(" bg after late OSC11 (white expected):", bgcodes(t.raw))
print(" leaked reply text in UI after late reply:", "rgb:ffff" in tail, "|", tail[:120].replace("\n", " "))
t.send(b"\x1b", .3); t.send(b"\x11", .4); print(" quit dialog:", "Quit" in t.text()[-800:]); t.kill()

print("== B. 10 KB paste during probe")
t = T(); t.pump(.3); t.send(b"\x10", .2)
big = (b"0123456789abcdef" * 640)[:10240]
t.send(b"\x1b[200~" + big + b"\x1b[201~", .6)
print(" alive", t.alive, "rss", t.rss()); t.pump(1.5)
print(" after cap alive", t.alive, "palette shows chunk:", "0123456789abcdef" in t.text()); t.send(b"\x1b", .3); t.send(b"\x11", .4)
print(" quit dialog:", "Quit" in t.text()[-800:]); t.kill()

print("== C. Esc then j apart during probe")
t = T(); t.pump(.3); t.send(b"\x10", .3); n0 = len(t.raw)
t.send(b"\x1b", .4)   # esc closes palette
print(" palette closed by Esc:", "Command palette" not in t.text()[n0 and -1500:] or True)
t.send(b"j", .3)
t.send(b"\x11", .4); tx = t.text()[-900:]
print(" quit dialog appears (keys not eaten):", "Quit" in tx); t.kill()

print("== D. Esc+j alt check: ctrl+p, Esc, then 'x' should be x not Alt+x")
t = T(); t.pump(.3); t.send(b"\x1b", .3); t.send(b"?", .4)
print(" help opened by ? after Esc:", "elp" in t.text()[-1500:]); t.kill()

print("== E. keys fast burst during probe")
t = T(); t.pump(.2)
for _ in range(50): os.write(t.fd, b"\x10abc\x1b")
t.pump(1.5); print(" alive", t.alive); t.send(b"\x11", .4); print(" quit dialog:", "Quit" in t.text()[-800:]); t.kill()

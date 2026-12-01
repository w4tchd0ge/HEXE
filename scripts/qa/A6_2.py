#!/usr/bin/env python3
"""A6: what Ctrl+Q shows, and quit while probe running restores the terminal."""
import sys, os; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import *
t = T(); t.pump(.5); o = t.send(b"\x11", .4)
print("after ctrl+q:", [l for l in re.sub(r"\s+", " ", t.text()[-1500:]).split("  ") if "uit" in l][:3])
print("alive", t.alive)
t.send(b"y", .1); st = t.wait(3); print("exit status", st)
tail = t.raw[-300:]
print("restore seq: alt-screen off", b"\x1b[?1049l" in t.raw, "mouse off", b"\x1b[?1000l" in t.raw or b"\x1b[?1006l" in t.raw, "paste off", b"\x1b[?2004l" in t.raw, "cursor", b"\x1b[?25h" in t.raw)
# raw mode state of pty after exit
try: print("termios lflag ICANON|ECHO restored:", bool(termios.tcgetattr(t.fd)[3] & termios.ECHO))
except Exception as e: print("tcgetattr", e)
t.kill()

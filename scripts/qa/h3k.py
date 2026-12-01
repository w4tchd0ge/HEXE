#!/usr/bin/env python3
"""H3: quit during a heavy compare; panic restore."""
import sys, os, time, random, base64
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "h3lib.py")).read())


def mk(seed): return base64.b64encode(random.Random(seed).randbytes(750_000)).decode()


for mode in ("quit", "term", "panic"):
    env = {"HEXE_TEST_PANIC": "1"} if mode == "panic" else None
    s = S(30, 100, env=env)
    if mode == "panic":
        s.pump(2.0); s.alive()
        print("panic: alive", s.alive(), "exit", getattr(s, "status", None))
        print("  restores alt-screen:", b"\x1b[?1049l" in s.raw, "mouse off:", b"\x1b[?1006l" in s.raw or b"\x1b[?1000l" in s.raw)
        s.kill(); continue
    s.send(ALT("8"), .6); s.click(5, 4)
    t0 = time.time(); s.paste(mk(1), 1.5); s.paste(mk(2), 1.5); print("pasted", round(time.time() - t0, 1))
    s.send(ALT("w"), .5)
    print(mode, "comparing:", "Comparing" in s.text(), "rss", s.rss())
    t0 = time.time()
    if mode == "quit":
        s.send("\x11", .5); s.send("\r", .5)
    else:
        os.kill(s.pid, 15)
    while s.alive() and time.time() - t0 < 30: s.pump(.2)
    print(mode, "exit after", round(time.time() - t0, 1), "alive", s.alive())
    print("  restores alt-screen:", b"\x1b[?1049l" in s.raw, "mouse off:", b"\x1b[?1006l" in s.raw or b"\x1b[?1000l" in s.raw)
    if s.alive(): s.kill()

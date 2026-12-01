#!/usr/bin/env python3
"""A6: hostile replies: garbage, endless unterminated OSC/CSI/APC, endless text; hang and memory."""
import sys, os, random; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import *
random.seed(1)
CASES = {
 "garbage 2MB": lambda n: os.urandom(16384),
 "endless OSC no terminator": lambda n: (b"\x1b]11;" if n == 0 else b"") + b"A" * 16384,
 "endless CSI params": lambda n: (b"\x1b[" if n == 0 else b"") + b"1;" * 8192,
 "endless APC _G": lambda n: (b"\x1b_G" if n == 0 else b"") + b"i=1;" + b"B" * 16384,
 "endless plain text": lambda n: b"zzzzzzzz" * 2048,
 "endless ESC ESC": lambda n: b"\x1b" * 16384,
 "endless paste-start no end": lambda n: (b"\x1b[200~" if n == 0 else b"") + b"p" * 16384,
 "OSC11 huge colour": lambda n: b"\x1b]11;rgb:" + b"f" * 100000 + b"\x1b\\",
}
for name, gen in CASES.items():
    t = T(); t.pump(.3); fcntl.fcntl(t.fd, fcntl.F_SETFL, os.O_NONBLOCK)
    r0 = t.rss(); n = 0; end = time.time() + 5; sent = 0
    while time.time() < end:
        try:
            if select.select([], [t.fd], [], .05)[1]:
                chunk = gen(n); os.write(t.fd, chunk[:4096]); sent += min(len(chunk), 4096); n += 1
        except BlockingIOError: pass
        except OSError: break
        t.pump(.01)
        if sent > 400_000: break
    mid = t.rss(); t.pump(2.0)
    try: os.write(t.fd, b"\x1b[201~\x07\x1b\\\n\x1b\x1b\x11")
    except OSError: pass
    t.pump(1.0)
    t.pump(.5); ok = "Quit" in t.text()[-900:]
    print("%-28s sent %7d  rss %6d -> %6d -> %6d KB  alive %s  responsive(quit dialog) %s" % (name, sent, r0, mid, t.rss(), t.alive, ok))
    t.kill()

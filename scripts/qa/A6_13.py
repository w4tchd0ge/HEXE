#!/usr/bin/env python3
"""A6: deaf after flood? try different inputs, resize, and inspect fd 0 queue."""
import sys, os; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import *
N = int(sys.argv[1]); key = sys.argv[2].encode() if len(sys.argv) > 2 else b"z"
t = T(); t.pump(1.6); fcntl.fcntl(t.fd, fcntl.F_SETFL, os.O_NONBLOCK)
sent = 0
while sent < N:
    try: sent += os.write(t.fd, key * min(1024, N - sent))
    except BlockingIOError: pass
    t.pump(.005)
t.pump(2)
def probe(name, k):
    n = len(t.raw); os.write(t.fd, k); t.pump(1)
    new = re.sub(rb"\x1b\[[0-9;?<>=:]*[ -/]*[@-~]", b"", t.raw[n:]).decode("utf8", "replace")
    print("%-12s out %5d  %r" % (name, len(t.raw) - n, re.sub(r"\s+", " ", new)[:110]))
probe("tab", b"\t"); probe("ctrl+q", b"\x11"); probe("ctrl+q", b"\x11"); probe("esc", b"\x1b"); probe("?", b"?"); probe("esc", b"\x1b"); probe("ctrl+p", b"\x10")
fcntl.ioctl(t.fd, termios.TIOCSWINSZ, struct.pack("HHHH", 20, 70, 0, 0)); os.kill(t.pid, signal.SIGWINCH)
n = len(t.raw); t.pump(1); print("resize -> out", len(t.raw) - n)
print("alive:", os.waitpid(t.pid, os.WNOHANG) == (0, 0))
t.kill()

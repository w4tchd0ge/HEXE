#!/usr/bin/env python3
"""G2 abuse helper: g2big.py PATTERN MIB  -> bracketed-pastes MIB MiB of PATTERN into the focused Transmuter panel
via the g1d daemon, then prints the screen and the hexe RSS (kB). Daemon dir: $G2DIR or <repo>/target/tmp/g2."""
import socket, sys, os, subprocess, time
D = os.environ.get("G2DIR") or os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "target", "tmp", "g2")
pat, mib = sys.argv[1], int(sys.argv[2])
if pat.startswith("@"): pat = open(pat[1:]).read()
body = pat if mib == 0 else (pat * (mib * 1024 * 1024 // len(pat) + 1))[: mib * 1024 * 1024]
arg = "\\x1b[200~" + body + "\\x1b[201~"
t0 = time.time()
s = socket.socket(socket.AF_UNIX)
s.connect(D + "/sock")
s.sendall(("k " + arg + "\n").encode())
b = b""
while True:
    d = s.recv(65536)
    if not d:
        break
    b += d
print("send+reply took %.2fs" % (time.time() - t0))
print(b.decode("utf8", "replace"))

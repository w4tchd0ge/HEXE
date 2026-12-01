#!/usr/bin/env python3
"""G2 driver: g2.py [-q] STEP... ; each STEP is `op arg` (ops of g1d.py).
`k` args accept {esc} {cr} {tab} {btab} {up} {down} {c-z} {del} {c-a} {m-X}.
Prints the screen after the last step (or nothing with -q).
Daemon dir: $G2DIR or <repo>/target/tmp/g2."""
import socket, sys, os, re
D = os.environ.get("G2DIR") or os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "target", "tmp", "g2")
M = {"{esc}": "\\x1b", "{cr}": "\\r", "{tab}": "\\t", "{btab}": "\\x1b[Z", "{up}": "\\x1b[A", "{down}": "\\x1b[B",
     "{c-z}": "\\x1a", "{del}": "\\x7f", "{c-a}": "\\x01"}


def run(step):
    for k, v in M.items():
        step = step.replace(k, v)
    step = re.sub(r"\{m-(.)\}", lambda m: "\\x1b" + m.group(1), step)
    s = socket.socket(socket.AF_UNIX)
    s.connect(D + "/sock")
    s.sendall((step + "\n").encode())
    b = b""
    while True:
        d = s.recv(65536)
        if not d:
            break
        b += d
    return b.decode("utf8", "replace")


a = sys.argv[1:]
q = bool(a) and a[0] == "-q"
if q:
    a = a[1:]
out = ""
for st in a:
    out = run(st)
if not q:
    print(out)

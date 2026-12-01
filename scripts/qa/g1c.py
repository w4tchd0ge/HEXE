#!/usr/bin/env python3
"""Client for g1d.py: g1c.py DIR op args... (ops: k u c dc tc rc w resize wait alive kill9 quit)."""
import socket, sys
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1] + "/sock"); s.sendall((" ".join(sys.argv[2:]) + "\n").encode())
b = b""
while True:
    d = s.recv(65536)
    if not d: break
    b += d
sys.stdout.write(b.decode("utf8", "replace"))

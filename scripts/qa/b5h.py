#!/usr/bin/env python3
"""B5 intercept arming via menu + palette."""
import sys, subprocess, os, shutil
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "b5lib.py")).read())
shutil.rmtree(QA + "/data", ignore_errors=True)
OP = origin()
import socket
s = S(40, 120)
c = socket.create_connection(("127.0.0.1", s.port)); c.settimeout(40)
c.sendall(b"CONNECT 127.0.0.1:%d HTTP/1.1\r\nHost: x\r\n\r\n" % (OP + 2))
buf = b""
while b"\r\n\r\n" not in buf: buf += c.recv(4096)
t0 = time.time()
try: d = c.recv(100)
except Exception as e: d = repr(e)
print("server-first banner arrived after %.1fs: %r" % (time.time() - t0, d))

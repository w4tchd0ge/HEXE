#!/usr/bin/env python3
"""Phase BK QA: loopback HTTP target that logs every raw request it receives.

usage: bk_echo.py PORT LOGFILE   (replies a small JSON body)
"""
import re
import socketserver
import sys

LOG = sys.argv[2]


class H(socketserver.BaseRequestHandler):
    def handle(self):
        d = b""
        self.request.settimeout(2)
        try:
            while b"\r\n\r\n" not in d:
                c = self.request.recv(65536)
                if not c:
                    break
                d += c
            h, _, b = d.partition(b"\r\n\r\n")
            m = re.search(rb"(?i)content-length:\s*(\d+)", h)
            n = int(m.group(1)) if m else 0
            while len(b) < n:
                c = self.request.recv(65536)
                if not c:
                    break
                b += c
                d += c
        except Exception:
            pass
        open(LOG, "ab").write(b"=====\n" + d + b"\n")
        body = b'{"a":1,"b":[1,2,3]}'
        self.request.sendall(
            b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: %d\r\nConnection: close\r\n\r\n"
            % len(body)
            + body
        )


socketserver.ThreadingTCPServer.allow_reuse_address = True
BIND = sys.argv[3] if len(sys.argv) > 3 else "127.0.0.1"  # optional bind address (loopback only)
socketserver.ThreadingTCPServer((BIND, int(sys.argv[1])), H).serve_forever()

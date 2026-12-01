#!/usr/bin/env python3
"""P0.3 QA: loopback server answering every request with a 302 to LOCATION.

usage: p03_redirect.py PORT LOCATION LOGFILE
"""
import socketserver
import sys

LOC, LOG = sys.argv[2], sys.argv[3]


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
        except Exception:
            pass
        open(LOG, "ab").write(b"=====\n" + d + b"\n")
        self.request.sendall(
            b"HTTP/1.1 302 Found\r\nLocation: " + LOC.encode() +
            b"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")


socketserver.ThreadingTCPServer.allow_reuse_address = True
socketserver.ThreadingTCPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()

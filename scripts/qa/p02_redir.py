#!/usr/bin/env python3
"""P0.2 QA: loopback server with a path->Location map; logs raw requests.

usage: p02_redir.py BIND PORT LOGFILE PATH=LOCATION [PATH=LOCATION ...]
Any other path answers 200 with a small body.
"""
import socketserver, sys
BIND, PORT, LOG = sys.argv[1], int(sys.argv[2]), sys.argv[3]
MAP = dict(a.split("=", 1) for a in sys.argv[4:])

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
        path = d.split(b" ")[1].decode("latin1") if d.count(b" ") >= 2 else "/"
        loc = MAP.get(path.split("?")[0])
        if loc:
            self.request.sendall(b"HTTP/1.1 302 Found\r\nLocation: " + loc.encode() +
                                 b"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        else:
            self.request.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")

class S(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    address_family = __import__("socket").AF_INET6 if ":" in BIND else __import__("socket").AF_INET

S((BIND, PORT), H).serve_forever()

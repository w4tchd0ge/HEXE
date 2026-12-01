#!/usr/bin/env python3
"""P0.2 QA: loopback server that logs the request, then holds the response for N seconds.

usage: p02_slow.py BIND PORT LOGFILE SECONDS
"""
import socketserver, sys, time
BIND, PORT, LOG, SECS = sys.argv[1], int(sys.argv[2]), sys.argv[3], float(sys.argv[4])

class H(socketserver.BaseRequestHandler):
    def handle(self):
        d = b""
        self.request.settimeout(3)
        try:
            while b"\r\n\r\n" not in d:
                c = self.request.recv(65536)
                if not c:
                    break
                d += c
        except Exception:
            pass
        open(LOG, "ab").write(b"=====\n" + d + b"\n")
        time.sleep(SECS)
        try:
            self.request.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
        except Exception:
            pass

class S(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True

S((BIND, PORT), H).serve_forever()

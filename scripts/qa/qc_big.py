#!/usr/bin/env python3
"""Big/binary/identical responses for the Scry QA (loopback only). usage: qc_big.py PORT
/big?n=MB -> n MiB of text lines that change with a counter; /bin -> 2 MiB random-ish bytes; /same -> fixed body."""
import sys, os, itertools
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
C = itertools.count()


class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a): pass

    def do_GET(self):
        k = next(C)
        if self.path.startswith("/big"):
            n = int(self.path.split("n=")[-1]) if "n=" in self.path else 5
            line = b"line of text number %08d with some padding to make it longer ........\n"
            out = b"".join(line % (i + (k if i % 997 == 0 else 0)) for i in range(n * 1024 * 1024 // 72))
            ct = "text/plain"
        elif self.path.startswith("/bin"):
            out = bytes((i * 31 + k * (i % 13 == 0)) % 256 for i in range(2 * 1024 * 1024)); ct = "application/octet-stream"
        else:
            out = b"same body"; ct = "text/plain"
        self.send_response(200); self.send_header("Content-Type", ct); self.send_header("Content-Length", str(len(out))); self.end_headers(); self.wfile.write(out)


s = ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H); s.daemon_threads = True; s.serve_forever()

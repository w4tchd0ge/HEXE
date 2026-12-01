#!/usr/bin/env python3
"""Local origin for G3 Logger tests (127.0.0.1 only): any path answers 200 (404 for /nf, 500 for /err, 302 for /redir)."""
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def handle_any(self):
        n = int(self.headers.get("Content-Length") or 0)
        if n:
            self.rfile.read(n)
        p = self.path.split("?")[0]
        code = {"/nf": 404, "/err": 500, "/redir": 302, "/r": 204}.get(p, 200)
        b = b"" if code == 204 else b"hello " + self.path.encode()
        self.send_response(code)
        if code == 302:
            self.send_header("Location", "/x")
        self.send_header("Content-Type", "text/plain")
        self.send_header("Content-Length", str(len(b)))
        self.end_headers()
        try:
            self.wfile.write(b)
        except OSError:
            pass

    do_GET = do_POST = do_PUT = do_DELETE = handle_any

    def log_message(self, *a):
        pass


if __name__ == "__main__":
    ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()

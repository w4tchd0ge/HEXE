#!/usr/bin/env python3
"""M6 QA echo origin (loopback). usage: m6_echo.py PORT LOGFILE. Reflects request line, headers and body verbatim; logs each request line."""
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
LOG = sys.argv[2]
class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass
    def handle_any(self):
        n = int(self.headers.get("Content-Length") or 0); body = self.rfile.read(n) if n else b""
        if "sleep" in self.path: __import__("time").sleep(2)
        with open(LOG, "ab") as f: f.write(("%s %s\n" % (self.command, self.path)).encode("latin1", "replace"))
        out = (self.requestline + "\n" + str(self.headers)).encode("latin1", "replace") + b"\n" + body
        self.send_response(200); self.send_header("Content-Type", "text/plain"); self.send_header("Content-Length", str(len(out))); self.end_headers(); self.wfile.write(out)
    do_GET = do_POST = do_PUT = handle_any
ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()

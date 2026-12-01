#!/usr/bin/env python3
"""EG5 QA loopback origin: answers every method on 127.0.0.1:18901 and 127.0.0.2:18902.
Sends a hostile Server header (ESC + bidi) and X-Powered-By. usage: eg5_origin.py"""
import threading, socketserver
from http.server import BaseHTTPRequestHandler, HTTPServer


class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def version_string(self):
        return "nginx/1.24.0\x1b[2J\u202eevil".encode("utf-8").decode("latin-1")

    def _any(self):
        n = int(self.headers.get("Content-Length") or 0)
        if n:
            self.rfile.read(n)
        body = ("ok %s %s\n" % (self.command, self.path)).encode()
        self.send_response(404 if "/missing" in self.path else 200)
        self.send_header("X-Powered-By", "PHP/8.2.3")
        self.send_header("Content-Type", "text/plain")
        if "/login" in self.path:
            self.send_header("Set-Cookie", "sid=s3cr3tvalue; Path=/")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def __getattr__(self, name):
        if name.startswith("do_"):
            return self._any
        raise AttributeError(name)

    def log_message(self, *a):
        pass


class S(socketserver.ThreadingMixIn, HTTPServer):
    daemon_threads = True


for addr in (("127.0.0.1", 18901), ("127.0.0.2", 18902)):
    s = S(addr, H)
    threading.Thread(target=s.serve_forever, daemon=True).start()
print("ready", flush=True)
threading.Event().wait()

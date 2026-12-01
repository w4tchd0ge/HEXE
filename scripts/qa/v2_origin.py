#!/usr/bin/env python3
"""V2/V3 local origin: logs every request line to a file (argv[2]); /redir -> 302 /final; /final 200; others 200 echo."""
import sys, http.server, socketserver
port, log = int(sys.argv[1]), sys.argv[2]
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def _do(self):
        n = int(self.headers.get("content-length") or 0); b = self.rfile.read(n) if n else b""
        open(log, "a").write("%s %s\n" % (self.command, self.path)); 
        if self.path.startswith("/redir"):
            self.send_response(302); self.send_header("Location", "/final"); self.send_header("Content-Length", "0"); self.end_headers(); return
        if self.path.startswith("/big"):
            n = 50 * 1024 * 1024
            self.send_response(200); self.send_header("Content-Type", "application/octet-stream"); self.send_header("Content-Length", str(n)); self.end_headers()
            chunk = bytes(range(256)) * 4096
            try:
                for _ in range(n // len(chunk)): self.wfile.write(chunk)
            except Exception: pass
            return
        if self.path.startswith("/esc"):
            body = b"\x1b]0;PWNED-TITLE\x07\x1b[2J\x1b[31mRED\xe2\x80\xaeRTL\x00NUL\xff\xfe bad utf8 " + b"Z" * 200000
            self.send_response(200); self.send_header("Content-Type", "text/html"); self.send_header("X-Evil", "a\x1b]0;HDR\x07b"); self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body); return
        body = b"<html>hello MARKER " + self.path.encode() + b"</html>"
        self.send_response(200); self.send_header("Content-Type", "text/html"); self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
    do_GET = do_POST = do_PUT = _do
    def log_message(self, *a): pass
class T(socketserver.ThreadingMixIn, http.server.HTTPServer): daemon_threads = True; allow_reuse_address = True
T(("127.0.0.1", port), H).serve_forever()

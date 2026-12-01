#!/usr/bin/env python3
"""R3 QA origin: serves files from argv[2] on port argv[1]; logs paths to argv[3] if given."""
import sys, os, http.server
port, d = int(sys.argv[1]), sys.argv[2]
CT = {"png": "image/png", "jpg": "image/jpeg", "gif": "image/gif", "webp": "image/webp", "bmp": "image/bmp", "ico": "image/x-icon", "svg": "image/svg+xml", "txt": "text/plain"}
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def do_GET(self):
        n = os.path.basename(self.path.split("?")[0])
        gz = n.startswith("gz_")
        if gz: n = n[3:]
        p = os.path.join(d, n)
        if not os.path.isfile(p):
            b = b"default " + n.encode(); ct = "text/plain"
        else:
            b = open(p, "rb").read(); ct = CT.get(n.rsplit(".", 1)[-1], "application/octet-stream")
        self.send_response(200); self.send_header("Content-Type", ct)
        if gz:
            import gzip; b = gzip.compress(b); self.send_header("Content-Encoding", "gzip")
        self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def log_message(self, f, *a):
        if len(sys.argv) > 3: open(sys.argv[3], "a").write(self.path + "\n")
http.server.ThreadingHTTPServer(("127.0.0.1", port), H).serve_forever()

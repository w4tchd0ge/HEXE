#!/usr/bin/env python3
"""Quick Cast QA origin (loopback only). usage: qc_origin.py PORT LOGFILE
Any path: reflects the raw path+body. %00 -> 400, %27 -> 500, %41/%42/%43 longer body,
%7e slow 300ms, /gz gzip. Logs `METHOD rawpath CL=n BODY=repr` per request."""
import sys, gzip, time, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
LOG = sys.argv[2]; LK = threading.Lock()


class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a): pass

    def any(self):
        n = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(n) if n else b""
        p = self.path
        with LK, open(LOG, "ab") as f:
            f.write(("%s %s CL=%d BODY=%r\n" % (self.command, p, n, body)).encode("latin1", "replace"))
        low = (p + body.decode("latin1")).lower()
        st = 200
        if "%00" in low: st = 400
        elif "%27" in low: st = 500
        if "%7e" in low: time.sleep(.3)
        out = b"you said: " + p.encode("latin1", "replace") + b"|" + body
        if any(x in low for x in ("%41", "%42", "%43")): out += b" EXTRA" * 40
        self.send_response(st)
        if p.startswith("/gz"):
            out = gzip.compress(out); self.send_header("Content-Encoding", "gzip")
        self.send_header("Content-Type", "text/plain"); self.send_header("Content-Length", str(len(out)))
        self.end_headers(); self.wfile.write(out)
    do_GET = do_POST = do_PUT = any


srv = ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H)
srv.daemon_threads = True
srv.serve_forever()

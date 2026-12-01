#!/usr/bin/env python3
"""K6 QA origin (loopback). usage: k6_origin.py PORT MOCKPORT [MOD] [DELAY]
Logs each request line to $ORIGIN_LOG. When the request contains a 33-char
Oracle id, it calls back (POST /_hit on the k5 mock) for every request
whose arrival counter % MOD == 0 (MOD default 2), after DELAY secs (default 0),
as an http hit when counter % 4 == 0, else dns. GET /slow* sleeps 1 s. Optional 5th arg: comma list of counters that call back (overrides MOD)."""
import sys, os, re, json, time, threading, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
MP = int(sys.argv[2]); MOD = int(sys.argv[3]) if len(sys.argv) > 3 else 2; DELAY = float(sys.argv[4]) if len(sys.argv) > 4 else 0
ONLY = set(int(x) for x in sys.argv[5].split(',')) if len(sys.argv) > 5 else None
N = [0]; L = threading.Lock()
def hit(pid, kind):
    it = {"protocol": kind, "remote-address": "127.0.0.1", "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())}
    if kind == "dns": it.update({"q-type": "A", "raw-request": ";; QUESTION\n;%s. IN A\n" % pid, "raw-response": ""})
    else: it.update({"raw-request": "GET /k6 HTTP/1.1\r\nHost: %s\r\n\r\n" % pid, "raw-response": "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"})
    r = urllib.request.Request("http://127.0.0.1:%d/_hit" % MP, data=json.dumps({"id": pid, "interaction": it, "full": pid}).encode(), method="POST")
    try: urllib.request.urlopen(r, timeout=5).read()
    except Exception as e: print("hit failed", e, file=sys.stderr)
class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass
    def do_GET(self):
        n = int(self.headers.get("Content-Length") or 0); body = self.rfile.read(n) if n else b""
        raw = (self.requestline + "\n" + str(self.headers)).encode("latin1", "replace") + body
        with L: N[0] += 1; c = N[0]
        lf = os.environ.get("ORIGIN_LOG")
        if lf:
            with open(lf, "ab") as f: f.write(b"=== " + self.requestline.encode("latin1", "replace") + b"\n" + str(self.headers).encode("latin1", "replace") + b"--body(%d): " % len(body) + body[:200] + b"\n")
        ids = re.findall(rb"[0-9a-v]{20}[0-9a-z]{13}", raw)
        if self.path.startswith("/slow"): time.sleep(1)
        if ids and ((c in ONLY) if ONLY is not None else c % MOD == 0):
            def go(i=ids[0].decode(), k="http" if c % 4 == 0 else "dns"):
                time.sleep(DELAY); hit(i, k)
            threading.Thread(target=go, daemon=True).start()
        self.send_response(200); self.send_header("Content-Length", "2"); self.end_headers(); self.wfile.write(b"ok")
    do_POST = do_GET
    def handle(self):
        try: super().handle()
        except (BrokenPipeError, ConnectionResetError): pass
ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()

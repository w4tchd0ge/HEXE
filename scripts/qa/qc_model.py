#!/usr/bin/env python3
"""Fake OpenAI-compatible model for the Quick Cast QA (loopback only).
usage: qc_model.py PORT [DELAY_SECS]
POST /v1/chat/completions: if the last message is not a tool result, stream one
propose_cast call (after DELAY); else stream a short prose reply. GET /v1/models lists `fake`."""
import sys, json, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
DELAY = float(sys.argv[2]) if len(sys.argv) > 2 else 0


class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a): pass

    def do_GET(self):
        b = json.dumps({"data": [{"id": "fake"}]}).encode()
        self.send_response(200); self.send_header("Content-Type", "application/json"); self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)

    def do_POST(self):
        n = int(self.headers.get("Content-Length") or 0); body = json.loads(self.rfile.read(n) or b"{}")
        last = (body.get("messages") or [{}])[-1]
        self.send_response(200); self.send_header("Content-Type", "text/event-stream"); self.send_header("Transfer-Encoding", "chunked"); self.end_headers()

        def ev(o):
            d = ("data: " + (json.dumps(o) if o != "[DONE]" else "[DONE]") + "\n\n").encode()
            self.wfile.write(b"%x\r\n" % len(d) + d + b"\r\n"); self.wfile.flush()
        time.sleep(DELAY)
        if last.get("role") == "tool":
            ev({"choices": [{"index": 0, "delta": {"content": "Proposed."}, "finish_reason": None}]})
            ev({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]})
        else:
            args = {"name": "Quote breakers", "rationale": "Quotes often break out of strings.",
                    "payloads": {"kind": "list", "items": ["'", "\"", "%27", "‮"]}, "encoding": "context"}
            ev({"choices": [{"index": 0, "delta": {"tool_calls": [{"index": 0, "id": "c1", "function": {"name": "propose_cast", "arguments": json.dumps(args)}}]}, "finish_reason": None}]})
            ev({"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}]})
        ev("[DONE]")
        self.wfile.write(b"0\r\n\r\n"); self.wfile.flush()


s = ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H); s.daemon_threads = True; s.serve_forever()

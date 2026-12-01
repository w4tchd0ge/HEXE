#!/usr/bin/env python3
"""Local origin for B7 QA. usage: b7_origin.py PORT [tls-cert tls-key]. Never exposes anything but 127.0.0.1."""
import sys, ssl, threading, os, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass
    def raw(self, status, headers, body, ka=False):
        if ka:
            self.wfile.write(b"HTTP/1.1 %d X\r\n" % status + b"\r\n".join(headers) + b"\r\nContent-Length: %d\r\n\r\n" % len(body) + body); return
        self.wfile.write(b"HTTP/1.1 %d X\r\n" % status)
        for h in headers: self.wfile.write(h + b"\r\n")
        self.wfile.write(b"Content-Length: %d\r\nConnection: close\r\n\r\n" % len(body) + body); self.close_connection = True
    def do_GET(self):
        p = self.path.split("?")[0]
        n = int(self.headers.get("Content-Length") or 0); body = self.rfile.read(n) if n else b""
        lf = os.environ.get("ORIGIN_LOG")
        if lf:
            with open(lf, "ab") as f: f.write(b"=== " + self.requestline.encode("latin1", "replace") + b"\n" + str(self.headers).encode("latin1", "replace") + b"--body(%d): " % len(body) + body[:200] + b"\n")
        if p == "/echo": self.raw(200, [b"Content-Type: text/plain"], b"ECHO " + str(self.headers).encode("latin1", "replace") + b"\n" + body)
        elif p.startswith("/ka"): self.raw(200, [b"Content-Type: text/plain"], b"ka ok " + body, ka=True)
        elif p == "/slow": time.sleep(5); self.raw(200, [b"Content-Type: text/plain"], b"slow done")
        elif p == "/huge": self.raw(200, [b"Content-Type: text/plain"], b"B" * (10 * 1024 * 1024))
        elif p == "/resp": self.raw(200, [b"Content-Type: text/plain", b"X-Orig: 1"], b"original-body")
        elif p == "/big": self.raw(200, [b"Content-Type: text/plain"], b"A" * (5 * 1024 * 1024))
        elif p == "/bin": self.raw(200, [b"Content-Type: application/octet-stream"], bytes(range(256)) * 64)
        elif p == "/evil":
            self.raw(200, [b"Content-Type: text/html", b"X-Evil: a\x1b[31mred\x07bell\x1b]52;c;aGFja2Vk\x07end", b"X-Rlo: \xe2\x80\xaeevil"],
                     b"<html><head><title>T\x1b[2J\x07\x1b]52;c;aGFja2Vk\x07\xe2\x80\xaegnp.exe</title></head><body>\x1b[31mred \x1b]0;pwn\x07</body></html>")
        elif p.endswith(".js"): self.raw(200, [b"Content-Type: application/javascript"], b"var a=1;")
        elif p.endswith(".css"): self.raw(200, [b"Content-Type: text/css"], b"a{}")
        elif p == "/json": self.raw(200, [b"Content-Type: application/json"], b'{"a":1}')
        elif p == "/404": self.raw(404, [b"Content-Type: text/html"], b"<title>Not here</title>")
        elif p == "/500": self.raw(500, [b"Content-Type: text/html"], b"<title>Boom</title>")
        elif p == "/302": self.raw(302, [b"Location: /x"], b"")
        else: self.raw(200, [b"Content-Type: text/html"], b"<html><title>Hello " + p.encode("latin1", "replace")[:40] + b"</title></html>")
    do_POST = do_GET
    def handle(self):
        try: super().handle()
        except (BrokenPipeError, ConnectionResetError): pass
if __name__ == "__main__":
    srv = ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H)
    if len(sys.argv) > 3:
        c = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER); c.load_cert_chain(sys.argv[2], sys.argv[3]); srv.socket = c.wrap_socket(srv.socket, server_side=True)
    srv.serve_forever()

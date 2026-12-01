"""EG4 QA origin: echo/hostile loopback servers.
18901/18902/18904 = plain hello origin with Server/X-Powered-By; 18910 = echo param 'c' reflected;
18911 = hostile headers; 18912 = non-HTTP garbage."""
import socket, threading, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs

class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(s, *a): pass
    def do_GET(s):
        b = b"hello " + s.path.encode()
        s.send_response(200); s.send_header("Server", "nginx/1.25.3"); s.send_header("X-Powered-By", "PHP/8.2.1, Express")
        s.send_header("Content-Length", str(len(b))); s.send_header("Content-Type", "text/plain"); s.end_headers(); s.wfile.write(b)
    do_POST = do_GET

class Echo(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(s, *a): pass
    def do_GET(s):
        q = parse_qs(urlparse(s.path).query)
        b = ("echo: " + " ".join(v for vs in q.values() for v in vs)).encode()
        s.send_response(200); s.send_header("Server", "echo/1"); s.send_header("Content-Length", str(len(b))); s.end_headers(); s.wfile.write(b)

HOSTILE = [
 b"Server: a\x01\x02\x03b\x7f\x00c",
 b"Server: \x1b[31mred\x1b[0m \x1b]0;pwned\x07",
 b"X-Powered-By: " + b"A" * 10240,
 b"X-Powered-By: " + b", ".join(b"p%d/%d.0" % (i, i) for i in range(600)),
 b"Server: caf\xe9 \xff\xfe\xc3\x28 \xed\xa0\x80",
 b"Server: one", b"Server: two", b"X-Powered-By: x", b"X-Powered-By: y",
 b"X-Powered-By: \xe2\x80\xae\xe2\x80\x8bRTL/1",
]
def hostile(c):
    try:
        c.settimeout(3); d = b""
        while b"\r\n\r\n" not in d:
            x = c.recv(4096)
            if not x: break
            d += x
        body = b"x"
        c.sendall(b"HTTP/1.1 200 OK\r\n" + b"\r\n".join(HOSTILE) + b"\r\nContent-Length: 1\r\nConnection: close\r\n\r\n" + body)
    except Exception: pass
    finally: c.close()
def garbage(c):
    try:
        c.settimeout(3); c.recv(4096)
        c.sendall(b"\x00\x01\x02SSH-2.0-nothttp\r\n\xff\xfe" * 50)
    except Exception: pass
    finally: c.close()
def raw(port, fn):
    s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", port)); s.listen(64)
    def loop():
        while True:
            c, _ = s.accept(); threading.Thread(target=fn, args=(c,), daemon=True).start()
    threading.Thread(target=loop, daemon=True).start()
for a, p, h in [("127.0.0.1", 18901, H), ("127.0.0.2", 18902, H), ("127.0.0.4", 18901, H), ("127.0.0.1", 18910, Echo)]:
    s = ThreadingHTTPServer((a, p), h); threading.Thread(target=s.serve_forever, daemon=True).start()
raw(18911, hostile); raw(18912, garbage)
threading.Event().wait()

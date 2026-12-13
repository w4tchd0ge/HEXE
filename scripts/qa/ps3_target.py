#!/usr/bin/env python3
# Synthetic data only, generated from fixed seeds; talks to 127.0.0.1 only.
"""PS3 (piece store) QA: a loopback-only target with HTML, JSON, gzip, binary,
cookies and a reflecting endpoint. Usage: ps3_target.py PORT"""
import gzip, http.server, json, random, sys, urllib.parse

BOILER = ("<html><head><title>PS3 shop</title><style>" + "body{font:14px sans-serif}" * 40 +
          "</style></head><body><nav>" + "".join('<a href="/page/%d">p%d</a> ' % (i, i) for i in range(60)) + "</nav>\n")


def page(n):
    r = random.Random(n)
    uniq = "".join(r.choice("abcdefghij") for _ in range(400))
    extra = ""
    if n == 7:
        extra = "<p>HtmlBodyNeedleQ7 is here</p>\n<p>spanning alpha\nbeta break</p>\n"
    if n == 9:
        extra = "<p>MiXeDCaseNeedle</p>\n"
    return (BOILER + "<main><h1>Page %d</h1><p>%s</p>%s</main></body></html>\n" % (n, uniq, extra)).encode()


class Hd(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def reply(self, code, body, ctype, extra=()):
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        for k, v in extra:
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        u = urllib.parse.urlsplit(self.path)
        q = dict(urllib.parse.parse_qsl(u.query))
        p = u.path
        if p == "/":
            self.reply(200, page(0), "text/html", [("Set-Cookie", "session=SessCookieVal123; Path=/")])
        elif p.startswith("/page/"):
            self.reply(200, page(int(p[6:] or 0)), "text/html; charset=utf-8")
        elif p.startswith("/api/item/"):
            n = int(p[10:] or 0)
            body = json.dumps({"id": n, "name": "item %d" % n, "jsonToken": "JsonNeedleZ%d" % (n % 3),
                               "tags": ["a", "b"], "pad": "x" * (n % 50)}).encode()
            self.reply(200, body, "application/json", [("X-Ps3-Hdr", "HdrNeedleK")])
        elif p == "/bin.gz":
            r = random.Random(42)
            raw = bytes(r.getrandbits(8) for _ in range(3000)) + b"GzInnerToken" + b"\x00" * 2000
            self.reply(200, gzip.compress(raw, mtime=0), "application/octet-stream", [("Content-Encoding", "gzip")])
        elif p == "/img.png":
            r = random.Random(7)
            self.reply(200, b"\x89PNG\r\n\x1a\n" + bytes(r.getrandbits(8) for _ in range(20000)), "image/png")
        elif p.startswith("/big/"):
            # /big/<n>?kb=K: K KiB, half seeded-random bytes, half text unique to n
            n, kb = int(p[5:] or 0), int(q.get("kb", "200"))
            r = random.Random(n)
            half = kb * 512
            body = r.randbytes(half) + (("row %d " % n) * (half // 6 + 1)).encode()[:half]
            self.reply(200, body, "application/octet-stream")
        elif p == "/reflect":
            self.reply(200, ("<html><body>You said: %s</body></html>" % q.get("q", "")).encode(), "text/html")
        else:
            self.reply(404, b"not found", "text/plain")

    def do_POST(self):
        n = int(self.headers.get("Content-Length") or 0)
        data = self.rfile.read(n)
        self.reply(200, b'{"ok":true,"echo":' + json.dumps(data.decode("latin-1")).encode() + b"}",
                   "application/json", [("Set-Cookie", "auth=AuthCookieZ; HttpOnly")])

    def log_message(self, *a):
        pass


http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Hd).serve_forever()

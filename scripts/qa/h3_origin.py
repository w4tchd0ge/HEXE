#!/usr/bin/env python3
"""Local origin for H3 abuse tests (127.0.0.1 only). Paths: /a8 /b8 (8 MiB, one byte differs per ~64 KiB),
/big (9 MiB), /alt1 /alt2 (alternating bytes), /rnd1 /rnd2 (random 1 MiB), /bin, /esc, /utf16, /badutf8, /gz."""
import sys, os, random, gzip
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MIB = 1 << 20


def body(path):
    if path == "/a8": return (b"".join(b"w%d " % (i % 1000) for i in range(8 * MIB // 4)) + b"x" * 8 * MIB)[:8 * MIB - 400]
    if path == "/b8": return body("/a8").replace(b"w7 ", b"W7 ", 5000)
    if path == "/big": return b"x" * (9 * MIB)
    if path == "/alt1": return b"ab" * (MIB // 2)
    if path == "/alt2": return b"ba" * (MIB // 2)
    if path == "/rnd1": return random.Random(1).randbytes(MIB)
    if path == "/rnd2": return random.Random(2).randbytes(MIB)
    if path == "/bin": return bytes(range(256)) * 8
    if path == "/bin2": return bytes(range(255, -1, -1)) * 8
    if path == "/esc": return b"safe \x1b[31mRED\x1b[0m \x1b]0;pwned\x07 \xe2\x80\xae evil\xe2\x80\xac \x00 nul \x9b31m end\r\nline2\x1b]52;c;aGk=\x07"
    if path == "/esc2": return b"safe \x1b[32mGRN\x1b[0m \x1b]0;pwned2\x07 \xe2\x80\xae evil\xe2\x80\xac \x00 nul \x9b32m end\r\nline2 changed\x1b]52;c;aGk=\x07"
    if path == "/utf16": return "hello wörld ‮ bidi".encode("utf-16")
    if path == "/badutf8": return b"ok \xff\xfe\xc3\x28 \xed\xa0\x80 tail"
    return b"hello " + path.encode()


class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def do_GET(self):
        b = body(self.path.split("?")[0])
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", str(len(b)))
        self.end_headers()
        try: self.wfile.write(b)
        except OSError: pass

    def log_message(self, *a): pass


if __name__ == "__main__":
    ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()

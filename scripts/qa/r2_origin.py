#!/usr/bin/env python3
"""R2 render QA origin: serves varied encodings/bodies. argv: port."""
import sys, gzip, zlib, socketserver, http.server, json, io, time
port = int(sys.argv[1])
try:
    import brotli
except Exception:
    brotli = None
JSON = json.dumps({"hello": "world", "n": list(range(30))}).encode()
HTML = b"<!doctype html><html><title>Login</title><body><h1>Hi</h1></body></html>"
# zstd: raw-block frame with content "zstd-decoded-MARKER"
ZP = b"zstd-decoded-MARKER"
ZSTD = b"\x28\xb5\x2f\xfd" + b"\x20" + bytes([len(ZP)]) + bytes([((len(ZP) << 3) | 1) & 0xff, (len(ZP) >> 5) & 0xff, 0]) + ZP


def br_raw(d):
    # brotli uncompressed meta-block: WBITS=0(1b) ISLAST=0 MNIBBLES=00 MLEN-1(16b) ISUNCOMP=1
    v = 0 | (0 << 1) | (0 << 2) | ((len(d) - 1) << 4) | (1 << 20)
    return v.to_bytes(3, "little") + d + b"\x03"


def body_for(p):
    if p.startswith("/json"): return "application/json", JSON, {}
    if p.startswith("/gzip"): return "application/json", gzip.compress(JSON), {"Content-Encoding": "gzip"}
    if p.startswith("/deflate"): return "application/json", zlib.compress(JSON), {"Content-Encoding": "deflate"}
    if p.startswith("/br"):
        return "application/json", (brotli.compress(JSON) if brotli else br_raw(JSON)), {"Content-Encoding": "br"}
    if p.startswith("/zstd"): return "text/plain", ZSTD, {"Content-Encoding": "zstd"}
    if p.startswith("/html"): return "text/html", HTML, {}
    if p.startswith("/svg"): return "image/svg+xml", b"<svg xmlns='http://www.w3.org/2000/svg'><rect/></svg>", {}
    if p.startswith("/png"): return "image/png", b"\x89PNG\r\n\x1a\n" + bytes(range(256)) * 4, {}
    if p.startswith("/pdf"): return "application/pdf", b"%PDF-1.4\n1 0 obj<<>>endobj\n%%EOF", {}
    if p.startswith("/bin"): return "application/octet-stream", bytes(range(256)) * 8, {}
    if p.startswith("/text"): return "text/plain", b"plain text MARKER\nline2\n", {}
    if p.startswith("/evil"):
        return "text/plain", b"A\x1b]52;c;SGVsbG8=\x07B\x1b[2JC\xc2\x9b31mD\xe2\x80\xaeRTL\xe2\x80\x8bZW\x00NUL\xff\xfe badutf8 END-EVIL\n", {}
    if p.startswith("/long"): return "text/plain", b"x" * 20000 + b"ENDOFLONGLINE", {}
    if p.startswith("/utf16"): return "text/plain; charset=utf-16", "\ufeffhello utf16 MARKER \u00e9\u4e2d".encode("utf-16"), {}
    if p.startswith("/big50"): return "text/plain", (b"line of text 0123456789\n" * 2200000)[:50 << 20], {}
    if p.startswith("/bigbin"): return "application/octet-stream", bytes(range(256)) * (50 << 12), {}
    if p.startswith("/lie"): return "image/png", HTML, {}
    if p.startswith("/slow"):
        time.sleep(float(p.split("=")[-1]) if "=" in p else 1)
        return "text/plain", b"slow " + p.encode(), {}
    return "text/plain", b"default " + p.encode(), {}


class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        p = self.path
        if p.startswith("/chunked") or p.startswith("/badchunk"):
            self.send_response(200); self.send_header("Content-Type", "text/plain"); self.send_header("Transfer-Encoding", "chunked"); self.end_headers()
            if p.startswith("/badchunk"):
                self.wfile.write(b"5\r\nhello\r\nZZZ\r\nxx\r\n99999999999\r\nabc"); self.wfile.flush(); self.close_connection = True; return
            for c in (b"hello ", b"chunked ", b"world"):
                self.wfile.write(b"%x\r\n%s\r\n" % (len(c), c))
            self.wfile.write(b"0\r\n\r\n"); return
        if p.startswith("/bomb"):
            buf = io.BytesIO(); g = gzip.GzipFile(fileobj=buf, mode="wb", compresslevel=9)
            z = bytes(1 << 20)
            for _ in range(64): g.write(z)
            g.close(); b = buf.getvalue()
            self.send_response(200); self.send_header("Content-Type", "text/plain"); self.send_header("Content-Encoding", "gzip"); self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b); return
        ct, b, h = body_for(p)
        self.send_response(200); self.send_header("Content-Type", ct)
        for k, v in h.items(): self.send_header(k, v)
        self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
    do_POST = do_GET

    def log_message(self, *a): pass


class T(socketserver.ThreadingMixIn, http.server.HTTPServer): daemon_threads = True; allow_reuse_address = True


T(("127.0.0.1", port), H).serve_forever()

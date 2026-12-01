#!/usr/bin/env python3
"""Loopback-only origin for capB: serves a real PNG (/img.png) and an SVG (/pic.svg). Usage: capB_origin.py PORT"""
import struct, sys, zlib
from http.server import BaseHTTPRequestHandler, HTTPServer

def png(w=96, h=64):
    raw = b"".join(b"\x00" + b"".join(bytes((x * 255 // w, y * 255 // h, 160)) for x in range(w)) for y in range(h))
    def chunk(t, d):
        c = struct.pack(">I", len(d)) + t + d
        return c + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")

SVG = b'<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="#246"/><circle cx="60" cy="40" r="25" fill="#fc3"/></svg>'

class H(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.startswith("/pic.svg"):
            body, ct = SVG, "image/svg+xml"
        else:
            body, ct = png(), "image/png"
        self.send_response(200)
        self.send_header("Content-Type", ct)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *a):
        pass

HTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()

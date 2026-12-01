#!/usr/bin/env python3
"""R5 QA origin (127.0.0.1 only). argv: port listener_port. Pages: /normal /egress /slow /meta."""
import sys, time, http.server
port = int(sys.argv[1]); lp = sys.argv[2] if len(sys.argv) > 2 else "1"
H = "text/html; charset=utf-8"
P = {
 "/normal": b"<html><body style='background:#fde'><h1>R5 NORMAL PAGE</h1><p>Hello <b>chromium</b> render.</p><table border=1><tr><td>a</td><td>b</td></tr></table></body></html>",
 "/egress": ("<html><head><link rel=stylesheet href='http://127.0.0.1:%s/css'></head><body><h1>EGRESS</h1><img src='http://127.0.0.1:%s/img.png'><img src='http://localhost:%s/img2.png'><iframe src='http://127.0.0.1:%s/frame'></iframe><video src='http://127.0.0.1:%s/v' poster='http://127.0.0.1:%s/p'></video><div style=\"background:url(http://127.0.0.1:%s/bg)\">x</div><form action='http://127.0.0.1:%s/f'><input></form><object data='http://127.0.0.1:%s/o'></object></body></html>" % ((lp,) * 9)).encode(),
 "/meta": ("<html><head><meta http-equiv=refresh content='0;url=http://127.0.0.1:%s/nav'></head><body>META</body></html>" % lp).encode(),
}

P["/heavy"] = (b"<html><body style='margin:0'>" + b"<div style='width:1800px;height:1800px;filter:blur(60px) drop-shadow(0 0 80px red);box-shadow:0 0 300px blue;background:radial-gradient(red,blue);margin:-1700px 0 0 0'>" * 3000 + b"</div>" * 3000 + b"</body></html>")


class Hd(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(s):
        p = s.path.split("?")[0]
        if p == "/slow":
            s.send_response(200); s.send_header("Content-Type", H); s.send_header("Content-Length", "100000"); s.end_headers()
            s.wfile.write(b"<html><body><h1>SLOW"); s.wfile.flush()
            time.sleep(600); return
        b = P.get(p, b"nf")
        s.send_response(200); s.send_header("Content-Type", H); s.send_header("Content-Length", str(len(b))); s.end_headers(); s.wfile.write(b)

    def log_message(s, *a): pass


http.server.ThreadingHTTPServer(("127.0.0.1", port), Hd).serve_forever()

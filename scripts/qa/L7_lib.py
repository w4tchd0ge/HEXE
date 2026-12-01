exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
import json
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))
SEEN = []


class App(http.server.BaseHTTPRequestHandler):
    def _h(self):
        n = int(self.headers.get("Content-Length") or 0)
        b = self.rfile.read(n) if n else b""
        SEEN.append((self.command, self.path, dict(self.headers), b))
        self.send_response(200); self.send_header("Content-Length", "5"); self.end_headers(); self.wfile.write(b"hello")
    do_GET = do_POST = _h

    def log_message(self, *a): pass


def app(port):
    s = http.server.ThreadingHTTPServer(("127.0.0.1", port), App)
    threading.Thread(target=s.serve_forever, daemon=True).start(); return s


def curl(h, url, *hdr, data=None, extra=()):
    a = ["curl", "-s", "-m", "8", "-x", "http://127.0.0.1:%d" % h.port, "-o", "/dev/null"]
    for x in hdr: a += ["-H", x]
    if data: a += ["-d", data]
    a += list(extra) + [url]
    return subprocess.run(a, capture_output=True, text=True, env={"PATH": os.environ["PATH"]})


def scr(h, label=""): show(h, 1, rows, label)


def goto_urls(h, PORT):
    to_services(h); import_file(h, J + "/scan.xml"); run_ffuf(h, PORT); sel(h, PORT)
    h.send(b"\x1b[C", .5)
    for x, y in h.find(r"URLs · \d"):
        if y > 3: h.click(x + 2, y, t=.4); break

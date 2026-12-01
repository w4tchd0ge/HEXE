exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
import json, http.server, threading
cols = int(os.environ.get("COLS", "120")); rows = int(os.environ.get("ROWS", "40"))
LOG = []


def serve2(port):
    class Hd(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            LOG.append((port, self.path, self.headers.get("Cookie")))
            self.send_response(200); self.send_header("Set-Cookie", "sess=S%d; Path=/" % port)
            self.send_header("Content-Length", "2"); self.end_headers(); self.wfile.write(b"ok")
        def log_message(self, *a): pass
    s = http.server.ThreadingHTTPServer(("127.0.0.1", port), Hd)
    threading.Thread(target=s.serve_forever, daemon=True).start()


P1 = freeport(); P2 = freeport(); serve2(P1); serve2(P2)
SC = '[[include]]\nhost = "localhost"\npath = "/api"\n\n[[include]]\nhost = "127.0.0.1"\npath = "/api"\n\n[[include]]\nhost = "127.0.0.1"\nport = %d\n\n[[exclude]]\npath = "/api/logout"\n' % P2
h = s5boot(rows, cols, scope=SC)
paths = ["api/users", "api/logout", "api/logout/x", "admin", "api/orders", "apix", "static/a.js"]
res = [{"url": "@BASE@" + p, "status": 200, "length": 10 + i} for i, p in enumerate(paths)]
fake_ffuf_json(json.dumps({"commandline": "x", "results": res}))
nmap_xml(J + "/scan.xml", [(P1, "http", False), (P2, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
for p in (P1, P2):
    subprocess.run(["curl", "-s", "-4", "-H", "Cookie: sess=C%d" % p, "-H", "Authorization: Bearer T%d" % p, "-x", "http://127.0.0.1:%d" % h.port, "http://localhost:%d/login" % p], capture_output=True)
h.pump(1.0)
LOG.clear()


def openurls(port):
    sel(h, port)
    h.send(b"\x1b[C", .5)
    for x, y in h.find(r"URLs · \d"):
        if y > 3: h.click(x + 2, y, t=.4); break
    h.send(ENTER, .8)


def rmenu(item, x=20, y=7):
    h.click(x, y, b=2, t=.5)
    for xx, yy in h.find(item):
        if xx > 15: h.click(xx + 1, yy, t=.8); return True
    print("NO ITEM", item); return False


run_ffuf(h, P1)
print("LOG after ffuf:", LOG)
openurls(P1)
show(h, 3, 16, "table")
for i in range(7): h.send(b" ", .15)
show(h, 3, 16, "marked")
rmenu("Replay 7 marked")
show(h, 1, rows, "confirm")
show(h, 14, 26, "confirm body")
import re as _re
for x, y in h.find(r"session"): print("session at", x, y)

def replay(session):
    rmenu("Replay 7 marked")
    if not session: h.click(51, 21, t=.4); show(h, 19, 23, "toggled")
    LOG.clear(); h.send(ENTER, 4.0)
    print("SESSION", session, "LOG", LOG); print(h.lines()[rows-1])
# second replay in this same dialog was cancelled? first dialog still open: cancel it
h.send(b"\x1b", .4)
replay(True)
replay(False)
h.send(b"\x1b", .6)
LOG.clear(); run_ffuf(h, P2); print("ffuf2 LOG", LOG); show(h, 1, 12, "after esc/ffuf2")
openurls(P2); show(h, 3, 14, "table2")
for i in range(7): h.send(b" ", .15)
replay(True)

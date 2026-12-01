exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L7_lib.py")).read())
# Replay with session: confirm wording, default tick, what reaches the server, Stop.
TPL = os.environ.get("TPL", "session")
SLOW = os.environ.get("SLOW")
class Slow(App):
    def _h(self):
        if SLOW and self.path.startswith("/slow"): time.sleep(.6)
        App._h(self)
    do_GET = do_POST = _h
PORT = freeport()
srv = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), Slow)
threading.Thread(target=srv.serve_forever, daemon=True).start()
scope = '[[include]]\nhost = "127.0.0.1"\n\n[[include]]\nhost = "localhost"\n\n[[exclude]]\npath = "/secret"\n'
h = s5boot(rows, cols, scope=scope, cfg_extra='[target]\nurl_template = "%s"\n' % TPL)
A = "http://127.0.0.1:%d" % PORT
curl(h, A + "/account", "Cookie: sid=GOOD", "Authorization: Bearer GOODTOK")
SEEN.clear()
res = [{"url": "@BASE@admin", "status": 200, "length": 1}, {"url": "@BASE@secret/x", "status": 200, "length": 2}, {"url": "@BASE@secret", "status": 200, "length": 2}]
if SLOW: res += [{"url": "@BASE@slow%d" % i, "status": 200, "length": 3} for i in range(30)]
fake_ffuf_json(json.dumps({"commandline": "x", "results": res}), base=A + "/")
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml"); run_ffuf(h, PORT); sel(h, PORT)
h.send(b"\x1bm", .8)
for _ in range(2): h.send(DOWN, .15)   # Run submenu -> Send example, Replay
scr(h, "menu")
h.send(ENTER, 1.0); scr(h, "confirm")
if os.environ.get("UNTICK"): h.send(b" ", .3); scr(h, "unticked")
if os.environ.get("CANCEL"):
    h.send(b"\x1b", .5)
else:
    h.send(ENTER, 2.0 if not SLOW else 1.0); scr(h, "running")
    if SLOW:
        h.send(b"\x1bm", .8); scr(h, "menu while replaying")
        for _ in range(2): h.send(DOWN, .15)
        h.send(ENTER, 1.0); scr(h, "after stop activation")
        n1 = len(SEEN); h.pump(3); print("seen before/after pause", n1, len(SEEN))
    h.pump(3)
print("SEEN", [(c, p, h_.get("Cookie"), h_.get("Authorization")) for c, p, h_, b in SEEN])
scr(h, "end")
h.quit()

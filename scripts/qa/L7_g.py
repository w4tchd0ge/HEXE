exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L7_lib.py")).read())
PORT = freeport(); app(PORT)
h = s5boot(rows, cols)
A = "http://127.0.0.1:%d" % PORT
r = curl(h, A + "/account?x=1", "Cookie: sid=abc123", "Authorization: Bearer T0KEN", "If-None-Match: etag1", "Range: bytes=0-1", "X-Custom: yes", "Connection: X-Hop", "X-Hop: gone", data="user=bob&pw=secret")
print("curl", r.returncode, r.stderr, len(SEEN)); SEEN.clear()
fake_ffuf_json('{"commandline":"x","results":[{"url":"@BASE@admin","status":301,"length":169},{"url":"@BASE@robots.txt","status":200,"length":42}]}', base=A + "/")
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
goto_urls(h, PORT); scr(h, "urls")
h.send(ENTER, 1.0)
M = os.environ.get("MODE", "enter")
if M == "ctrlr": h.send(b"\x12", 1.2)
elif M == "enter": h.send(ENTER, 1.2)
elif M == "dbl":
    for x, y in h.find(r"/admin"):
        if y > 4: h.dbl(x + 1, y); break
h.pump(.8); h.goto("Recast"); scr(h, "after " + M)
for r_, c_ in ((16,60),(24,70),(60,200),(8,20),(24,80)):
    h.size(r_, c_); h.sc.resize(r_, c_); h.pump(.8); show(h, 1, r_, "resize %dx%d" % (c_, r_))
h.send(b"\x1bt", 1.0); scr(h, "picker")
h.send(ENTER, .8); scr(h, "after pick")
h.send(b"\x1bt", .8); h.send(b"\x1b[B", .3); h.send(b"\x1b[B", .3); h.send(ENTER, .8); scr(h, "plain pick")
h.send(b"\x1a", .8); scr(h, "undo")
print("SEEN after open:", len(SEEN))
h.quit()

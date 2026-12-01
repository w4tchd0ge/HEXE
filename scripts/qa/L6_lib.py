exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
import json
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24")); N = int(os.environ.get("N", "2500"))
PORT = freeport(); srv = serve(PORT)
h = s5boot(rows, cols)
res = []
for i in range(N):
    k = i % 10
    if k < 5: res.append({"url": "@BASE@p%d" % i, "status": 404, "length": 1234, "words": 10, "lines": 3, "content-type": "text/html"})
    elif k == 5: res.append({"url": "@BASE@r%d" % i, "status": 301, "length": 169, "words": 5, "lines": 8, "redirectlocation": "@BASE@r%d/" % i})
    elif k == 6: res.append({"url": "@BASE@api/x%d.json" % i, "status": 200, "length": 40 + i, "words": 20 + i % 5, "lines": 1, "content-type": "application/json"})
    elif k == 7: res.append({"url": "@BASE@adm%d" % i, "status": 403, "length": 10, "words": 2, "lines": 1})
    elif k == 8: res.append({"url": "@BASE@api/logout", "status": 200, "length": 7, "words": 1, "lines": 1})
    else: res.append({"url": "@BASE@h%d\u001b[31m‮evil\u0007" % i, "status": 500, "length": 9, "words": 1, "lines": 1})
res.append({"url": "@BASE@md/a`b*c_d~e|f!(g)?q=[x](http://evil.example/p)&r=<i>", "status": 200, "length": 5, "content-type": "text/html"})
res.append({"url": "@BASE@%e2%80%aeabc‮\u0000nul", "status": 200, "length": 1})
js = json.dumps({"commandline": "x", "results": res})
fake_ffuf_json(js, base="http://127.0.0.1:%d/" % PORT)
nmap_xml(J + "/scan.xml", [(PORT, "http", False), (PORT+1, "ssh", False)])
to_services(h); import_file(h, J + "/scan.xml")
run_ffuf(h, PORT)
sel(h, PORT)
h.send(b"\x1b[C", .5)
if os.environ.get("MOUSE"):
    for x, y in h.find(r"URLs · \d"):
        if y > 3: h.dbl(x + 2, y)
        break
else:
    for x, y in h.find(r"URLs · \d"):
        if y > 3: h.click(x + 2, y, t=.4); break
    h.send(ENTER, .8)
h.pump(.6)
def typ(s, t=.5): h.send(s.encode(), t)
def f(s):
    h.send(b"x", .2); h.send(b"/", .3); typ(s, .3); h.send(ENTER, .6)
def k(b, t=.4): h.send(b, t)

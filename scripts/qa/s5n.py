exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
import json
PORT = freeport(); srv = serve(PORT)
cols = int(os.environ.get("COLS", "120")); rows = int(os.environ.get("ROWS", "40"))
h = s5boot(rows, cols)
fake_ffuf_json(json.dumps({"results": [{"url": "@BASE@p%d" % i, "status": 200 + i} for i in range(4)]}), base="http://localhost:%d/" % PORT)
nmap_xml(J + "/scan.xml", [(PORT, "http", False), (8443, "http", True)])
to_services(h); import_file(h, J + "/scan.xml")
run_ffuf(h, PORT)
h.send(b"\x1b[C", .5); h.send(DOWN, .6)
h.send(b"\x1bm", .8)
for i, l in enumerate(h.lines()):
    if "Replay ffuf" in l: print("menu row:", l.strip())
# select the Replay row by clicking it
print("click menu replay row:", h.clickt(r"Replay ffuf hits", dx=3, t=1.0))
show(h, 12, 28, "confirm")
h.send(b"y", 2.0); print(h.sc.lines()[rows - 1], len(HITS))
h.send(b"\x1b2", 1.0)
for i, l in enumerate(h.lines()):
    if 2 <= i <= 9: print("PROXY", l[:100])
h.send(b"\x1b9", 1.0)
for l in h.lines():
    if "ffuf" in l: print("row:", l.strip()[:150])
h.send(DOWN, .5); h.send(ENTER, .8)
for i, l in enumerate(h.lines()):
    if i > 20 and l.strip(): print(i + 1, l[:130])
h.quit()

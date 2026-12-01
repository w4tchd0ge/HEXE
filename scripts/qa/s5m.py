exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
import json
PORT = freeport(); srv = serve(PORT)
cols = int(os.environ.get("COLS", "120")); rows = int(os.environ.get("ROWS", "40"))
h = s5boot(rows, cols)
fake_ffuf_json(json.dumps({"results": [{"url": "@BASE@p%d" % i, "status": 200 + i} for i in range(4)]}), base="http://localhost:%d/" % PORT)
nmap_xml(J + "/scan.xml", [(PORT, "http", False), (8443, "http", True)])
to_services(h); import_file(h, J + "/scan.xml")
sel(h, PORT)
# right-click menu then click example row
pos = [p for p in h.find(str(PORT)) if p[1] > 3][0]
h.click(pos[0], pos[1], 2, .8)
print("click example row:", h.clickt(r"Send example request", dx=3, t=1.0)); print(h.sc.lines()[rows - 1])
# palette action
h.send(b"\x10", .3); h.send(b"example request", .6); show(h, 1, 8, "palette"); h.send(ENTER, 1.0); print(h.sc.lines()[rows - 1])
print("hits (must be 0):", len(HITS))
h.send(b"\x1b3", .8); show(h, 1, 8, "recast tabs")
h.send(b"\x1b5", .8)
run_ffuf(h, PORT)
h.send(b"\x1b[C", .5); h.send(DOWN, .6)
h.clickt(r"\[ Replay through hexe", dx=3, t=1.0); show(h, 10, rows - 3, "confirm");
h.send(b"y", 1.5); print(h.sc.lines()[rows - 1], len(HITS))
h.send(b"\x1b9", 1.0); show(h, 1, 14, "logger")
for l in h.lines():
    if "ffuf" in l:
        x = l.find("ffuf"); print("row:", l.strip()[:150]); break
# select first logger row, see its request
h.send(DOWN, .5); h.send(ENTER, .8); show(h, 1, rows, "logger detail")
h.quit()

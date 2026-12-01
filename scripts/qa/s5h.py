exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
import json
PORT = freeport(); srv = serve(PORT)
rows = 40
h = s5boot(rows, 120, scope='[[include]]\nhost = "127.0.0.1"\n')
fake_ffuf_json(json.dumps({"results": [{"url": "@BASE@p%d" % i, "status": 200} for i in range(5)]}))
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
sel(h, PORT)
h.send(b"\x1bm", .8); h.send(ENTER, .8); h.send(ENTER, 1.0); h.send(b"\t", .3); h.send(ENTER, 3.0)   # Run anyway
print(h.sc.lines()[rows - 1])
h.send(b"\x1b[C", .5); h.send(DOWN, .6)
h.clickt(r"\[ Replay through hexe", dx=3, t=1.0); print("toast:", h.sc.lines()[rows - 1])
show(h, 12, 30, "dialog?")
print("hits:", len(HITS))
# menu row too
h.send(b"\x1bm", .6)
for l in h.lines():
    if "Replay ffuf" in l: print("menu row:", l.strip())
h.send(b"\x1b", .3)
h.quit()

exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
import json
cols = int(sys.argv[1]) if len(sys.argv) > 1 else 120; rows = int(sys.argv[2]) if len(sys.argv) > 2 else 40
N = int(sys.argv[3]) if len(sys.argv) > 3 else 30
PORT = freeport(); srv = serve(PORT)
h = s5boot(rows, cols)
res = [{"url": "@BASE@p%d" % i, "status": 200, "length": i} for i in range(N)]
res += [{"url": "@BASE@x", "status": 200}, {"url": "http://evil.example/x", "status": 200}, {"url": "http://127.0.0.2:%d/oos" % PORT, "status": 200}]
fake_ffuf_json(json.dumps({"results": res}))
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
run_ffuf(h, PORT)
h.send(b"\x1b[C", .5); h.send(DOWN, .6)
h.clickt(r"\[ Replay through hexe", dx=3, t=.8)
show(h, 12, 30, "replay confirm"); print(h.sc.lines()[rows - 1])
h.send(ENTER, .6); show(h, 3, 14, "replaying"); print(h.sc.lines()[rows - 1])
print("again while running ->"); h.clickt(r"\[ Replay", dx=3, t=.6); print(h.sc.lines()[rows - 1])
h.send(b"\x1bm", .6); show(h, 3, 20, "menu while replaying")
h.send(b"\x1b", .3)
h.pump(3); print("hits so far:", len(HITS))
h.wait("Replayed", 30); print(h.sc.lines()[rows - 1], "hits", len(HITS), set(x[1].get("Host") for x in HITS))
h.quit()

exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
import json
PORT = freeport(); srv = serve(PORT)
cols = int(os.environ.get("COLS", "120")); rows = int(os.environ.get("ROWS", "40"))
case = sys.argv[1]
h = s5boot(rows, cols)
B = "@BASE@"
if case == "weird":
    res = [{"url": B + "a\x1b[2J\x1b]52;c;aGk=\x07b", "status": 200, "length": 1, "redirectlocation": "\x1b[31mred\x1b[0m\x1b]0;pwn\x07"},
           {"url": B + "‮exe.txt", "status": 301, "length": 2},
           {"url": B + "x" * 100000, "status": 200},
           {"url": B + "p?q=1#f", "status": 200}, {"url": B + "../../etc/passwd", "status": 200},
           {"url": B + "%00%0d%0aInjected: 1", "status": 200},
           {"url": "http://localhost:%d@evil.example/" % PORT, "status": 200},
           {"url": "http://user:pw@localhost:%d/cred" % PORT, "status": 200},
           {"url": "javascript:alert(1)", "status": 200}, {"url": "file:///etc/passwd", "status": 200},
           {"url": "//evil.example/x", "status": 200}, {"url": "http://LOCALHOST:%d/UP" % PORT, "status": 999999999999},
           {"url": B + "ok", "status": "x", "length": -5}, {"url": None}, 7, {"url": B + "\u0000nul", "status": 200}]
    fake_ffuf_json(json.dumps({"results": res}))
elif case == "huge":
    res = [{"url": B + "p%d" % i, "status": 200, "length": i} for i in range(30000)]
    fake_ffuf_json(json.dumps({"results": res}), base="http://localhost:%d/" % PORT)
elif case.startswith("n"):
    res = [{"url": B + "p%d" % i, "status": 200, "length": i} for i in range(int(case[1:]))]
    fake_ffuf_json(json.dumps({"results": res}), base="http://localhost:%d/" % PORT)
elif case == "garbage":
    fake_ffuf_json('{"results": [{"url": "@BASE@a", "status": 200}')   # truncated JSON
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
run_ffuf(h, PORT)
print(h.sc.lines()[rows - 1])
if os.environ.get("JOBS"):
    h.pump(2); h.send(b"\x1bJ", 1.0); show(h, 1, 30, "jobs"); h.send(ENTER, 1.0); show(h, 1, 30, "job results"); h.quit(); sys.exit()
h.send(b"\x1b[C", .5); h.send(DOWN, 1.0); show(h, 3, rows - 2, "URLs detail")
print("raw control chars reaching the terminal:", h.sc.ctl)
raw = h.raw
for bad in (b"\x1b]52", b"\x1b]0;pwn", b"\x1b[2J\x1b]52"):
    print(bad, "in raw output:", bad in raw)
h.clickt(r"\[ Replay through hexe", dx=3, t=1.5); show(h, 12, 28, "confirm"); print(h.sc.lines()[rows - 1])
h.send(ENTER, 1.0)
h.wait("Replayed|stopped", 60 if case != "huge" else 5)
print(h.sc.lines()[rows - 1]); print("hits:", [(p[:40], hd.get("Host")) for p, hd in HITS][:20], len(HITS))
print("alive", h.alive(), "rss MB", h.rss())
h.quit()

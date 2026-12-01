exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
import json
which = sys.argv[1:]
PORT = freeport(); srv = serve(PORT); CLOSED = freeport()
rows = 40
if "fail" in which:
    h = s5boot(rows, 120)
    fake_ffuf_json(json.dumps({"results": [{"url": "@BASE@p%d" % i, "status": 200} for i in range(20)]}))
    nmap_xml(J + "/scan.xml", [(CLOSED, "http", False)])
    to_services(h); import_file(h, J + "/scan.xml")
    run_ffuf(h, CLOSED)
    h.send(b"\x1b[C", .5); h.send(DOWN, .6)
    h.clickt(r"\[ Replay through hexe", dx=3, t=.8); h.send(ENTER, .5)
    t0 = time.time(); ok = h.wait("Replay stopped|Replayed", 40); print("done:", ok, round(time.time() - t0, 1), h.sc.lines()[rows - 1])
    show(h, 3, 12, "after")
    h.send(b"\x1b9", 1.0); show(h, 1, 16, "logger? (alt+9)")
    h.quit()
if "scope" in which:
    h = s5boot(rows, 120)
    fake_ffuf_json(json.dumps({"results": [{"url": "@BASE@p%d" % i, "status": 200} for i in range(5)]}))
    nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
    to_services(h); import_file(h, J + "/scan.xml")
    run_ffuf(h, PORT)
    # now remove scope: rewrite scope.toml to exclude localhost; use Scope tab? use file + reload
    open(J + "/data/projects/default/scope.toml", "w").write('[[include]]\nhost = "10.99.99.99"\n')
    h.pump(1.5)
    h.send(b"\x1b[C", .5); h.send(DOWN, .6)
    h.clickt(r"\[ Replay through hexe", dx=3, t=.8); print(h.sc.lines()[rows - 1])
    show(h, 3, 12, "scope-gate")
    h.send(b"\x1bm", .6); show(h, 3, 16, "menu"); h.send(b"\x1b", .3)
    print("hits:", len(HITS))
    h.quit()

exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L14_lib2.py")).read())
import json
# URL tally + natural sort: 2 kept, 10 invalid, 4 for another host
PORT = freeport()
h = s5boot(rows, cols, scope=SCOPE)
hits = [{"url": "@BASE@a10", "status": 200}, {"url": "@BASE@a2", "status": 200}, {"url": "@BASE@a1", "status": 200}, {"url": "@BASE@a9", "status": 200}]
hits = hits[:2]
hits += [{"url": "javascript:alert(%d)" % i, "status": 200} for i in range(5)] + [{"url": "ftp://x/%d" % i, "status": 200} for i in range(5)]
hits += [{"url": "http://evil.example/%d" % i, "status": 200} for i in range(4)]
fake_ffuf_json(json.dumps({"results": hits}))
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
run_ffuf(h, PORT)
print("TOASTS:", watch(h, 3))
show(h, 1, rows, "after run")
sel(h, PORT); h.pump(.5)
h.send(b"\x1b[C", .5); h.clickt(r"URLs . 2", ymin=4, t=.8)
show(h, 1, rows, "detail")
h.quit()

"""Break it: thousands of origins, huge files, hostile hosts, UTF-16, resize."""
import time as _t
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L8_lib.py")).read())
rows = int(os.environ.get("ROWS", "24")); cols = int(os.environ.get("COLS", "80"))
PORT = freeport()
h = l8boot(rows, cols)
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
def dialog(path, t=2.0):
    h.send(b"i", .5); h.paste(path.encode(), .3); h.send(ENTER, t)
def timed(label, path, t=3.0):
    t0 = _t.time(); dialog(path, t); print("##", label, "%.1fs" % (_t.time() - t0), "alive", h.alive())
# 1. 5000 origins
ffuf_json(J + "/many5k.json", "ffuf -u y", ["http://127.0.0.1:%d/a" % (20000 + i) for i in range(5000)])
timed("5k origins", J + "/many5k.json")
show(h, 1, rows, "5k origins")
h.send(b"\x1b", 1.0); show(h, 1, rows, "5k esc")
# 2. hostile hosts
BAD = ["http://a\x1b[2Jb/x", "http://‮evil.test/x", "http://%s.test/x" % ("a" * 300), "http://[::1]:80/x", "http://a..b/x",
       "http://-x.test/x", "http://a b/x", "http://xn--e1afmkfd.test/x", "http://user:pw@127.0.0.1:1/x", "javascript:alert(1)",
       "http://127.0.0.1:99999/x", "http://0x7f.1/x", "http://127.1/x", "http://exаmple.test/x", "http://\x00nul.test/x",
       "HTTP://UPPER.TEST/x", "http://trail.test./x", "http://[fe80::1%25eth0]/x", "http://1.2.3.4.5/x", "ftp://f.test/x"]
d = {"commandline": "ffuf \x1b[31mRED\x1b[0m ‮", "results": [{"url": u, "status": 200, "length": 1} for u in BAD] + [{"url": "http://127.0.0.1:%d/ok" % PORT, "status": 200, "length": 1}]}
open(J + "/bad.json", "w").write(json.dumps(d))
timed("hostile", J + "/bad.json")
show(h, 1, rows, "hostile")
h.send(b"\x1b", 1.0); show(h, 1, rows, "hostile esc")
# 3. UTF-16 file
ffuf_json(J + "/u8.json", "ffuf -u u16", ["http://127.0.0.1:%d/u16" % PORT])
open(J + "/u16.json", "wb").write(b"\xff\xfe" + open(J + "/u8.json").read().encode("utf-16-le"))
timed("utf16", J + "/u16.json"); show(h, 20, rows, "utf16")
open(J + "/u16be.json", "wb").write(b"\xfe\xff" + open(J + "/u8.json").read().replace("u16", "u16b").encode("utf-16-be"))
timed("utf16be", J + "/u16be.json"); show(h, 20, rows, "utf16be")
# invalid utf8, truncated, empty, nul
open(J + "/inv.json", "wb").write(b'{"commandline":"ffuf \xff\xfe","results":[{"url":"http://127.0.0.1:%d/inv","status":200}]}' % PORT)
timed("invalid utf8", J + "/inv.json"); show(h, 20, rows, "invalid utf8")
open(J + "/trunc.json", "w").write('{"commandline":"ffuf","results":[{"url":"http://127.0.0.1:%d/t","status":200},{"url":' % PORT)
timed("truncated", J + "/trunc.json"); show(h, 5, rows, "trunc")
h.send(b"\x1b", .6)
open(J + "/empty.json", "w").write("")
timed("empty", J + "/empty.json"); h.send(b"\x1b", .6)
# 4. huge: 60 MB of results
with open(J + "/huge.json", "w") as f:
    f.write('{"commandline":"ffuf -u big","results":[')
    first = True
    row = json.dumps(hit("http://127.0.0.1:%d/%s" % (PORT, "x" * 200)))
    n = 0
    while f.tell() < 60 * 1024 * 1024:
        f.write(("" if first else ",") + row); first = False; n += 1
    f.write("]}")
print("huge rows", n, os.path.getsize(J + "/huge.json"))
timed("huge 60MB", J + "/huge.json", t=10.0); show(h, 1, rows, "huge")
h.send(b"\x1b", .6)
# 4b. huge commandline 100MB
with open(J + "/hugecmd.json", "w") as f:
    f.write('{"commandline":"ffuf -H \\"Authorization: Bearer ')
    f.write("A" * (100 * 1024 * 1024))
    f.write('\\" -u x","results":[{"url":"http://127.0.0.1:%d/hc","status":200}]}' % PORT)
timed("huge cmdline", J + "/hugecmd.json", t=10.0); show(h, 1, rows, "huge cmd")
h.send(b"\x1b", .6)
print("rss MB", h.rss() if callable(getattr(h, "rss", None)) else "?")
print("alive", h.alive())
h.quit()

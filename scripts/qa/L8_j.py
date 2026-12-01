"""Name-matching, nmap 'Already imported' (no R), palette entry, cursor attributes in checklist."""
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L8_lib.py")).read())
rows = int(os.environ.get("ROWS", "24")); cols = int(os.environ.get("COLS", "80"))
PORT = freeport()
h = l8boot(rows, cols)
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
ffuf_json(J + "/name.json", "ffuf -u n", ["http://localhost:%d/a" % PORT, "http://LOCALHOST:%d/b" % PORT, "http://127.0.0.1:%d/c" % PORT, "http://localhost./d"])
h.send(b"i", .5); h.paste((J + "/name.json").encode(), .3); h.send(ENTER, 1.5); show(h, 1, rows, "name matching")
h.send(b"\x1b", .6)
h.send(ENTER, .3); h.send(b"\x1b[C", .4); show(h, 1, rows, "expanded?")
# nmap twice
h.send(b"i", .5); h.paste((J + "/scan.xml").encode(), .3); h.send(ENTER, 1.2); show(h, 1, rows, "nmap again")
h.send(b"r", .8); show(h, 1, rows, "r on nmap again")
h.send(b"\x1b", .6)
# palette
h.send(b"\x10", .3); h.send(b"import scan", .5); show(h, 1, 12, "palette")
h.send(b"\r", .6); show(h, 1, 14, "palette enter"); h.send(b"\x1b", .5)
# checklist cursor attrs
ffuf_json(J + "/m.json", "ffuf -u y", ["http://127.0.0.1:%d/z" % (PORT + 20 + i) for i in range(3)])
h.send(b"i", .5); h.paste((J + "/m.json").encode(), .3); h.send(ENTER, 1.2)
for y in range(1, rows + 1):
    for x, yy in h.find(r"\[[x ]\] 1 URL"):
        if yy == y:
            c = h.cellat(x, y); c2 = h.cellat(x + 6, y)
            print("row", y, "c1", c.ch, c.fg, c.bg, c.at, "| c2", c2.ch, c2.fg, c2.bg, c2.at)
h.send(b"\x1b", .6)
print("alive", h.alive())
h.quit()

exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L9_lib.py")).read())
rows = int(os.environ.get("ROWS", "24")); cols = int(os.environ.get("COLS", "80"))
h = l9boot(rows, cols, scope='[[include]]\npath = "/app"\n')
to_services(h)


def has_form():
    return any("Scan with nmap" in l and "┏" in l for l in h.lines())


def close():
    h.send(b"\x1b", .4)
    h.send(b"\x1b", .4)


# 1 empty-state button by mouse
for x, y in h.find(r"\[ Scan with nmap"):
    h.click(x + 3, y, t=.8)
    break
print("button click ->", has_form())
show(h, 5, 12, "pathonly scope message")
# profile click
for x, y in h.find(r"All TCP ports"):
    h.click(x + 2, y, t=.5)
    break
show(h, 5, 22, "after profile click")
close()
# 2 palette
h.send(b"\x10", .3)
h.send(b"Scan with nmap", .5)
show(h, 1, rows, "palette")
h.send(ENTER, .8)
print("palette ->", has_form())
close()
# 3 no-selection menu (right click on empty list)
h.click(10, 6, b=2, t=.8)
show(h, 1, rows, "empty menu")
for x, y in h.find(r"Scan with nmap"):
    h.click(x + 2, y, t=.8)
    break
print("menu ->", has_form())
close()
# 4 key n
h.send(b"n", .6)
print("n ->", has_form())
# resize while open
for (c, r) in ((60, 15), (20, 8), (300, 80), (80, 24)):
    h.size(r, c)
    h.pump(.6)
    print("resize", c, r, "alive", h.alive())
    show(h, 1, r, "resize %dx%d" % (c, r))
close()
print("alive", h.alive())
h.quit()

exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L9_lib.py")).read())
h = l9boot(24, 80, scope='[[include]]\nhost = "127.0.0.1"\n')
to_services(h)
h.send(b"n", .8)


def cue(label):
    for x, y in h.find(r"▸ Quick"):
        c = h.cellat(x + 1, y)
        print(label, "marker fg/bg/at:", c.fg, c.bg, sorted(c.at))
    for x, y in h.find(r"Target"):
        if y == 7:
            c = h.cellat(x + 1, y)
            print(label, "Target label fg/at:", c.fg, sorted(c.at))
    # caret: find cell with reverse/bg at the end of text
    ln = h.lines()[6]
    print(label, "row7:", ln.strip())


cue("field-focused")
h.send(b"\t", .4)
cue("list-focused")
h.send(b"\t", .4)
cue("field-again")
# typing while list focused must not reach the field
h.send(b"\t", .4)
h.send(b"zzz", .3)
print("typed while list focus ->", h.lines()[6].strip())
h.send(b"\x1b[Z", .4)
print("shift+tab ->", h.lines()[6].strip())
print("alive", h.alive())
h.quit()

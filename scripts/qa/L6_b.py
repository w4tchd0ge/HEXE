exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L6_lib.py")).read())
for q in ["status:403", "zzzz"]:
    f(q); show(h, 3, 6, "filter " + q); print(h.lines()[rows-1])
h.send(b"x", .4)
for key in (b"a", b"e", b"u", b"*"):
    h.send(key, .4); print(repr(key), h.lines()[rows-1])
h.send(b"g", .5); show(h, 3, 9, "grouped"); print(h.lines()[rows-1])
h.send(ENTER, .5); show(h, 3, 12, "opened group")
h.send(b"\x1b[D", .4); h.send(b"g", .4)
h.send(b" ", .3); h.send(b" ", .3); show(h, 3, 9, "marked 2"); print(h.lines()[rows-1])
# row menu
h.send(b"\x1bM", .6); show(h, 1, rows, "menu M-M")
h.send(b"\x1b", .3)
h.send(b"\x1b[B"*0, .1)

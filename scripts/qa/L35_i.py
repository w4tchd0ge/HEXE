import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "L35_e.py")).read().split("def case")[0])
mode = sys.argv[1]
if mode == "145":
    h = boot(cfg_extra=ACTS, nmap=False)
    h.send(b"\x1bm", .8); h.send(ENTER, .8); scr(h, "nmap missing", 3, 10)
    h.send(b"\x1b", .3); h.send(b"\x1b", .5)
    install_nmap(); h.pump(3.0)
    h.send(b"\x1bm", .8); h.send(ENTER, .8); scr(h, "after install, 3 s later, reopened", 3, 10)
elif mode == "201":
    h = boot(cfg_extra=ACTS)
    h.send(b"\x1bm", .8); h.send(ENTER, .8)
    for _ in range(3): h.send(DOWN, .15)
    h.send(ENTER, 1.0); scr(h, "secret confirm", 1, rows)
    h.send(ENTER, 2.0); scr(h, "ran", 20, rows)
    h.goto("Tools"); h.pump(.8); scr(h, "tools", 1, rows)
elif mode == "jobs":
    h = boot(cfg_extra=WL + "")
    h.send(b"\x1bm", .8); h.send(ENTER, .8); h.send(ENTER, 1.0)
    h.send(ENTER, 2.0)
    h.send(b"\x1b[74;7u", .5)  # M-Sh-J (kitty) may not be sent; fall back to palette
    h.goto("Tools"); h.pump(.8); scr(h, "tools", 1, rows)
    h.send(b"\t", .4); scr(h, "tab", 1, rows)
elif mode == "small":
    h = boot(cfg_extra=WL + "")
    h.send(b"\x1bm", .8); h.send(ENTER, .8); h.send(ENTER, 1.0); scr(h, "confirm", 1, rows)
    h.send(b"e", .8); scr(h, "editor", 1, rows)
    h.send(b"\x1b", .5)
    h.send(b"w", .5); scr(h, "w", 1, rows)
h.quit()

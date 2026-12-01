exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s6lib.py")).read())
for kc, rows, cols in (("none", 24, 80), ("", 24, 80), ("none", 16, 60)):
    h = s6boot(rows, cols, kc=kc) if kc else s6boot(rows, cols, kc="", extra_env=dict(HEXE_KEYCHAIN="")) 
    to_creds(h); h.pump(1.5)
    show(h, 1, rows, "unavailable kc=%r %dx%d" % (kc, rows, cols))
    # Add by key and click
    h.send(b"a", .6); print("form opened by a:", h.has("Add credential")); show(h, rows-3, rows)
    h.send(b"\x1b", .3)
    for x, y in h.find(r"\+ Add"): h.click(x + 1, y, t=.6); print("form opened by click:", h.has("Add credential")); break
    h.send(b"\x1b", .3)
    h.send(b"r", 1.0); show(h, rows-3, rows, "after r")
    for x, y in h.find(r"Check again"): print("check again button at", x, y); h.click(x + 1, y, t=1.0); show(h, rows-3, rows, "after click")
    h.quit()

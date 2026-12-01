exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L14_lib2.py")).read())
# Jobs > Results import head under resizes (refused import selected)
h = s5boot(rows, cols, scope=SCOPE)
mkfx()
fake_nmap_map({"127.0.0.1": "real.xml", "127.0.0.4": "cut.xml"})
h.goto("Tools")
for t in ("127.0.0.1", "127.0.0.4"):
    h.send(b"n", .4); h.paste(t.encode(), .1); h.send(ENTER, .4); h.send(ENTER, 1.5)
h.pump(1)
results_tab(h)
for (c_, r_) in ((60, 16), (61, 17), (70, 18), (200, 60), (59, 15), (20, 8), (80, 24), (300, 80), (80, 24)):
    h.size(r_, c_); h.pump(.5)
    print("size", c_, r_, "alive", h.alive())
    if (c_, r_) in ((60, 16), (70, 18)): show(h, 1, r_, "%dx%d" % (c_, r_))
for k in (b"s", ENTER, b"\x1b"):
    h.send(k, .5)
show(h, 1, 24, "end")
h.quit()

exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "j5lib.py")).read())
fresh()
p = freeport()
ORIG = base_cfg(p, "upstream_tls_verify = true # tls\n\n[mouse]\nscroll_lines = 3 # keep me\n# above hover\nhover = true\n")
write_cfg(ORIG)
h = H(24, 80)
def F(label):
    print("--- FILE after", label); print(toml_of().decode())
def scr(label, a=1, b=24):
    print("--- SCREEN", label)
    for i, l in enumerate(h.lines()):
        if a <= i + 1 <= b: print("%2d %s" % (i + 1, l))
h.goto("Go to Settings")
h.send(b"\r", .4)               # into fields
h.send(b"\x1b[B", .3)           # down -> Intercept on start
h.send(b" ", .8); F("Space on intercept_on_start"); scr("1", 2, 8)
h.send(b"\x1a", .8); F("ctrl+z"); scr("undo", 2, 8)
h.send(b"\x1b[B", .3); h.send(b" ", .6); scr("guard verify off", 1, 24)
h.send(b"\x1b", .4); F("Esc guard")
h.send(b" ", .6); h.send(b"\t", .2); scr("guard tab", 8, 20)
h.send(b"\r", .8); F("guard confirm"); scr("after confirm", 2, 6)
h.send(b"\x1a", .8); F("undo onto guarded value (re-enable is safe)"); scr("undo", 1, 24)
h.send(b"\x1b[3~", .6); F("Del")
h.quit()

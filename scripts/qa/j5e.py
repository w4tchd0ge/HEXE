exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "j5lib.py")).read())
DOWN, UP, RIGHT, LEFT, SRIGHT, SLEFT = b"\x1b[B", b"\x1b[A", b"\x1b[C", b"\x1b[D", b"\x1b[1;2C", b"\x1b[1;2D"
fresh()
p = freeport()
write_cfg(base_cfg(p, ""))
h = H(24, 80)
def scr(label, a=1, b=24):
    print("--- SCREEN", label)
    for i, l in enumerate(h.lines()):
        if a <= i + 1 <= b: print("%2d %s" % (i + 1, l))
def F(l): print("--- FILE", l); print(toml_of().decode())
h.goto("Go to Settings")
print("click Display:", h.clickt("Display", ymin=3)); scr("display", 2, 10)
print("click dark:", h.clickt(r"dark", ymin=3)); F("after dark chip"); scr("", 2, 10)
print("click physical/produced:", h.clickt("produced", ymin=3)); F("produced")
print("click [x] on window title:", h.clickt(r"\[x\] on", ymin=3)); F("title off")
print("click  Reset button:", h.clickt(r"\[ Reset to", ymin=3)); F("after reset btn")
# wheel on fields must not change
h.wheel(40, 5, up=False, n=5); F("after wheel")
# right click menu
h.click(30, 4, 2, .5); scr("right-click menu", 1, 24)
h.send(b"\x1b", .3)
# mouse section double click on number
print("click Mouse:", h.clickt("Mouse", ymin=3, nth=0))
scr("mouse", 2, 8)
print("dbl click 400 ms:", h.dclickt(r"400 ms")); scr("dbl", 2, 8)
h.send(b"\x15", .1); h.send(b"250\r", .8); F("250")
h.quit()

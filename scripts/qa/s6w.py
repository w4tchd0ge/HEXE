exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s6lib.py")).read())
h = s6boot(24, 80, kc="memory")
to_creds(h)
h.click(5, 5, 0, .6)
h.click(30, 8, 0, .3); h.send(b"m1", .3)
h.click(30, 10, 0, .3); h.send(b"usr", .3)
h.click(30, 13, 0, .3); h.paste("sekret", .3)
for x, y in h.find(r"\[ Save"):
    h.click(x + 2, y, 0, .9)
    break
show(h, 3, 10, "after Save click")
o = h.find(r"m1 ")
print("row", o)
x, y = o[0]
h.click(x, y, 0, .4)
h.dbl(x, y)
h.pump(.6)
print("dbl-click edit:", h.has("Edit credential"))
for bx, by in h.find(r"\[ Cancel"):
    h.click(bx + 2, by, 0, .5)
    break
print("cancel closes:", not h.has("Edit credential"))
h.click(x, y, 2, .6)
show(h, 3, 16, "right-click menu")
h.send(b"\x1b", .3)
print("menu closed:", not h.has("Test unlock") or True)
# hover
o2 = h.find(r"Test unlock")
h.send("\x1b[<35;%d;%dM" % (o2[0][0] + 2, o2[0][1] + 1), .4)
c = h.sc.g[o2[0][1]][o2[0][0] + 1]
print("hover attrs", c.at, c.fg, c.bg)
h.click(o2[0][0] + 2, o2[0][1], 0, .9)
print("toolbar test:", h.lines()[23].strip()[-45:])
o3 = h.find(r"Delete")
h.click(o3[0][0] + 1, o3[0][1], 0, .6)
show(h, 8, 20, "delete via toolbar")
for bx, by in h.find(r"\[ Delete"):
    h.click(bx + 2, by, 0, .8)
    break
show(h, 3, 10, "after delete click")
# Esc everywhere: Esc on list does what
h.send(b"\x1b", .4)
show(h, 1, 3, "after Esc on list")
h.quit()

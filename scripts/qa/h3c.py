#!/usr/bin/env python3
"""H3: lists by key and click, stepper clicks, chips, menus, palette, clear, swap, remove."""
import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "h3lib.py")).read())

s = S(24, 80)
s.send(ALT("8"), .6); s.click(5, 4)
for i in range(4):
    s.paste("line one\r\nvalue=%d\r\nsame tail %s\r\n" % (i, "x" * i))
s.show("4 items")
# keyboard pick in list 1: j / k
s.send("j", .3); s.send("j", .3)
s.show("after jj in item1 list")
check("title shows pick #3", s.has("Item 1 · #3"), s.text().splitlines()[2])
s.send("g", .3); check("g -> #1", s.has("Item 1 · #1"))
s.send("G", .3); check("G -> #4", s.has("Item 1 · #4"))
# Tab to list 2 and pick
s.send("\t", .3); s.send("k", .3)
s.show("item2 focus after k")
# click row picks
s.click(5, 3); check("click row picks #1 in list1 (focus + pick)", s.has("Item 1 · #1"))
s.click(45, 5); check("click row 3 in list2", s.has("Item 2 · #3"), s.text().splitlines()[2])
# double click compares words
s.dbl(5, 4); s.show("dbl click row 2 list1")
check("dbl click compares", bool(s.find(r"\d+/\d+")))
# stepper buttons
bar = [(y + 1, l) for y, l in enumerate(s.sc.lines()) if "Compare:" in l][0]
print(bar)
by, bl = bar
xr = bl.find("▸") + 1; xl = bl.find("◂") + 1
s.click(xr, by); s.show("click ▸")
s.click(xl, by); s.show("click ◂")
# chips
xh = bl.find("Hex") + 2
s.click(xh, by); s.show("click Hex chip");
xt = bl.find("Text") + 2
s.click(xt, by)
xb = bl.find("Bytes") + 2
s.click(xb, by); s.show("click Bytes");
# wheel over lists
s.wheel(5, 5, up=False, n=3)
# right click menu on list
s.click(5, 4, b=2); s.show("rclick list1 row")
s.send("\x1b", .3)
# right click on diff
s.click(5, 14, b=2); s.show("rclick diff")
s.send("\x1b", .3)
# palette
s.send("\x1b[112;6u", .4)  # ctrl+shift+p kitty? may not work
s.show("palette attempt")
s.send("\x1b", .3)
s.kill()

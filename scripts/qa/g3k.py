import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
s = S(30, 110)
seed(s)
s.send(ALT("9"), .6)
bx = s.find(r"clear…")
s.click(bx[0][0] + 1, bx[0][1])
for k in [b" ", b" ", b"\x1b[B", b"\r", b"\r", b"\x1b[C", b"\r"]:
    s.send(k, .15)
    print(k, len(rows(s)), "dialog" if "Clear the log" in s.text() else "-")
s.pump(.4); print(len(rows(s)), s.sc.lines()[-1])
# Tab to Clear and Enter
s.click(bx[0][0] + 1, bx[0][1]); s.send(b"\t", .2); ln(s, 12, 20, "tabbed")
s.send(b"\r", .6); print(len(rows(s)), "after tab+enter")
# palette show-all when nothing cleared
s.send(b"\x10", .4); s.send("Show cleared", .4); s.send("\r", .8); print(s.sc.lines()[-1])
done(s)

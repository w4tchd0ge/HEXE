import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
s = S(30, 110)
seed(s)
s.send(ALT("9"), .6)
s.send("/", .2); s.send("pp", .2); print("field:", s.sc.lines()[2].strip()[:40], "| paused?", "paused" in title(s)); s.send(b"\x15\x1b", .3)
s.send("\r", .5); s.send(b"\t", .3)   # focus into a message pane
s.send("p", .3); print("p in pane paused?", "paused" in s.text().split("\n")[1] or "paused" in s.text())
s.send(b"\x1b", .2)
# recast send while paused
s.send(ALT("p"), .4); print(re.sub(r"[━]+", "━", title(s))[:50])
s.send(ALT("3"), .4); s.send(b"\x1b[15~", .8); s.send(b"\x1b[15~", .8); s.send(ALT("9"), .5)
print("paused recast sends:", re.sub(r"[━]+", "━", title(s))[:60])
s.send(ALT("p"), .4); print("resumed:", re.sub(r"[━]+", "━", title(s))[:60]); print(s.sc.lines()[-1].strip()[:110])
s.send(b"\x10", .4); s.send("Show cleared", .4); s.send("\r", .6); print("show all:", re.sub(r"[━]+", "━", title(s))[:60])
# status bar count vs proxy title
s.send(ALT("2"), .5); print(re.sub(r"[━]+", "━", title(s))[:60], "|", s.sc.lines()[-1].strip()[:70])
# Esc + restart: persistence of pause/clear
s.send(ALT("9"), .4); bx = s.find(r"clear…"); s.click(bx[0][0] + 1, bx[0][1]); s.send("y", .5)
print("cleared:", re.sub(r"[━]+", "━", title(s))[:50])
s.send(b"\x11", .6); s.send("y", .6); s.send("\r", .6); s.pump(1); print("alive after ctrl+q:", s.alive())
done(s)

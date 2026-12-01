import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
N = int(sys.argv[1]) if len(sys.argv) > 1 else 2500
s = S(30, 110)
curl(s, "/a?x=1")
s.send(ALT("9"), .6)
s.send("p", .4)
print(title(s))
t0 = time.time()
ritual_attack(s, N)
for i in range(120):
    s.pump(1)
    l = [x for x in s.sc.lines() if "/" in x and "·" in x and ("running" in x or "done" in x or "complete" in x or "finished" in x)]
    if l and ("running" not in l[0]): print(l[0].strip("┃ ")); break
    if i % 10 == 0: print(i, l[0].strip("┃ ") if l else "")
print("elapsed", time.time() - t0, "rss", s.rss())
s.send(ALT("9"), .8); print(title(s))
s.send("p", .8); print("resumed:", title(s)); print(s.sc.lines()[-1])
curl(s, "/after1"); curl(s, "/after2")
s.pump(1); print(title(s)); print("\n".join(rows(s)[-5:]))
s.send(b"\x10", .4); s.send("Show cleared", .4); s.send("\r", 1.5)
print(title(s))
done(s)

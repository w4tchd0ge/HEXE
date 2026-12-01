import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
s = S(30, 110)
curl(s, "/a?x=1")
ritual_attack(s, 1500)   # 3000 requests, running
s.pump(2)
s.send(ALT("9"), .6)
s.send("p", .3); mid = title(s); print("paused mid:", mid)
# resume right when attack finishes: poll the attack tab via results
s.send(ALT("4"), .3)
while True:
    s.pump(.5)
    if "finished" in s.text(): break
s.send(ALT("9"), .3); fin = title(s); print("at finish:", fin)
s.send("p", .1)  # immediate resume
s.pump(1.5); print("after resume:", title(s))
m = re.search(r"Log · (\d+)", title(s)); m2 = re.search(r"paused · (\d+) left out", fin)
print(m.group(1), m2.group(1) if m2 else None)
curl(s, "/z"); print(title(s))
done(s)

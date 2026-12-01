import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
os.makedirs(os.path.join(Q, "ph"), exist_ok=True)
names = ["a‮evil‬txt", "zero​width‍", "ź́́́́́́́́́́́alǵo", "日本語プロジェクト名前", "x" * 150, "emoji\U0001f600\U0001f468‍\U0001f469‍\U0001f467"]
dd = os.path.join(Q, "data_h")
for n in names:
    t = T(24, 100, args=["--project", os.path.join(Q, "ph", n), "--data-dir", dd, "--config-dir", os.path.join(Q, "cfg1")])
    print("==", ascii(n)[:50], "alive", t.alive())
    if not t.alive():
        print(t.sc.text()[:300]); continue
    t.send("\x1b2", .3)
    print(t.sc.lines()[-1])
    print(t.sc.lines()[0])
    t.send("?", .5)
    L = t.sc.lines()
    print("\n".join(l for l in L if "Project" in l))
    print(L[-1])
    t.send("\x1b", .2)
    t.send("\x10", .3); t.send("switch", .4)
    print("\n".join(l for l in t.sc.lines() if "roject" in l)[:400])
    t.send("\r", .6)
    print("\n".join(t.sc.lines()[2:9]))
    t.kill()

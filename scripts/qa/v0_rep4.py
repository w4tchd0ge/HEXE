#!/usr/bin/env python3
import os, json, copy
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v0lib.py")).read())
# reuses state of v0_rep3 (project rp): do NOT reset
P = DATA + "/projects"
d = json.load(open(P + "/rp/recast.json")); tab = d["set"]["tabs"][0]
d["set"]["tabs"] = [dict(tab, id=i + 1) for i in range(99000)]
open(P + "/rp/recast.json", "w").write(json.dumps(d)); sz = os.path.getsize(P + "/rp/recast.json")
s = S(["--project", "rp"], 40, 140); s.pump(1.5)
print("toast:", s.grep("epeater")[-1:])
s.send(b"\x1b3", .5); s.send(b"\x0e", .4); s.send("zzz", .2); s.pump(2.5); s.quit()
print("size before/after", sz, os.path.getsize(P + "/rp/recast.json"), sorted(os.listdir(P + "/rp")))

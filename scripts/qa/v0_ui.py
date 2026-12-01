#!/usr/bin/env python3
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v0lib.py")).read()) if False else None
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v0lib.py")).read())
reset()
def show(s, n=40):
    print("\n".join(l for l in s.text().splitlines()[:n] if l.strip())); print("-" * 60)
s = S(["--project", "acme"], 40, 150)
show(s, 3)
s.send(b"\x10", .4); s.send("new proj", .4); show(s, 14)
s.send(b"\r", .5); show(s, 14)
s.send("beta", .5); show(s, 14)
s.send(b"\x1b", .3); show(s, 3)
s.kill()

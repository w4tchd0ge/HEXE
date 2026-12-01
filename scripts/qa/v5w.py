import os, sys, shutil, json, time
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
F = QA + "/../files/"
shutil.rmtree(HOME, ignore_errors=True); os.makedirs(HOME); fresh()
s = mk(30, 220, env=dict(NOTOOLS)); go_findings(s)
for n in ("tamper", "unref", "big50"):
    pal(s, "Import findings"); s.send((F + n + ".json").encode(), .3); s.send(b"\r", .5)
    for i in range(30):
        s.pump(.5)
        if "Imported" in s.text() or "Not imported" in s.text(): break
    print(n, [l[l.index("Not imported") if "Not imported" in l else 0:][:200].split("┃")[0] for l in s.sc.lines() if "Not imported" in l or "Imported" in l])
    L = s.sc.lines()
    for i, l in enumerate(L):
        if "Not imported" in l: print("   next:", L[i+1][60:200].split("┃")[0].strip())
    s.send(ESC, .3)
    if "Import findings" in s.text(): s.send(ESC, .3)
s.kill()

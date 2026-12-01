import os, sys, shutil, json, stat, time
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
F = QA + "/../files/"
shutil.rmtree(HOME, ignore_errors=True); os.makedirs(HOME)
fresh()
s = mk(30, 100, env=dict(NOTOOLS))
go_findings(s)
def errline():
    return [l.split("┃")[-2].strip() if l.count("┃") > 2 else l.strip() for l in s.sc.lines() if "Not imported" in l or "Imported" in l]
for name in ():
    t0 = time.time()
    pal(s, "Import findings"); s.send((F + name + ".json").encode(), .3); s.send(b"\r", .2)
    # responsiveness probe: press keys while working
    s.send(b"", .5)
    s.pump(3)
    print(name, "t=%.1fs" % (time.time() - t0), "rss=%dMB" % s.rss(), errline(), status(s).strip()[-50:])
    s.send(ESC, .3)
    if "Import findings" in s.text(): s.send(ESC, .3)
    if "Findings · " in s.text(): print("  list:", [l for l in s.sc.lines() if "Findings ·" in l][0][:30])
# fresh project for big50
s.kill(); fresh(); s = mk(30, 100, env=dict(NOTOOLS)); go_findings(s)
t0 = time.time()
pal(s, "Import findings"); s.send((F + "big50.json").encode(), .3); s.send(b"\r", .2)
peak = 0
for i in range(40):
    s.pump(.5); peak = max(peak, s.rss())
    if "Imported" in s.text() or "Not imported" in s.text(): break
    if i == 3: s.send(b"?", .1)   # responsiveness
print("big50 import t=%.1fs peak rss=%dMB" % (time.time() - t0, peak), errline(), status(s).strip()[-50:])
s.send(ESC, .3)
for fmt, path in ((0, "~/big.md"), (2, "~/big.json"), (1, "~/bigdir")):
    t0 = time.time(); peak = 0
    do_export(s, fmt=fmt, path=path, wait=.2)
    for i in range(60):
        s.pump(.5); peak = max(peak, s.rss())
        if "Exported" in s.text() or "Not exported" in s.text(): break
        if i == 2: s.send(b"j", .1)
    print("export", path, "t=%.1fs peak rss=%dMB" % (time.time() - t0, peak), status(s).strip()[-70:])
    s.send(ESC, .3)
for f in ("big.md", "big.json"): print(f, os.path.getsize(HOME + "/" + f))
print([ (f, os.path.getsize(HOME + "/bigdir/" + f)) for f in os.listdir(HOME + "/bigdir")])
print("alive", s.alive()); s.kill()

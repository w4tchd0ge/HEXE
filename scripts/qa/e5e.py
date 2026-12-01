import sys, os, subprocess
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "e5lib.py")).read())
op = freeport()
o = subprocess.Popen([sys.executable, "-m", "http.server", str(op), "--bind", "127.0.0.1", "-d", QA + "/../www"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); _procs.append(o)
time.sleep(.8)
EXTRA = os.environ.get("EXTRA", "").replace("\\n", "\n"); COLS = int(os.environ.get("COLS", "120"))
kw = {}
if os.environ.get("TERM_"): kw["term"] = os.environ["TERM_"]
if os.environ.get("CT"): kw["colorterm"] = os.environ["CT"]
s = mk(30, COLS, EXTRA, **kw)
for i in range(4):
    subprocess.run(["curl", "-s", "-x", "http://127.0.0.1:%d" % s.port, "http://127.0.0.1:%d/index.html?i=%d" % (op, i)], env={"PATH": os.environ["PATH"]})
s.pump(.8)
def rows_(): return s.find(r"index\.html")
def desc(y, xs=(5, 60)): return [style(s, x, y)[1:] for x in xs]
r = rows_(); print(r)
base = desc(r[0][1])
move(s, 50, r[0][1]); print("TABLE hover  ", base, "->", desc(r[0][1]))
move(s, 50, 28)
s.send(b"\x1b[<2;50;%dM" % r[2][1], .3); s.send(b"\x1b[<2;50;%dm" % r[2][1], .3)
txt = s.text().splitlines()
my = {k: i+1 for i, l in enumerate(txt) for k in ("Send to Recast", "Send to Ritual", "Copy URL", "Delete", "Highlight") if k in l}
mx = txt[my["Send to Recast"]-1].index("Send to Recast")+1
print(my, mx)
def dump(tag):
    print(tag)
    for k, y in sorted(my.items(), key=lambda a: a[1]):
        print("  row", k, desc(y, (mx+1, mx+8)))
dump("initial")
move(s, mx+3, my["Copy URL"]); dump("after hover Copy URL")
s.send(b"\x1b[B", .2); move(s, mx+4, my["Copy URL"]); dump("after Down + jitter same row")
move(s, mx+3, my["Copy URL"]); s.send(b"\r", .5)
print(s.text().splitlines()[-1]); print([l for l in s.text().splitlines() if "opied" in l or "lipboard" in l])
s.send(b"\x1b[<2;50;%dM" % r[2][1], .3); s.send(b"\x1b[<2;50;%dm" % r[2][1], .3)
move(s, mx+3, my["Highlight"]); s.show("hover Highlight (submenu must not open)")
s.send(b"\x1b", .3)
s.show("after esc")

import sys, os, subprocess
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "e5lib.py")).read())
op = freeport()
o = subprocess.Popen([sys.executable, "-m", "http.server", str(op), "--bind", "127.0.0.1", "-d", QA + "/../www"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); _procs.append(o)
time.sleep(.8)
EXTRA = os.environ.get("EXTRA", "").replace("\\n", "\n")
kw = {}
if os.environ.get("TERM_"): kw["term"] = os.environ["TERM_"]
if os.environ.get("CT"): kw["colorterm"] = os.environ["CT"]
s = mk(30, 120, EXTRA, **kw)
for i in range(3):
    subprocess.run(["curl", "-s", "-x", "http://127.0.0.1:%d" % s.port, "http://127.0.0.1:%d/index.html?i=%d" % (op, i)], env={"PATH": os.environ["PATH"]})
s.pump(.8)
def st(x, y): c = s.cellat(x, y); return (c.fg, c.bg, tuple(sorted(c.at)))
def probe(name, x, y, px=None):
    move(s, 60, 29); a = st(px or x, y); move(s, x, y); b = st(px or x, y); move(s, 60, 29)
    print("%-28s %s -> %s %s" % (name, a, b, "SAME" if a == b else "changed"))
print("modes:", re.findall(rb"\x1b\[\?100[0-9][hl]", s.raw))
probe("tab Recast", 28, 1)
probe("active tab Proxy", 15, 1)
probe("table row", 50, 7, 60)
probe("selected table row (2)", 50, 7, 5)
probe("subtab Intercept", 5, 2)
probe("status hint ^R", 60, 30)
probe("empty pane", 60, 20)
probe("chip 2xx", 68, 4)
print(s.text().splitlines()[3][60:110])
# menu
s.send(b"\x1b[<2;50;7M", .3); s.send(b"\x1b[<2;50;7m", .3)
txt = s.text().splitlines()
i = [n for n, l in enumerate(txt) if "Send to Recast" in l][0]; mx = txt[i].index("Send to Recast") + 1
print("menu row normal", st(mx + 2, i + 3)); move(s, mx + 2, i + 3); print("menu row hover/select", st(mx + 2, i + 3))
s.send(b"\x1b", .3)
s.send(b"\x10", .4)
t = s.text().splitlines()
y = [n + 1 for n, l in enumerate(t) if "Drop intercepted" in l][0]
print("palette row normal", st(40, y)); move(s, 40, y); print("palette row hover", st(40, y), "selected row", st(40, y - 2))
s.send(b"\x1b", .3)
s.kill()

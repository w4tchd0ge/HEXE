"""Hover map: sweep the pointer over a grid and print where something lights up.
usage: e5map.py <tab-x> [dx] [pre-keys]   (env EXTRA, COLS, ROWS)"""
import sys, os, subprocess
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "e5lib.py")).read())
op = freeport()
o = subprocess.Popen([sys.executable, "-m", "http.server", str(op), "--bind", "127.0.0.1", "-d", QA + "/../www"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); _procs.append(o)
time.sleep(.8)
EXTRA = os.environ.get("EXTRA", "").replace("\\n", "\n")
COLS = int(os.environ.get("COLS", "120")); ROWS = int(os.environ.get("ROWS", "30"))
s = mk(ROWS, COLS, EXTRA)
for i in range(3):
    subprocess.run(["curl", "-s", "-x", "http://127.0.0.1:%d" % s.port, "http://127.0.0.1:%d/index.html?i=%d" % (op, i)], env={"PATH": os.environ["PATH"]})
s.pump(.6)
steps = sys.argv[1:] or []
for a in steps:
    if a.startswith("tab:"): s.click(s.text().splitlines()[0].index(a[4:]) + 2, 1, t=.6)
    elif a.startswith("key:"): s.send(a[4:].encode().decode("unicode_escape").encode("latin1"), .4)
    elif a.startswith("click:"):
        x, y = a[6:].split(","); s.click(int(x), int(y), t=.4)
s.pump(float(os.environ.get("WAIT", ".3")))
print(s.text())
def snap(): return [[(c.bg, c.at) for c in r] for r in s.sc.g]
move(s, COLS - 1, ROWS - 1, .15)
base = snap()
STEP = int(os.environ.get("STEP", "2"))
out = []
for y in range(1, ROWS + 1):
    line = ""
    for x in range(1, COLS + 1, STEP):
        s.send(b"\x1b[<35;%d;%dM" % (x, y), .03)
        cur = snap()
        n = sum(1 for yy in range(ROWS) for xx in range(COLS) if cur[yy][xx] != base[yy][xx])
        line += "#" if n else "."
    out.append("%2d %s" % (y, line))
print("\n".join(out))
s.kill()

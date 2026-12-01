import sys, os, subprocess
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "e5lib.py")).read())
op = freeport()
o = subprocess.Popen([sys.executable, "-m", "http.server", str(op), "--bind", "127.0.0.1", "-d", QA + "/../www"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); _procs.append(o)
time.sleep(.8)
s = mk(30, 120)
for i in range(3):
    subprocess.run(["curl", "-s", "-x", "http://127.0.0.1:%d" % s.port, "http://127.0.0.1:%d/index.html?i=%d" % (op, i)], env={"PATH": os.environ["PATH"]})
s.pump(.8)
def desc(y, x): return style(s, x, y)[2:]
# press-hold, hover, release
y0 = 7
os.write(s.fd, b"\x1b[<2;50;%dM" % y0); s.pump(.3)
txt = s.text().splitlines()
i = [n for n, l in enumerate(txt) if "Copy URL" in l][0]; mx = txt[i].index("Copy URL") + 1
print("copy url row", i + 1, mx)
os.write(s.fd, b"\x1b[<34;%d;%dM" % (mx + 3, i + 1)); s.pump(.3)
print("held+moved, row style", desc(i + 1, mx + 1), "marker", "▸" in s.text().splitlines()[i][mx-3:mx+1])
s.send(b"\x1b[<2;%d;%dm" % (mx + 3, i + 1), .6)
print("after release:", s.text().splitlines()[-1][-50:], "|menu open?", "Copy as curl" in s.text())
# palette hover
s.send(b"\x10", .5)
t = s.text().splitlines()
ys = [n + 1 for n, l in enumerate(t) if "Drop intercepted message" in l]
y = ys[0]; x = t[y-1].index("Drop") + 1
print("palette row before", desc(y, x), "selected row desc", desc(y - 2, x))
move(s, x + 3, y)
print("palette hover", desc(y, x), "sel row", desc(y - 2, x), "▸ still on first:", "▸ Proxy: Toggle" in s.text())
# type to filter then arrows, jitter shouldn't change selection
s.send(b"\x1b[B", .2); move(s, x + 4, y);
sel = [l for l in s.text().splitlines() if "▸" in l and "┃" in l]
print("after Down + jitter, ▸ rows:", sel)
# hover on backdrop and overlay body
before = [[style(s, xx, yy) for xx in range(1, 121)] for yy in range(1, 31)]
for (xx, yy) in [(5, 4), (60, 3), (100, 1), (30, 30)]:
    move(s, xx, yy)
    after = [[style(s, a, b) for a in range(1, 121)] for b in range(1, 31)]
    ch = [(a + 1, b + 1) for b in range(30) for a in range(120) if before[b][a] != after[b][a]]
    print("palette: hover backdrop", (xx, yy), "changed", ch[:5], len(ch))
# input line
move(s, 40, 3)
after = [[style(s, a, b) for a in range(1, 121)] for b in range(1, 31)]
print("palette input row diff", [(a + 1, b + 1) for b in range(30) for a in range(120) if before[b][a] != after[b][a]][:5])
# Enter runs selected (not hovered)
move(s, x + 3, y); s.send(b"\r", .5); print("palette Enter ran:", s.text().splitlines()[-1][-80:])

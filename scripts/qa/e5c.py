import sys, os, subprocess
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "e5lib.py")).read())
T = QA + "/../www"
op = freeport()
o = subprocess.Popen([sys.executable, "-m", "http.server", str(op), "--bind", "127.0.0.1", "-d", T], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); _procs.append(o)
time.sleep(.8)
s = mk(30, 120)
for i in range(4):
    subprocess.run(["curl", "-s", "-x", "http://127.0.0.1:%d" % s.port, "http://127.0.0.1:%d/index.html?i=%d" % (op, i)], env={"PATH": os.environ["PATH"]})
s.pump(.8)
s.show("history")
rows = s.find(r"index\.html")
print("rows", rows)
def diff(a, b): return [x for x in range(1, s.sc.cols+1) if (a[x-1] != b[x-1])]
def line(y): return [style(s, x, y) for x in range(1, s.sc.cols+1)]
for (x, y) in rows[:4]:
    move(s, 60, 28)
    base = line(y); move(s, 50, y); h = line(y)
    print("row", y, "base:", base[5][2:], "hover:", h[5][2:], "ndiff", len(diff(base, h)))
s.click(50, rows[1][1]); move(s, 60, 28); selb = line(rows[1][1]); move(s, 50, rows[1][1]); selh = line(rows[1][1])
check("selected row keeps look on hover", selb == selh, (selb[5], selh[5]))
hy = rows[0][1]-1
print("header row:", s.text().splitlines()[hy-1])
hb = line(hy); move(s, 50, hy); hh = line(hy); print("header hover diff", len(diff(hb, hh)))
s.send(b"\x1b[<2;50;%dM" % rows[2][1], .3); s.send(b"\x1b[<2;50;%dm" % rows[2][1], .3)
s.show("menu")

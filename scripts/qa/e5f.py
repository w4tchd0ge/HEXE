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
def menu(x=50, y=7):
    s.send(b"\x1b[<2;%d;%dM" % (x, y), .3); s.send(b"\x1b[<2;%d;%dm" % (x, y), .3)
    txt = s.text().splitlines()
    i = [n for n, l in enumerate(txt) if "Send to Recast" in l][0]
    mx = txt[i].index("Send to Recast") + 1
    rows = {}
    n = i
    while n < len(txt) and "┃" in txt[n]:
        lbl = txt[n][mx - 1: mx + 30].strip(); rows[n + 1] = lbl; n += 1
    return mx, rows
mx, rows = menu()
for y, l in rows.items(): print(y, repr(l), desc(y, mx + 1))
# Find a disabled row (dim?)
move(s, 60, 28)
sel0 = [y for y in rows if "▸" in s.text().splitlines()[y-1][mx-3:mx]]
print("selected at open", sel0)
for y, l in rows.items():
    if set(l) <= set("━─") or not l: continue
    move(s, mx + 3, y); print("hover", y, l[:28], desc(y, mx + 1), "marker:", "▸" in s.text().splitlines()[y-1][mx-3:mx+1])
# disabled rows? print attrs 'dim' at label
for y, l in rows.items():
    c = s.cellat(mx + 3, y)
    if "dim" in c.at: print("DIM row", y, l)
s.send(b"\x1b", .3)
# press-drag-release flow
mx, rows = menu()
yc = [y for y, l in rows.items() if l.startswith("Copy URL")][0]
os.write(s.fd, b"\x1b[<34;%d;%dM" % (mx + 3, yc)); s.pump(.2)
os.write(s.fd, b"\x1b[<35;%d;%dM" % (mx + 3, yc)); s.pump(.2)
s.send(b"\x1b[<2;%d;%dm" % (mx + 3, yc), .5)
print("after release on Copy URL:", s.text().splitlines()[-1][-60:])
# palette
s.send(b"\x10", .5)
t = s.text().splitlines()
s.show("palette")

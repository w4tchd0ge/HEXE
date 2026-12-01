exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L14_lib.py")).read())
# usage: COLS= ROWS= TAB=Tools|Proxy|Target python3 L14_b.py [click|enter]
how = sys.argv[1] if len(sys.argv) > 1 else "enter"
tab = os.environ.get("TAB", "Tools")
h = s5boot(rows, cols)
mkfx(); fake_nmap("real.xml", sleep=1)


def toasts(h, secs, seen):
    end = time.time() + secs
    while time.time() < end:
        h.pump(.1)
        b = h.lines()[rows - 1].strip()
        m = re.sub(r"^.*?Intercept (on|off)\s+", "", b)
        if m and (not seen or seen[-1] != m): seen.append(m)


h.goto("Tools"); h.send(b"n", .8); h.paste(b"127.0.0.1", .3); h.send(ENTER, .8)
if tab != "Tools": pass
seen = []
h.send(ENTER, 0)
if tab != "Tools":
    h.goto(tab)
toasts(h, 6, seen)
print("TOASTS:", seen)
h.goto("Tools"); h.pump(.5)
show(h, 1, rows, "tools")
h.send(b"\t", .3)
h.send(b"\x1b[C", .3)   # try Results pane
show(h, 11, rows, "results?")
h.send(b"\x1b", .1)
# click Results tab
for x, y in h.find(r"Results"):
    if y > 10: h.click(x + 1, y, t=.7); break
show(h, 1, rows, "results")
for x, y in h.find(r"Show in Services"):
    print("BUTTON at", x, y)
    if how == "click": h.click(x + 3, y, t=1.2)
    else: h.send(ENTER, 1.2)
    break
else:
    print("NO BUTTON; trying Enter / s")
    h.send(b"s", 1.2)
show(h, 1, rows, "after show in services")
h.quit()

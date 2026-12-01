exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L10_lib.py")).read())
import subprocess as sp
P = 41000
h = boot([P, P+1, P+2], oos_ports=[P+8])
h.send(b"\x1bm", .8); show(h, 1, rows, "menu no selection")
h.send(b"\x1b", .4)
# host row click
for x, y in h.find(r"127\.0\.0\.1"):
    if y > 3: h.click(x, y, t=.5); break
h.send(b"\x1bm", .8); show(h, 1, rows, "host menu")
L = h.lines()
for i, l in enumerate(L):
    if "Run on this host" in l:
        x = l.index("Run on this host"); h.click(x + 3, i + 1, t=1.0); break
show(h, 1, rows, "after click host-run")
open(J + "/hold", "w").close()
h.send(ENTER, 1.5); show(h, 1, 24, "confirm host")
h.send(ENTER, 2.0)
# menu has Stop row
h.send(b"\x1bm", .8); show(h, 1, rows, "menu with Stop")
print(h.lines()[rows-1])
# Try second batch
h.send(b"\x1b", .4)
palette(h, "Run action on matching"); h.send(ENTER, 1.0); h.send(ENTER, 1.5); h.send(ENTER, 1.0)
print("2nd:", h.lines()[rows-1]); show(h, 1, rows, "second batch attempt")
h.send(b"\x1b", .4)
# stop via menu click
h.send(b"\x1bm", .8)
L = h.lines()
for i, l in enumerate(L):
    if "Stop ffuf" in l:
        x = l.index("Stop ffuf"); h.click(x + 2, i + 1, t=1.5); break
print(h.lines()[rows-1]); h.pump(2); print(h.lines()[rows-1])
print("alive:", sp.run("ps -eo pid,args | grep -c '[l]10/bin/ffuf'", shell=True, capture_output=True, text=True).stdout)
h.quit()

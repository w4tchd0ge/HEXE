import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
ROWS = int(os.environ.get("ROWS", 40)); COLS = int(os.environ.get("COLS", 120))
s = boot(ROWS, COLS)
time.sleep(3)
s.send(b"\t", .3)
D = (3, 8)
for i in range(3): s.send(b"\x1b[B", .15)
s.send(b"\r", .6)
for i in range(6): s.send(b"\x1b[B", .15)   # VC
s.send(b"\x1b[D\x1b[D", .5)   # VC -> H
s.send(b"\x1b[B\x1b[D\x1b[D", .5) # VI -> H
st(s, "VC VI H", D)
# mouse click on VA 'H'
rows = s.sc.lines()
for y, l in enumerate(rows):
    if re.search(r"\bVA\b", l): vay = y + 1; vax = l.index("VA")
print("VA row", vay, rows[vay-1][vax:vax+25])
x = vax + 4 + 1   # first chip H
s.click(x, vay, t=.5); st(s, "click VA H", D)
for y, l in enumerate(s.sc.lines()):
    if "CVSS 4.0" in l: print(l[63:])
# paste bad vector on cvss row
s.send(b"\x1b[A"*8, .3)
st(s, "on cvss?", D)
s.paste("CVSS:4.0/AV:Z/garbage", .6); st(s, "paste bad", D)
s.paste("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:H/VI:H/VA:H/SC:H/SI:H/SA:H", .6); st(s, "paste good", D)
s.send(b"\x1b[3~", .5); st(s, "del vector", (3,8))
s.kill()

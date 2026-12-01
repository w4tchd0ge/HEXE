import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
s = boot(40, 120, nfind=3)
time.sleep(2.5)
def detail_title():
    for l in s.sc.lines():
        if "Detail ·" in l: return re.search(r"Detail · (F-\d+)", l).group(1)
def notice_rows(): return [(y + 1, l) for y, l in enumerate(s.sc.lines()) if "Possible duplicate" in l]
print("selected", detail_title(), notice_rows())
(y, l), = [notice_rows()[0]]
x_f = l.index("F-", l.index("duplicate of")) + 1
# single click on F-n link
cell = s.cellat(x_f, y); print("link style", cell.ch, cell.fg, cell.bg, tuple(cell.at))
cell2 = s.cellat(63 + 5, y); print("other style", cell2.ch, cell2.fg, cell2.bg, tuple(cell2.at))
s.click(63 + 5, y, t=.6); print("click elsewhere ->", detail_title())
s.click(x_f + 1, y, t=.6); print("click link ->", detail_title(), "(expect F-1)")
# back to F-3 via list click
s.click(10, 7, t=.5); print("list click ->", detail_title())
(y, l), = [notice_rows()[0]]
s.dbl(63 + 5, y, t=.6); print("double click row ->", detail_title())
# keyboard
s.click(10, 7, t=.5); s.send(b"\t", .3); s.send(b"\r", .6); print("Enter on notice ->", detail_title())
s.kill()

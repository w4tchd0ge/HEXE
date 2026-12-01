import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "e5lib.py")).read())
s = mk(30, 120)
s.show("start")
print([m for m in re.findall(rb"\x1b\[\?(?:10\d\d)[hl]", s.raw)])
for y in (1, 2, 29, 30):
    print(y, rowstyles(s, y))
s.kill()

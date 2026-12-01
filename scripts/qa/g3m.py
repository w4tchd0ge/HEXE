import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
s = S(40, 120)
seed(s)
s.send(ALT("9"), .6)
r = s.find(r"/nf")[0]
s.click(r[0], r[1])           # select
print("row bg:", s.cellat(r[0], r[1]).bg)
last = lambda: s.sc.lines()[-1]
# Enter opens request
s.send("\r", .5); print("enter ->", [l for l in s.sc.lines() if "▸" in l][:3]); print(last())
s.send(b"\x1b", .3)
s.click(r[0], r[1])
def menu(item, t=.6):
    s.click(r[0], r[1], b=2, t=.2)
    f = s.find(re.escape(item))
    if not f: print("MENU ITEM MISSING", item); return
    s.click(f[0][0] + 1, f[0][1], t=t)
    print("[%s] ->" % item, last().strip())
menu("Send to Transmuter")
menu("Send to Comparer (request)")
menu("Send to Comparer (response)")
menu("Send to Ritual")
menu("Copy URL")
menu("Copy as curl command")
menu("Copy as HTTP request")
# keys
for k, nm in [(b"\x12", "ctrl+r"), (ALT("i"), "alt+i"), (b"h", "h"), (b"c", "c")]:
    s.send(k, .6); print(nm, "->", last().strip())
ln(s, 8, 24, "after c")
s.paste("my comment", .3); s.send("\r", .6); print("comment ->", last().strip())
print("\n".join(l for l in s.sc.lines() if "/nf" in l));
ln(s, 3, 6, "hdr")
# tools tabs
s.send(ALT("7"), .5); ln(s, 0, 12, "transmuter")
s.send(ALT("8"), .5); ln(s, 0, 14, "comparer")
done(s)

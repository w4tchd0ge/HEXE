import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
s = S(40, 200)
seed(s)
s.send(ALT("9"), .6)
r = s.find(r"/nf")[0]
s.click(r[0], r[1])
s.send("c", .4); s.paste("my comment", .3); s.send("\r", .6)
s.send("h", .4)
ln(s, 2, 12, "wide w/ comment + highlight")
# delete proxy row via Del key
s.send(b"\x1b[3~", .5); ln(s, 8, 20, "delete dialog (proxy row)")
s.send(b"\x1b", .4); print("esc keeps:", len(rows(s)))
s.send(b"\x1b[3~", .4); s.send("y", .7); print("after delete:", title(s))
print("\n".join(rows(s)))
# delete the recast row via menu
r = s.find(r"Recast\s+GET")[0]
s.click(r[0], r[1], b=2, t=.2)
f = s.find(r"Delete…")[0]; s.click(f[0], f[1], t=.5)
ln(s, 8, 24, "delete dialog (recast row)")
s.send(b"\r", .5); print("enter on default:", len(rows(s)))
if "Delete" in s.text() and "removed from the project" in s.text(): s.send(b"\x1b", .3)
# Proxy history now
s.send(ALT("2"), .5); print(title(s)); print("\n".join(rows(s)))
s.send(ALT("9"), .5)
done(s)

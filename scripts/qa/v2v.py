import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
s = boot(40, 120, nfind=1)
# make 5 more with distinct hosts/titles via different history rows
for i in range(5):
    curl(s, "http://127.0.0.1:%d/path%d/z" % (s.op, i))
s.send(b"\x1bp", .5)
for i in range(5):
    s.click(30, 7 + i); os.write(s.fd, ALT_F); s.pump(.3)
s.pump(1); go_findings(s)
sh(s, "6 findings", (2, 14))

def setchip(row_y, label):
    p = [x for x in s.find(re.escape(label)) if x[1] == row_y]
    if p: s.click(p[0][0] + 1, row_y, t=.5)
    return bool(p)

# for each of list rows 1..5 set severity and status by chips
combos = [("Critical", "Confirmed"), ("High", "False positive"), ("Medium", "Fixed"), ("Low", "Retest"), ("Info", "Draft")]
for k, (sev, stt) in enumerate(combos):
    s.click(20, 7 + k)    # list row
    lines = s.sc.lines()
    ys = {n: [y + 1 for y, l in enumerate(lines) if re.search(r"│ ?" + n + r"\b|┃ ?" + n + r"\b", l[62:] if len(l) > 62 else "")] for n in ("Severity", "Status")}
    sy = [y for y, l in enumerate(lines) if "Severity" in l[62:]][0] + 1
    ty = [y for y, l in enumerate(lines) if "Status " in l[62:]][0] + 1
    setchip(sy, sev); setchip(ty, stt)
sh(s, "sev/status set", (2, 14))
# sort by header click
hdr = [y + 1 for y, l in enumerate(s.sc.lines()) if "#▼" in l][0]
print("hdr row", hdr)
for name in ("Sev", "Status", "Title", "#"):
    p = s.find(r"\b" + re.escape(name) + r"[▲▼ ]")
    p = [q for q in p if q[1] == hdr and q[0] < 62]
    if p:
        s.click(p[0][0], hdr, t=.5); sh(s, "sort " + name, (hdr, hdr + 7))
        s.click(p[0][0], hdr, t=.5); sh(s, "sort " + name + " again", (hdr, hdr + 7))
# chips
c = s.find(r"\bcrit\b")[0]; s.click(c[0], c[1], t=.5); sh(s, "filter crit", (2, 12));
c = s.find(r"\bhigh\b")[0]; s.click(c[0], c[1], t=.5); sh(s, "filter crit+high", (2, 12))
s.send(b"x", .3)
s.kill()

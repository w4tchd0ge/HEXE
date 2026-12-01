import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
s = boot(40, 120, nfind=3)
time.sleep(2.5)
# header cells: find 'Status' header col
hdr = [y+1 for y,l in enumerate(s.sc.lines()) if "#▼" in l][0]
x = s.sc.lines()[hdr-1].index("Status") + 2
rclick(s, x, hdr); sh(s, "hdr rclick on Status", (hdr, hdr + 14)); s.send(ESC, .3)
# Ritual results unselected rclick
s.send(b"\x1b2", .5); s.click(30, 6)
s.send(b"\x1bi", .8); s.send(b"\x1b4", .8); s.send(b"\x1bu", .5); s.send(b"\x1b[1;3C", .5); s.paste("p1\np2\n", .5)
s.send(b"\x1b[14~", 1.5); s.send(b"\t", .3); s.send(b"\r", 2.0)
sh(s, "intr results", (3, 12))
rclick(s, 30, 9); print("RITUAL unselected rclick has Create finding:", bool(s.find("Create finding")))
sh(s, "m", (7, 24))
s.kill()

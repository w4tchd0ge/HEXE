import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r2lib.py")).read())
paths = ("/html","/json")
s = boot(rows=40, cols=120, paths=paths)
last = lambda: s.sc.lines()[-1]
# transmuter tool toast
s.click(40,1) if False else None
p = s.find(r"Transmuter")[0]; s.click(p[0]+1, p[1]); s.send(ALT_R, .5); print("TRANSMUTER:", last())
p = s.find(r"Ritual")[0]; s.click(p[0]+1, p[1]); s.send(ALT_N, .5); print("RITUAL:", last())
p = s.find(r"Proxy")[0]; s.click(p[0]+1, p[1]); s.send(b"\x1bp",.4)
s.send(b"\x1b[B"*0)
# nothing selected
s.send(ALT_R, .5); print("NO SEL:", last())
sel(s, 1)
# palette
s.send(b"\x10", .5); s.send("render", .5); sh(s, "palette", (1, 20))
s.send(b"\x1b", .3)
s.send(ALT_R, .8)
s.send(b"\x10", .4); s.send("save renderer as default for HTML", .5); sh(s,"palette2",(1,12)); s.send(b"\r", .6); print("SAVE:", last())
s.send(b"\x10", .4); s.send("save renderer as default for image", .5); s.send(b"\r", .6); print("SAVE img:", last())
s.send(b"\x10", .4); s.send("save renderer as default for PDF", .5); s.send(b"\r", .6); print("SAVE pdf:", last())
s.send(ALT_N, .6); print("ALT+N:", last())
print(open(cfgpath()).read())
s.send(ALT_R, .6)
s.send(b"\x10", .4); s.send("save renderer as default for HTML", .5); s.send(b"\r", .6); print("SAVE in raw:", last())

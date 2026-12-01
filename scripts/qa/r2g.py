import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r2lib.py")).read())
paths = ("/html","/json")
s = boot(rows=30, cols=100, paths=paths)
last = lambda: s.sc.lines()[-1]
sel(s, 1); s.send(ALT_R, .8); resp(s, "initial", 17, 24, 50)
base = open(cfgpath()).read()
def setcfg(extra, wait=2.5):
    open(cfgpath(), "w").write(base + extra); s.pump(wait)
setcfg('\n[render.renderer]\nhtml = "off"\n'); resp(s, "html=off", 17, 26, 50); print(last())
setcfg('\n[render.renderer]\nhtml = "html.source"\n'); resp(s, "html=html.source", 17, 26, 50); print(last())
setcfg('\n[render.renderer]\nhtml = "bogus"\n'); resp(s, "html=bogus", 17, 26, 50); print(last())
setcfg('\n[render]\nno_sandbox = true\njavascript = true\n'); resp(s, "no_sandbox", 17, 26, 50); print(last())
sh(s, "all", (1, 30))
setcfg('\n[render]\nenabled = false\n'); resp(s, "enabled=false", 17, 26, 50); s.send(ALT_R,.5); print(last())
setcfg('\n[render]\ncache_mb = 99999\ngraphics = "sixel"\n'); resp(s, "cache clamp", 17, 26, 50); print(last())
setcfg('\n[render\nbroken'); print("malformed:", last()); resp(s, "malformed", 17, 26, 50)
print(s.alive())

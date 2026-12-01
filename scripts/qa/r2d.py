import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r2lib.py")).read())
paths = ("/text","/evil","/long","/bomb","/badchunk")
s = boot(paths=paths)
sel(s, 1); s.send(ALT_R, .8)
mark = len(s.raw)
sel(s, 2, 1.2); resp(s, "evil", 23, 32)
sel(s, 3, 1.2); resp(s, "long", 23, 30)
s.send(b"\t"*0)
# focus response pane by click then End
s.click(100, 28); s.send(b"\x1b[F", .6); resp(s, "long End", 23, 39)
s.send(b"\x1b[6~"*3, .5); resp(s, "long PgDn", 23, 39)
t0 = time.time()
sel(s, 4, 3.0); print("bomb took", time.time()-t0); resp(s, "bomb", 23, 34)
sel(s, 5, 1.2); resp(s, "badchunk", 23, 34)
new = s.raw[mark:]
for pat in (b"]52", b"PWNED", b"\xe2\x80\xae", b"\xe2\x80\x8b", b"\xc2\x9b", b"\x00", b"\x1b[2J\x1b[31m"):
    print(pat, new.count(pat))
print("ctl", s.sc.ctl, "alive", s.alive(), "rss", s.rss())

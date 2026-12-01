import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r2lib.py")).read())
paths = ("/gzip","/deflate","/br","/zstd","/chunked","/html","/svg","/png","/pdf","/bin","/text","/lie")
s = boot(paths=paths)
sel(s, 1); s.send(ALT_R, .8)
for i, p in enumerate(paths, 1):
    sel(s, i, 1.0); resp(s, p, 23, 30)
print(s.sc.ctl, "ctl")

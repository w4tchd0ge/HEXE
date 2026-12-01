import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r2lib.py")).read())
paths = ("/json","/gzip","/deflate","/br","/zstd","/chunked","/html","/svg","/png","/pdf","/bin","/text","/lie")
s = boot(paths=paths)
s.send(ALT_R, .3)  # render mode persists across rows?
for i, p in enumerate(paths, 1):
    sel(s, i, 1.0); resp(s, p, 23, 34)
# chips by mouse
sel(s, 1)
print(s.find(r"Raw ─ Render"))
x, y = s.find(r"Raw")[-1]
s.click(x + 1, y, t=.6); resp(s, "after click Raw", 23, 27)
x, y = s.find(r"Render")[-1]
s.click(x + 1, y, t=.6); resp(s, "after click Render", 23, 27)
s.send(ALT_N, .6); resp(s, "alt+n", 23, 27); print(status(s) if 'status' in globals() else s.sc.lines()[-1])
# intercept: no chips
s.send(b"\x1bp"); s.click(5, 2); sh(s, "intercept", (1, 12))

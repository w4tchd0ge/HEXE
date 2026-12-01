exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))
fresh(); write_cfg('[proxy]\nlisten = "127.0.0.1:%d"\n' % freeport())
h = H(rows, cols)
h.goto("Settings"); h.pump(.5)
for pat in (r"Wordlists",):
    print(h.clickt(pat, t=1.0, ymin=2))
show(h,1,rows,"wordlists")
h.quit()

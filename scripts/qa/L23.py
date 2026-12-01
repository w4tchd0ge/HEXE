exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))
PORT = freeport(); srv = serve(PORT)
h = s5boot(rows, cols)
fake_ffuf_json('{"results":[{"url":"@BASE@admin","status":301,"length":169},{"url":"@BASE@robots.txt","status":200,"length":42}]}')
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); h.clickt(r"Import nmap scan", dx=3, ymin=3, t=.6); h.paste((J+"/scan.xml").encode(), .3); h.clickt(r"\[ Import \]", dx=3, t=1.5)
print(h.lines()[rows-1])
# right click on service row
for x, y in h.find(r"\b%d/tcp" % PORT):
    h.click(x+2, y, 2, t=.8); break
show(h, 3, 14, "right-click menu")
h.clickt(r"▸ Run|  Run", dx=2, ymin=3, t=.8); show(h, 3, 10, "submenu?")
h.clickt(r"ffuf: common", dx=2, ymin=3, t=.8); show(h, 3, 20, "confirm?")
h.clickt(r"\[ Run \]", dx=3, t=2.5)
print(h.lines()[rows-1])
# double-click service row
for x, y in h.find(r"\b%d/tcp" % PORT):
    h.dbl(x+2, y); h.pump(.8); break
show(h, 3, 14, "after dbl-click service")
h.clickt(r"\[ Show in Site map", dx=3, t=1.0); show(h, 1, rows, "site map")
h.quit()

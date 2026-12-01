exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))
PORT = freeport(); srv = serve(PORT)
h = s5boot(rows, cols)
fake_ffuf_json('{"commandline":"x","results":[{"url":"@BASE@admin","status":301,"length":169,"words":5,"lines":8,"content-type":"text/html","redirectlocation":"@BASE@admin/"},{"url":"@BASE@robots.txt","status":200,"length":42},{"url":"@BASE@secret","status":403,"length":10}]}')
nmap_xml(J + "/scan.xml", [(PORT, "http", False), (PORT+1, "ssh", False)])
to_services(h); import_file(h, J + "/scan.xml")
run_ffuf(h, PORT)
h.send(b"\x1b[C", .5); h.send(DOWN, .5)
h.send(b"\t", .5); show(h, 1, rows, "tab -> detail focus?")
h.send(DOWN, .5); show(h, 1, rows, "down in detail")
h.send(ENTER, .8); show(h, 1, rows, "enter in detail")
h.send(b"\x1b", .3)
# right-click on a url line in detail
for x, y in h.find(r"/robots.txt"):
    h.click(x+2, y, b=2, t=.8); break
show(h, 1, rows, "right click on url")
h.send(b"\x1b", .3)
for x, y in h.find(r"/robots.txt"):
    h.click(x+2, y, t=.8); break
show(h, 1, rows, "left click on url")
h.send(b"\x1b", .3)
for x, y in h.find(r"/robots.txt"):
    h.dbl(x+2, y); h.pump(.8); break
show(h, 1, rows, "dbl click on url")
print("alive", h.alive())
h.quit()

exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
cols = int(os.environ.get("COLS", "130")); rows = int(os.environ.get("ROWS", "30"))
PORT = freeport(); srv = serve(PORT)
h = s5boot(rows, cols)
fake_ffuf_json('{"results":[{"url":"@BASE@admin","status":301,"length":169},{"url":"@BASE@robots.txt","status":200,"length":42},{"url":"@BASE@secret","status":403,"length":10}]}')
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
run_ffuf(h, PORT)
h.send(b"\x1b[C", .5); h.send(DOWN, .5)
h.clickt(r"\[ Replay through hexe", dx=3, t=1.0); h.send(ENTER, 4.0)
print(h.lines()[rows-1])
h.send(b"\x1b[C",.3)
h.send(b"\x1b2", .8); h.goto("Logger") if False else None
h.clickt(r"\bProxy\b", t=1.0, ymin=1); print(h.lines()[rows-1]); show(h, 1, 12, "proxy")
h.send(b"\x1b6",.3)
h.goto("Logger"); show(h, 1, 14, "logger"); 
h.goto("Target"); h.send(b"\x1b[Z",.2); 
h.quit()

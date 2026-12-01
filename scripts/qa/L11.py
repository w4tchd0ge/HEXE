exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))
PORT = freeport(); srv = serve(PORT)
h = s5boot(rows, cols)
nmap_xml(J + "/scan.xml", [(PORT, "http", False), (8443, "http", True), (PORT+1, "ssh", False)])
to_services(h); import_file(h, J + "/scan.xml")
for p in (PORT, 8443, PORT+1):
    sel(h, p) or print("nosel", p)
    h.send(b"\x12", 1.0); show(h, 1, rows, "ctrl+r on %d" % p); print(h.lines()[rows-1])
    h.send(b"\x1b2", .3) if False else None
    to_services(h)
h.quit()

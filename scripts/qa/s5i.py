exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
which = sys.argv[1:]
PORT = freeport(); srv = serve(PORT)
cols = int(os.environ.get("COLS", "120")); rows = int(os.environ.get("ROWS", "40"))
h = s5boot(rows, cols)
nmap_xml(J + "/scan.xml", [(PORT, "http", False), (8443, "http", True)])
to_services(h); import_file(h, J + "/scan.xml")
sel(h, 8443)
h.send(b"\x1bm", .8); h.send(ENTER, .8); show(h, 3, 16, "run submenu on TLS service")
h.send(DOWN * 0, .1)
# pick sslscan entry if present
sub = [l for l in h.lines() if "sslscan" in l]
print("sslscan entries:", sub)
h.send(b"\x1b", .3); h.send(b"\x1b", .3)
h.send(b"\x1bf", 1.0); print("Alt+F before scan:", h.sc.lines()[rows - 1])
h.quit()

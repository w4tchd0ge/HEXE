exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
PORT = freeport(); srv = serve(PORT)
h = s5boot(24, 80)
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml"); sel(h, PORT)
for (r, c) in ((16, 60), (8, 20), (3, 10), (1, 1), (80, 300)):
    h.size(r, c); h.pump(.8)
    print("=== size", r, c, "alive", h.alive())
    if r >= 8 and r < 80: show(h, 1, r, "tree")
    h.send(b"\x1bm", .6); 
    if r >= 8 and r < 80: show(h, 1, r, "menu")
    h.send(b"\x1b\x1b", .3)
    h.send(ENTER, .3) if False else None
    h.send(b"i", .6)
    if r >= 8 and r < 80: show(h, 1, r, "import")
    h.send(b"\x1b", .3)
h.size(24, 80); h.pump(.8); show(h, 1, 24, "back at 80x24")
h.quit()

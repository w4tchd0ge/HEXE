exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
rows=30; cols=100
h = s5boot(rows, cols)
to_services(h)
for q in ("ffuf", "import", "nmap", "url"):
    h.send(b"\x10", .5); h.paste(q.encode(), .5); show(h, 3, 16, "palette " + q); h.send(b"\x1b", .3)
h.quit()

exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))
FX = ROOT + "/target/qa/fx/"
h = s5boot(rows, cols)
to_services(h)
for n in sys.argv[1:]:
    h.send(b"\x1b", .3)
    import_file(h, FX + n if not n.startswith("/") else n)
    h.pump(1.5)
    print("=====", n)
    show(h, 8, rows - 6, n)
    print(h.lines()[rows-1])
h.quit()

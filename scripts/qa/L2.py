exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))
FX = ROOT + "/target/qa/fx/"
h = s5boot(rows, cols)
to_services(h)
for n in sys.argv[1:]:
    t0 = time.time()
    h.send(b"\x1b", .3)
    import_file(h, FX + n if not n.startswith("/") else n)
    h.wait("Imported|Not imported|Nothing|Already", 30)
    print("=====", n, "%.1fs" % (time.time() - t0), "alive", h.alive())
    for i, l in enumerate(h.lines()):
        if re.search(r"Imported|Not imported|rror|nothing|Nothing|dialog|Import", l) or i == rows - 1: print("  %2d %s" % (i + 1, l.rstrip()))
    if os.environ.get("FULL"): show(h, 1, rows, n)
h.quit()

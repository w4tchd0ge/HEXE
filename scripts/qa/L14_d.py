exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L14_lib2.py")).read())
# refused imports. usage: COLS= ROWS= python3 L14_d.py file...   (names relative to the fixture dir, or absolute)
h = s5boot(rows, cols, scope=SCOPE)
mkfx()
to_services(h)
for n in sys.argv[1:]:
    h.send(b"\x1b", .3)
    import_file(h, FX + n if not n.startswith("/") else n)
    h.pump(1.0)
    print("=====", n)
    show(h, 1, rows, n)
    if "--edit" in os.environ.get("MODE", ""):
        h.send(b"x", .5); show(h, 1, rows, "after typing x")
h.quit()

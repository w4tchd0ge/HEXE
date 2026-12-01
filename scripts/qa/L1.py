exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))
FX = ROOT + "/crates/hexe-core/tests/fixtures/assets/"
f = sys.argv[1] if len(sys.argv) > 1 else FX + "scan1.xml"
h = s5boot(rows, cols)
to_services(h); show(h, 1, rows, "empty services")
import_file(h, f); show(h, 1, rows, "after import")
h.send(DOWN, .4); h.send(b"\x1b[C", .4); show(h, 1, rows, "down+right")
h.quit()

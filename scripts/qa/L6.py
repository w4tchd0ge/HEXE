exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
FX = ROOT + "/target/qa/fx/"
h = s5boot(24, int(os.environ.get("COLS","80")))
to_services(h)
import_file(h, FX + sys.argv[1])
h.wait("Imported", 60); show(h, 1, 24, "done")
h.quit()

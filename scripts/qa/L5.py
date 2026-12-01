exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
FX = ROOT + "/target/qa/fx/"
h = s5boot(24, int(os.environ.get("COLS","80")))
to_services(h)
import_file(h, FX + sys.argv[1])
for i in range(int(sys.argv[2])):
    h.pump(float(os.environ.get("STEP","5")))
    print(i*5, h.lines()[12][:90].strip(), "|", h.lines()[23].strip()[:110], "rss", h.rss())
h.quit()

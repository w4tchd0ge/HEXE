"""Origins: known, one unknown (dialog), several (checklist), out-of-scope marks, Import again."""
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L8_lib.py")).read())
rows = int(os.environ.get("ROWS", "24")); cols = int(os.environ.get("COLS", "80"))
MODE = os.environ.get("MODE", "all")
PORT = freeport()
SC = os.environ.get("SCOPE_TOML") or ("[[include]]\nhost = \"127.0.0.1\"\n\n[[exclude]]\nhost = \"127.0.0.1\"\nport = \"%d\"\n" % (PORT + 9))
h = l8boot(rows, cols, scope=SC)
nmap_xml(J + "/scan.xml", [(PORT, "http", False), (PORT+1, "ssh", False)])
to_services(h); import_file(h, J + "/scan.xml")
K = "http://127.0.0.1:%d" % PORT
# 1. one unknown origin
ffuf_json(J + "/one.json", "ffuf -u x", [K + "/a", "http://127.0.0.1:%d/b" % (PORT + 5), "http://127.0.0.1:%d/c" % (PORT + 5)])
h.send(b"i", .5); h.paste((J + "/one.json").encode(), .3); h.send(ENTER, 1.2)
show(h, 1, rows, "ONE ORIGIN DIALOG")
h.send(b"\x1b", .8); show(h, 1, rows, "after esc (skip)")
# 2. checklist
U = ["http://127.0.0.1:%d/z" % (PORT + 20 + i) for i in range(3)] + ["https://app.test:443/q", "http://127.0.0.1:%d/ex" % (PORT + 9), "http://example.test:80/w"]
ffuf_json(J + "/many.json", "ffuf -u y", [K + "/a2"] + U)
h.send(b"i", .5); h.paste((J + "/many.json").encode(), .3); h.send(ENTER, 1.2)
show(h, 1, rows, "CHECKLIST")
h.send(b" ", .4); show(h, 1, rows, "after space")
h.send(DOWN, .3); h.send(b" ", .4)
h.send(b"a", .4); show(h, 1, rows, "after A")
h.send(b"a", .4); show(h, 1, rows, "after A again")
h.send(ENTER, 1.5); show(h, 1, rows, "after enter")
# 3. already imported -> R
h.send(b"i", .5); h.paste((J + "/many.json").encode(), .3); h.send(ENTER, 1.2)
show(h, 1, rows, "ALREADY")
h.send(b"r", 1.2); show(h, 1, rows, "after R (asks again?)")
h.send(b"\x1b", 1.0); show(h, 1, rows, "after esc")
print("alive", h.alive())
h.quit()

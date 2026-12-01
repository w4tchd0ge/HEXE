import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "L35lib.py")).read())
WL = '[wordlists]\ncommon = "/opt/SecLists/Discovery/Web-Content/common.txt"\n'
mode = sys.argv[1]
NAME = "ptr.qa.invalid"
PX = freeport(); srv = serve(PX)   # echo server on the port the scan reports
TYPE = "PTR" if mode != "user" else "user"
SC = '[[include]]\nhost = "127.0.0.1"\n' + ('[[include]]\nhost = "%s"\n' % NAME if mode == "recast" else '')
h = boot(cfg_extra=WL, scope=SC, hostname='name="%s" type="%s"' % (NAME, TYPE), port=PX)
scr(h, "initial", 3, rows)
if mode in ("ptr", "user"):
    h.send(b"a", .8); scr(h, "after a", 3, rows)
    if mode == "ptr":
        h.send(b"o", .8); scr(h, "after o (address only)", 3, rows)
        # runs ask: ffuf
        h.send(b"\x1bm", .8); h.send(ENTER, .8); h.send(ENTER, 1.0); scr(h, "ffuf confirm", 3, rows)
        h.send(b"\x1b", .6)
        # chip scope on: click the `scope` chip
        h.clickt(r"scope open closed", dx=1, ymin=3); h.pump(.6); scr(h, "scope chip on", 3, rows)
        h.clickt(r"scope open closed", dx=1, ymin=3); h.pump(.6)
        h.send(b"a", .8); scr(h, "a again", 3, rows)
        h.send(b"\r", .8); scr(h, "after add both", 3, rows)
        print(open(J + "/data/projects/default/scope.toml").read())
    if mode == "user":
        scr(h, "user name scope", 3, 14)
        h.send(b"\x1bm", .8); h.send(ENTER, .8); h.send(ENTER, 1.0); scr(h, "ffuf confirm (user name)", 3, rows)
        h.send(b"\x1b", .5)
if mode == "recast":
    h.send(b"\x1bm", .8); h.send(DOWN, .2); h.send(ENTER, 1.0); h.goto("Recast"); scr(h, "recast tab", 1, rows)
    print("HITS before send:", HITS)
    h.send(b"\x00", 1.5)   # ctrl+space (kitty); fall back to the palette if nothing arrives
    h.pump(1.5); print("HITS after:", HITS); scr(h, "recast after send", 1, rows)
h.quit()

"""Checklist scroll at small sizes, resize with dialogs open, odd files, 64 KiB cut."""
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L8_lib.py")).read())
rows = int(os.environ.get("ROWS", "24")); cols = int(os.environ.get("COLS", "80"))
PORT = freeport()
h = l8boot(rows, cols)
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
def dialog(path, t=1.5):
    h.send(b"i", .5); h.paste(path.encode(), .3); h.send(ENTER, t)
def clear():
    h.send(b"\x15", .2)
# odd files
for name, data in (("trunc.json", '{"commandline":"ffuf","results":[{"url":"http://127.0.0.1:%d/t","status":200},{"url":' % PORT),
                   ("empty.json", ""), ("nul.json", '{"commandline":"ffuf\\u0000x","results":[{"url":"http://127.0.0.1:%d/n","status":200}]}' % PORT),
                   ("deep.json", '{"commandline":"x","results":' + "[" * 100000 + "]" * 100000 + "}"),
                   ("resfirst.json", '{"results":[{"url":"http://127.0.0.1:%d/rf","status":200}],"commandline":"ffuf -H \\"Authorization: Bearer CANARY_CUT_aa\\" -u https://u:CANARY_CUTPW_bb@x.test/ %s"}' % (PORT, "A " * 40000)),
                   ("cut.json", '{"results":[{"url":"http://127.0.0.1:%d/cut","status":200}],"commandline":"ffuf %s https://u:CANARY_CUTPW2_cc@x.test/ -H Authorization:CANARY_CUT2_dd"}' % (PORT, "A" * 65520)),
                   ):
    p = J + "/" + name
    open(p, "w").write(data)
    h.send(b"i", .5); h.paste(p.encode(), .3); h.send(ENTER, 2.0)
    print("##", name, "alive", h.alive()); show(h, 7, 18, name)
    h.send(b"\x1b", .6)
# 32-origin checklist at the current size
ffuf_json(J + "/many.json", "ffuf -u y", ["http://127.0.0.1:%d/z" % (30000 + i) for i in range(40)])
dialog(J + "/many.json"); show(h, 1, rows, "checklist 40")
for i in range(30): h.send(DOWN, .05)
h.pump(.3); show(h, 1, rows, "after 30 downs")
h.send(b" ", .3); show(h, 1, rows, "space at bottom")
# resize
for (c, r) in ((60, 15), (40, 10), (20, 8), (10, 4), (200, 60), (80, 24)):
    h.size(r, c); h.pump(.6)
    print("## resize", c, r, "alive", h.alive()); show(h, 1, r, "resize %dx%d" % (c, r))
h.send(b"\x1b", 1.0)
print("alive", h.alive())
h.quit()

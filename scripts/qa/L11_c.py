exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L11_lib.py")).read())
PORT = freeport(); srv = serve(PORT)
h = s5boot(rows, cols); install_fake()
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
seed(h, PORT)
# newest rows: spoofed Host with its own canary, and one for another port
curl(h, "http://localhost:%d/spoof" % PORT, "Host: evil.example", "Cookie: sess=SPOOFCANARY777", "Authorization: Bearer SPOOFTOKEN888")
h.pump(1)
open_confirm(h, PORT)
show(h, 1, rows, "confirm off (spoof row newest)")
h.send(b" ", .6); print("space (don't ask) on session-off:"); show(h, 17, rows, "after space")
h.send(b" ", .6)
h.send(b"S", 1.0); show(h, 1, rows, "on")
h.send(b" ", .6); print("space with session on:"); show(h, 14, rows, "space on session-on")
# click the don't-ask row
h.clickt(r"Don't ask again", dx=2, t=.6); show(h, 14, rows, "click dont-ask")
# edit: add -request
h.send(b"e", 1.0); show(h, 1, rows, "edit dialog")
#
#
show(h, 4, 22, "after downs")
h.send(b"\x7f"*4, .3)
h.paste(b"-request", .4); show(h, 4, 12, "typed -request")
h.send(ENTER, 1.2); show(h, 1, rows, "after apply with -request")
h.send(ENTER, 1.5); show(h, 1, rows, "after run attempt")

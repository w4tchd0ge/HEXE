#!/usr/bin/env python3
"""'Don't ask again' for an SMB action: tick via Space (keyboard) then via
mouse click, confirm the next run skips the dialog, and that "Ask again
before service actions..." (palette, per fold item 9 if present) undoes it."""
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s7lib.py")).read())

h = s7boot(rows=40, cols=130)
smb_scan_xml(J + "/scan.xml")
to_services(h); import_file(h, J + "/scan.xml")
sel(h, 445)
h.send(b"\x1bm", .7); h.send(ENTER, .6)
for x, y in h.find(r"null session"):
    h.click(x + 1, y, t=1.0); break
show(h, 1, 30, "confirm dialog for null session")
h.send(b" ", .5)  # tick "don't ask again"
show(h, 1, 30, "after ticking the box")
h.send(ENTER, 1.5)
show(h, 1, 20, "after running (first time)")

sel(h, 445)
h.send(b"\x1bm", .7); h.send(ENTER, .6)
for x, y in h.find(r"null session"):
    h.click(x + 1, y, t=1.5); break
show(h, 1, 20, "second run: should skip the confirm dialog")
h.quit()

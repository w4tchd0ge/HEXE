#!/usr/bin/env python3
"""Check the exact text of the disabled Run row for an SMB action with no
matching stored credential, at a very wide terminal (300 cols) to rule out
truncation."""
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s7lib.py")).read())

h = s7boot(rows=50, cols=300)
smb_scan_xml(J + "/scan.xml")
to_services(h); import_file(h, J + "/scan.xml")
sel(h, 445)
h.send(b"\x1bm", .7); h.send(ENTER, .6)
show(h, 1, 30, "run submenu at 300 cols, no creds")
h.quit()

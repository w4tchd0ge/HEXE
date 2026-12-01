#!/usr/bin/env python3
"""Activate the disabled 'needs credentials' row for the NTLM-hash share
action (no matching credential yet) and see what explanation, if any, is
shown (dialog/toast)."""
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s7lib.py")).read())

h = s7boot(rows=40, cols=130)
smb_scan_xml(J + "/scan.xml")
to_services(h); import_file(h, J + "/scan.xml")
sel(h, 445)
h.send(b"\x1bm", .7); h.send(ENTER, .6)
for x, y in h.find(r"needs credentials"):
    h.click(x, y, t=1.0); break
show(h, 1, 40, "after clicking the disabled NTLM-hash row")
h.quit()

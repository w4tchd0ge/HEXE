#!/usr/bin/env python3
"""Mouse-only: right-click the service row for the Run submenu, left-click
through to run an action, then double-click tokens in the SMB detail
(share name, OS string) and the Jobs > Output pane."""
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s7lib.py")).read())

h = s7boot(rows=40, cols=130)
smb_scan_xml(J + "/scan.xml")
to_services(h); import_file(h, J + "/scan.xml")
sel(h, 445)

# Right-click to open context menu directly (no alt+m)
for x, y in h.find(r"445/tcp"):
    h.click(x, y, b=2, t=.8)
    break
show(h, 1, 30, "after right-click on 445/tcp row")

for x, y in h.find(r"\bRun\b"):
    h.click(x + 1, y, t=.6); break
show(h, 1, 30, "Run submenu via mouse")

for x, y in h.find(r"share enumeration \(null session"):
    h.click(x + 1, y, t=1.2); break
show(h, 1, 20, "confirm dialog via mouse path")

for x, y in h.find(r"\[ Run \]"):
    h.click(x + 2, y, t=2.0); break
show(h, 1, 30, "after mouse-confirmed run")

# Double-click the share name/OS text in the detail pane to check token-aware selection
for x, y in h.find(r"Public"):
    h.click(x + 1, y, t=.15); h.click(x + 1, y, t=.4)
    break
show(h, 1, 30, "after double-click on share name 'Public'")
h.quit()

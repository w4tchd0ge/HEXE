#!/usr/bin/env python3
"""S7 basics: import SMB service, run `nxc: host info` by keyboard, confirm
dialog, Jobs panel output, SMB detail block, Create finding by keyboard and
by mouse."""
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s7lib.py")).read())

h = s7boot()
smb_scan_xml(J + "/scan.xml")
to_services(h); import_file(h, J + "/scan.xml")
show(h, 1, 40, "after import")

ok = sel(h, 445)
print("selected 445:", ok)
show(h, 1, 40, "selected 445")

print("=== opening Run menu (alt+m) ===")
h.send(b"\x1bm", .8)
show(h, 1, 40, "run menu")

h.send(ENTER, .8)
show(h, 1, 40, "run submenu (action list)")

h.send(ENTER, 1.2)
show(h, 1, 40, "after choosing first action (confirm dialog?)")

# Try to confirm if a dialog appeared
h.send(ENTER, 1.5)
show(h, 1, 40, "after confirm")

h.quit()

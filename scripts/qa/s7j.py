#!/usr/bin/env python3
"""S7 + S6: with the keychain off (HEXE_KEYCHAIN=none), credentialed SMB
actions must disable with 'no keychain', non-credentialed ones stay
available."""
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s7lib.py")).read())

h = s7boot(rows=40, cols=130, kc="none")
smb_scan_xml(J + "/scan.xml")
to_services(h); import_file(h, J + "/scan.xml")
sel(h, 445)
h.send(b"\x1bm", .7); h.send(ENTER, .6)
show(h, 1, 24, "run submenu with HEXE_KEYCHAIN=none")
h.quit()

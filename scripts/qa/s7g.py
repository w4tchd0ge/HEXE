#!/usr/bin/env python3
"""With a password credential but no NTLM-hash credential, the disabled
'needs credentials' row for the hash action should explain the specific
kind needed (NoCredentialsOfKind), not the generic NoCredentials message."""
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s7lib.py")).read())

h = s7boot(rows=40, cols=130)
smb_scan_xml(J + "/scan.xml")
to_services(h); import_file(h, J + "/scan.xml")
sel(h, 445)
to_creds(h)
h.send(b"a", .5)
fill(h, label="only-pw", user="alice", domain="CORP", hosts="127.0.0.1", secret=SMB_CANARY)
to_services(h); sel(h, 445)
h.send(b"\x1bm", .7); h.send(ENTER, .6)
show(h, 1, 24, "run submenu: password cred exists, hash doesn't")
for x, y in h.find(r"cannot run"):
    h.click(x, y, t=1.0); break
show(h, 1, 24, "dialog after activating the disabled hash row")
h.quit()

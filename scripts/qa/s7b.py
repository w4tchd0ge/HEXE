#!/usr/bin/env python3
"""S7: credentials (password + NTLM hash) picker, secret-via-file delivery,
scrub checks (argv/output/job record/disk), Create finding (keyboard, mouse,
Alt+F), "don't ask again", Jobs panel raw output."""
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s7lib.py")).read())
import base64

h = s7boot()
smb_scan_xml(J + "/scan.xml")
to_services(h); import_file(h, J + "/scan.xml")
sel(h, 445)

# Add a password credential and an NTLM-hash credential.
to_creds(h)
h.send(b"a", .5)
fill(h, label="smb-pw", user="alice", domain="CORP", hosts="127.0.0.1", secret=SMB_CANARY)
h.send(b"a", .5)
fill(h, label="smb-hash", kind=1, user="bob", domain="CORP", hosts="127.0.0.1", secret=NTLM_CANARY)
show(h, 1, 24, "creds added (kind=1 should be ntlm-hash)")

to_services(h); sel(h, 445)

print("=== run 'share enumeration (password)' with smb-pw ===")
h.send(b"\x1bm", .7); h.send(ENTER, .6)
show(h, 1, 24, "run submenu for cred pick")
for x, y in h.find("share enumeration \\(password"):
    h.click(x + 1, y, t=.6); break
show(h, 1, 24, "cred submenu")
h.send(ENTER, .8)  # pick first credential
show(h, 1, 24, "confirm dialog for password action")
h.send(ENTER, 2.0)
show(h, 1, 30, "after run (password)")

print("=== run 'share enumeration (NTLM hash)' with smb-hash ===")
sel(h, 445)
h.send(b"\x1bm", .7); h.send(ENTER, .6)
for x, y in h.find("share enumeration \\(NTLM"):
    h.click(x + 1, y, t=.6); break
show(h, 1, 24, "ntlm hash cred submenu")
h.send(ENTER, .8)
h.send(ENTER, 2.0)
show(h, 1, 30, "after run (ntlm hash)")

print("=== Jobs panel (ctrl+shift+j or similar; use alt sequence from s6q) ===")
h.send(b"\x1bJ", 1.5)
show(h, 1, 40, "jobs panel")

print("=== Create finding via button click ===")
to_services(h); sel(h, 445)
app_find = h.find(r"Create finding")
print("create finding hits:", app_find)
for x, y in app_find:
    h.click(x + 2, y, t=1.0); break
show(h, 1, 40, "after create finding click")

print("=== Create finding via Alt+F ===")
to_services(h); sel(h, 445)
h.send(b"\x1bf", 1.0)
show(h, 1, 40, "after alt+f")

h.quit()

print("=== scrub check: scanning J for the canary in any form ===")
hits = []
forms = [SMB_CANARY.encode(), base64.b64encode(SMB_CANARY.encode()), SMB_CANARY.encode().hex().encode(),
         "".join("%%%02X" % b for b in SMB_CANARY.encode()).encode(),
         NTLM_CANARY.encode(), base64.b64encode(NTLM_CANARY.encode())]
for root, ds, fs in os.walk(J):
    if "/bin" in root:
        continue
    for f in fs:
        p = os.path.join(root, f)
        try:
            d = open(p, "rb").read()
        except Exception:
            continue
        for form in forms:
            if form in d:
                hits.append((p, form[:40]))
print("canary hits after quit (excluding bin/):", hits)

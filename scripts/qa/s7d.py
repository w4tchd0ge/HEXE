#!/usr/bin/env python3
"""S7: quit the app while an nxc job is still running (no cancel) -- the
child process must not be left orphaned."""
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s7lib.py")).read())

h = s7boot()
open(J + "/hang", "w").write("1")
smb_scan_xml(J + "/scan.xml")
to_services(h); import_file(h, J + "/scan.xml")
sel(h, 445)
h.send(b"\x1bm", .7); h.send(ENTER, .6); h.send(ENTER, 1.2); h.send(ENTER, 1.5)
show(h, 1, 10, "job queued")
time.sleep(1)
ps = subprocess.run(["pgrep", "-af", "qa/j5/bin/nxc"], capture_output=True, text=True).stdout
print("nxc running before quit:", repr(ps))
h.quit()
time.sleep(1)
ps2 = subprocess.run(["pgrep", "-af", "qa/j5/bin/nxc"], capture_output=True, text=True).stdout
print("nxc running after quit (should be empty):", repr(ps2))

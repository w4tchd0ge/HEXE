import os, re
os.environ["S23_ID"] = "f"
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(40, 120)
to_services(s)
import_file(s, Q + "/hostile.xml")
pick(s, "192.0.2.42", 2)
open_run(s); s.send(ENTER, .8)
s.send(b"\t", .3); sh(s, "tabbed", (24, 29))
s.send(ENTER, 1.5)
sh(s, "after run anyway", (1, 40))
s.pump(1.5)
print("argv:", [l for l in argv_log() if "version" not in l and l not in ("ffuf\t-V","smtp-user-enum\t-h")])
s.send(b"\x1b\x4a", 1.0)  # Alt+Shift+J = ESC J
sh(s, "tools tab")

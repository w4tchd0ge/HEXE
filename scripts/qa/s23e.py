import os, re
os.environ["S23_ID"] = "e"
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(40, 120)
to_services(s)
import_file(s, Q + "/hostile.xml")
pick(s, "192.0.2.42", 2)
open_run(s); s.send(ENTER, .8)
sh(s, "ffuf out of scope", (8, 32))
for _ in range(6): s.send(ENTER, .15)
sh(s, "after mashing enter", (1, 40))
print("argv:", [l for l in argv_log() if "version" not in l and l not in ("ffuf\t-V","smtp-user-enum\t-h")])

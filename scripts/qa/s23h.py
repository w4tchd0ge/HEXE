import os, re
os.environ["S23_ID"] = "h"
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(40, 120)
to_services(s)
import_file(s, Q + "/hostile.xml")
pick(s, "192.0.2.42", None)
s.send(b"a", .8); s.send(ENTER, .5)
s.send(DOWN, .2); s.send(DOWN, .2); s.send(DOWN, .2)  # 80
sh(s, "svc", (3, 10))
open_run(s); s.send(ENTER, .8)
sh(s, "ffuf in scope (ip)", (10, 36))

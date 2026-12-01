import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(40, 120)
to_services(s)
import_file(s, Q + "/hostile.xml")
pick(s, "192.0.2.21", 2)  # 80
sh(s, "picked", (1, 12))
open_run(s)
sh(s, "run", (8, 14))
s.send(ENTER, .8)
sh(s, "after enter", (1, 40))
print(argv_log())

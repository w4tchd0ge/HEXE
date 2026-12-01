import os, re
os.environ["S23_ID"] = "i"
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(40, 120, scope=SCOPE42)
to_services(s)
import_file(s, Q + "/hostile.xml")
pick(s, "192.0.2.42", 2)
open_run(s); s.send(ENTER, .8)
sh(s, "first run confirm", (10, 36))
print("argv before approve", real_argv())
s.send(b" ", .3); sh(s, "ticked", (22, 32))
s.send(b"\t", .3); sh(s, "tab", (22, 32))

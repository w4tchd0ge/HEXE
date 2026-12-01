import os, re
os.environ["S23_ID"] = "g"
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(40, 120)
to_services(s)
import_file(s, Q + "/hostile.xml")
pick(s, "192.0.2.42", None)
s.send(b"a", .8)
sh(s, "a on host", (1, 40))
s.send(ENTER, .5)
sh(s, "after confirm", (1, 14))
print(open(QA + "/data/projects/default/scope.toml").read() if os.path.exists(QA + "/data/projects/default/scope.toml") else "no scope.toml")
s.send(b"u", .6); sh(s, "after u", (1, 14)); sh(s, "toast", (38, 40))
print(open(QA + "/data/projects/default/scope.toml").read() if os.path.exists(QA + "/data/projects/default/scope.toml") else "no scope.toml")

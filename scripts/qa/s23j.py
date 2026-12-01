import os, re
os.environ["S23_ID"] = "j"
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(40, 120, scope=SCOPE42)
to_services(s)
import_file(s, Q + "/hostile.xml")
pick(s, "192.0.2.42", 2)
open_run(s); s.send(ENTER, .8)
def modal(): return "Run ffuf: common paths?" in s.text()
print("modal open", modal())
# attempt scope changes through every route while modal is open
s.send(b"e", .4); print("after e:", modal(), s.sc.lines()[-1][-60:])
s.send(b"u", .4); print("after u:", modal())
s.send(b"\x1b[1;6P", .4); print("after ctrl+shift+p:", modal(), [l for l in s.sc.lines() if 'alette' in l][:1])
s.send(b"\x10", .5); print("after ctrl+p:", modal(), [l for l in s.sc.lines() if 'alette' in l][:1])
sh(s, "after palette attempts", (1, 30))
# mouse: click Scope strip, a menu via right click on a service row
s.click(30, 2, t=.4)
for x, y in s.find(r"Scope"):
    if y == 2: s.click(x + 1, y, t=.5); break
print("after click Scope strip:", modal())
s.click(20, 8, b=2, t=.5); print("after right click row:", modal())
# external scope.toml edit: exclude host
open(QA + "/data/projects/default/scope.toml", "a").write('\n[[exclude]]\nhost = "192.0.2.42"\n')
s.pump(2.0)
print("modal still:", modal())
s.send(ENTER, 1.2)
sh(s, "after approve", (1, 40))
print("argv", real_argv())

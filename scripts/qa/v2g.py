import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
fresh()
op, log = vorigin()
s = mk(24, 80)
s.send(b"\x1bp"); s.click(3, 2)
s.send(b"\x14", .4)
p = subprocess.Popen(["curl","-s","-m","20","-x","http://127.0.0.1:%d"%s.port,"http://127.0.0.1:%d/held?a=1"%op], stdout=subprocess.PIPE); _procs.append(p)
s.pump(1.5)
rclick(s, 20, 8)
sh(s, "menu 80x24")
for i in range(4):
    cues = s.find("more|above")
    print("cues", cues)
    if not cues: break
    c = [x for x in cues if True][-1]
    s.click(c[0], c[1])
    sh(s, "after cue click %d" % i)
s.kill()

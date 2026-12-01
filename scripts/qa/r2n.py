import os, threading
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r2lib.py")).read())
# Intercept responses: no chips on an intercepted response
s = boot(rows=30, cols=120, paths=("/json",))
s.click(5, 2, t=.5)
s.send(b"\x14", .4)
p = s.find(r"Responses off"); print(p)
if p: s.click(p[0][0] + 2, p[0][1], t=.5)
threading.Thread(target=lambda: curl(s, "http://127.0.0.1:%d/json" % s.op, t=8), daemon=True).start()
s.pump(1.5); sh(s, "request pending", (1, 14))
p = s.find(r"Forward \]"); print(p)
if p: s.click(p[0][0] + 2, p[0][1], t=1.5)
sh(s, "response pending?", (1, 30))

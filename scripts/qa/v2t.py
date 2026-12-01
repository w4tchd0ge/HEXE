import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
mode = os.environ.get("ED", "append")
edv = HERE + "/v2_ed.sh" if mode != "missing" else "/nonexistent/editor"
s = boot(40, 120, extra_cfg='[editors]\ndefault = "$EDITOR"\n', env={"EDITOR": edv, "QA_ED_MODE": mode})
time.sleep(3)
s.send(b"\t", .3)
for i in range(8): s.send(b"\x1b[B", .12)   # Description
s.send(b"\r", .6); sh(s, "desc open", (20, 40)); print(status(s))
s.send(b"# Title\n\nbody <script>alert(1)</script> \x1b[31m ok", .4)
s.send(b"\r", .3); s.send("line2 ‮ rtl".encode(), .4)
sh(s, "typed", (20, 40)); print(status(s))
s.send(b"\x05", 1.5); sh(s, "after ctrl+e", (20, 40)); print(status(s)); print("alive", s.alive())
s.send(b"\x13", .6); print("after ^S", status(s))
sh(s, "x", (2, 22))
s.kill()

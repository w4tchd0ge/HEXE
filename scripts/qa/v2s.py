import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
s = boot(40, 120)
time.sleep(3)
s.send(b"\t", .3)
def rows(a=7, b=13): return [s.sc.lines()[y-1][62:].strip("┃│ ") for y in range(a, b)]
for i in range(7): s.send(b"\x1b[B", .15)   # Tags
def step(lbl, keys, t=.5):
    s.send(keys, t); print(lbl, "|", rows(10, 13), "|", status(s)[60:].strip()[:60])
step("open", b"\r")
step("type", "auth, sqli xss ,,  Aß ‮".encode())
step("enter", b"\r")
step("enter edit", b"\r")
step("del all", b"\x15")
step("enter empty", b"\r")
step("type long", b"t"*300)
step("enter", b"\r")
step("Del clears", b"\x1b[3~")
sh(s, "x", (3, 14))
s.kill()

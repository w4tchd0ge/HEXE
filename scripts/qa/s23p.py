"""S3: dialog letter safety + mouse. S23_ID=p"""
import os, re, string
os.environ.setdefault("S23_ID", "p")
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(40, 120)
to_services(s)
import_file(s, Q + "/hostile.xml")
pick(s, "192.0.2.42", 2)
open_run(s); s.send(ENTER, .8)
assert "Out of scope" in s.text()
for ch in "rRyYaAcCnNoOqQ1 xX":
    s.send(ch.encode(), .12)
print("out-of-scope dialog after letters:", "Out of scope" in s.text(), "argv", len(real_argv()))
s.send(b"\r", .5)
print("after enter (cancel default):", "Out of scope" not in s.text(), "argv", len(real_argv()))

# mouse: right click the service row
s.click(20, 8, b=2, t=.6)
sh(s, "right click", (6, 24))
# click Run
for x, y in s.find(r"Run"):
    if y > 8: s.click(x + 1, y, t=.6); break
sh(s, "clicked Run", (8, 14))
for x, y in s.find(r"ffuf: common"):
    s.click(x + 2, y, t=.8); break
sh(s, "clicked ffuf", (10, 32))
for x, y in s.find(r"\[ Cancel \]"):
    s.click(x + 3, y, t=.5); print("clicked Cancel at", x, y); break
print("dialog closed", "Out of scope" not in s.text(), "argv", len(real_argv()))
# re-open and click [ Run anyway ]
open_run(s); s.send(ENTER, .8)
for x, y in s.find(r"\[ Run anyway \]"):
    s.click(x + 3, y, t=1.2); print("clicked Run anyway at", x, y); break
s.pump(1)
print("argv after Run anyway click", len(real_argv()), s.sc.lines()[-1][-50:])
# click outside dialog
open_run(s); s.send(ENTER, .8)
s.click(2, 30, t=.5)
print("click outside dialog: still open?", "Out of scope" in s.text())
s.send(ESC, .4)

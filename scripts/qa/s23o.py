"""S3: do unmatched letters fall through the open menu to list keys? S23_ID=o"""
import os, re, string
os.environ.setdefault("S23_ID", "o")
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(40, 140, scope=SCOPE42)
to_services(s)
import_file(s, Q + "/hostile.xml")
pick(s, "192.0.2.42", 3)
s.send(b"\x1bm", .6)
print("menu open:", "Menu" in s.sc.lines()[-1])
for ch in "bcdfghjklmnopqrtvwxyz":
    s.send(ch.encode(), .25)
    print(ch, "menu" if "Menu" in s.sc.lines()[-1] else "CLOSED", "| filter:", s.sc.lines()[3][2:40].strip(), "| title:", s.sc.lines()[2][:45].strip())
    if "Menu" not in s.sc.lines()[-1]: break

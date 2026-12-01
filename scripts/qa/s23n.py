"""S3: mnemonic safety. Letters in Run > must never start a job. S23_ID=n"""
import os, re, string
os.environ.setdefault("S23_ID", "n")
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(40, 140, scope=SCOPE42)
to_services(s)
import_file(s, Q + "/hostile.xml")
pick(s, "192.0.2.42", 3)  # 443/tcp
open_run(s)
sh(s, "443 run", (9, 22))
# run sslscan, tick trust
s.send(DOWN, .1); s.send(ENTER, .8)
sh(s, "first dialog", (10, 32))
s.send(b" ", .3); s.send(ENTER, 1.2)
n0 = len(real_argv()); print("argv after trusted first run", n0)
# now sslscan is trusted. In Run > submenu type letters
open_run(s)
before = s.text()
for ch in string.ascii_letters + string.digits + "!@#$%^&*()-=+[]{};:,./<>?":
    s.send(ch.encode(), .12)
s.pump(1)
print("submenu still open?", "Run" in s.text(), "argv before/after", n0, len(real_argv()))
sh(s, "after letters", (1, 40))
s.send(ESC, .3); s.send(ESC, .3)
# also in top-level menu: type letters other than accelerators
s.send(b"\x1bm", .6)
for ch in "bcdfghjklmnopqrtvwxyz":
    s.send(ch.encode(), .12)
s.pump(1)
print("after top-level letters argv", len(real_argv()))
sh(s, "top-level after letters", (3, 14))
s.send(ESC, .3); s.send(ESC, .3)
# the 's' on the service row (key, not in the menu) = Show in site map: must not run anything
s.send(b"s", .6); sh(s, "s key", (36, 40))
print("final argv", len(real_argv()))

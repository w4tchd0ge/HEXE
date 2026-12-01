"""S2: import paths: i, palette, button, dup, garbage, missing, update. S23_ID=u"""
import os, re, string
os.environ.setdefault("S23_ID", "u")
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(40, 120)
to_services(s)


def toast(): return s.sc.lines()[-1][-60:].strip()


# button
for x, y in s.find(r"\[ Import nmap scan… \]"):
    s.click(x + 3, y, t=.6); break
sh(s, "prompt via button", (10, 30))
s.send(ESC, .3)
# palette
s.send(b"\x1b[112;6u", .5)  # kitty ctrl+shift+p may not be understood; use ctrl+p
if "alette" not in s.text() and "Command" not in s.text():
    s.send(b"\x10", .5)
s.send(b"import nmap", .5)
sh(s, "palette", (3, 14))
s.send(ENTER, .6)
print("palette -> prompt:", "Import nmap scan" in s.text() and "File" in s.text())
s.send(ESC, .3)
# missing file
s.send(b"i", .4); s.paste(b"/nonexistent/file.xml", .2); s.send(ENTER, 1.0)
sh(s, "missing", (10, 26)); print("toast", toast())
s.send(ESC, .3)
# garbage
s.send(b"i", .4); s.send(b"\x15", .1); s.paste((Q + "/garbage.xml").encode(), .2); s.send(ENTER, 1.0)
sh(s, "garbage", (10, 26)); print("toast", toast())
s.send(ESC, .3)
# directory
s.send(b"i", .4); s.send(b"\x15", .1); s.paste(Q.encode(), .2); s.send(ENTER, 1.0)
print("dir:", [l for l in s.sc.lines() if "efused" in l or "irectory" in l][:2], toast()); s.send(ESC, .3)
# /dev/zero-ish: huge? use /proc/self/environ
s.send(b"i", .4); s.send(b"\x15", .1); s.paste(b"/dev/zero", .2); s.send(ENTER, 2.0)
print("dev/zero:", [l.strip()[:90] for l in s.sc.lines() if "efused" in l or "evice" in l or "regular" in l][:2], toast(), "alive", s.alive())
s.send(ESC, .3)
# good import
import_file(s, Q + "/hostile.xml"); print("import1 toast", toast())
import_file(s, Q + "/hostile.xml"); print("import dup toast", toast())
# update scan
import_file(s, Q + "/update.xml"); print("update toast", toast())
s.send(b"/", .3); s.send(b"\x15", .1); s.send(b"192.0.2.10", .3); s.send(ENTER, .5)
sh(s, "after update", (3, 14))
s.send(b"\x1b[H", .2)
for _ in range(7): s.send(DOWN, .1)
sh(s, "svc obs", (3, 30))

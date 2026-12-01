import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
s = S(30, 110)
seed(s)
s.send(ALT("9"), .6)
n0 = len(s.raw)
for c in ["‮evil‬", "a\x00b\x07\x08z", "\x1b[31mred\x1b]0;pwned\x07", "⁦x⁩‏‎؜"]:
    s.send("/", .15); s.send(b"\x15", .05)
    s.paste(c, .3)
    print("typing:", repr(c), "->", s.sc.lines()[2].strip()[:60])
    s.send("\r", .4)
    print("applied:", s.sc.lines()[2].strip()[:60])
new = s.raw[n0:]
for bad in [b"\xe2\x80\xae", b"\xe2\x80\xac", b"\x00", b"pwned\x07", b"\xe2\x81\xa6", b"\xe2\x80\x8f", b"\xd8\x9c", b"\x07"]:
    print(bad, bad in new)
done(s)

import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "R4_lib.py")).read())
# usage: R4_l.py rows cols : every page rendered in Render (text, source, decoded, text); audit the whole pty stream
rows, cols = int(sys.argv[1]), int(sys.argv[2])
pages = ["/login", "/article", "/error", "/hostile", "/cp1252", "/nocharset", "/meta", "/utf16", "/jis", "/marks", "/marks2", "/empty", "/deep", "/bomb"]
s = r4boot(pages, rows, cols)
start = len(s.raw)
for i, pg in enumerate(pages):
    sel(s, i, t=.5)
    s.send(ALT_R, 1.2)
    for k in (b"\x1b[17~", b"\x1b[17~", b"\x1b[17~"):
        s.send(k, .4)
    s.send(ALT_R, .3)
d = s.raw[start:]
try:
    d.decode("utf8")
    print("stream strict UTF-8: ok")
except UnicodeDecodeError as e:
    print("stream NOT valid UTF-8:", e, repr(d[max(0, e.start - 40):e.start + 20]))
oscs = re.findall(rb"\x1b\][^\x07\x1b]{0,40}", d)
print("OSC sequences emitted:", sorted(set(oscs))[:10])
print("C0 (other than ESC, CR, LF, BEL, BS, TAB):", sorted(set(re.findall(rb"[\x00-\x06\x0e-\x1a\x1c-\x1f\x7f]", d)))[:10])
print("bidi/zero-width chars:", [c for c in "‪‫‬‭‮⁦⁧⁨⁩​‌‍‎‏﻿" if c.encode() in d])
print("leaks", leaks(d), "alive", s.alive())
s.kill()

exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s6lib.py")).read())
h = s6boot(24, 80, cfg_extra='[clipboard]\nbackend = "internal"\n')
to_creds(h)
h.send(b"a", .5); fill(h, label="c1", user="u", secret=CANARY, save=False)
def pw(n): print("%-22s" % n, [l.strip(" │┃") for l in h.lines() if l.strip(" │┃").startswith(("Password"))], "|", h.lines()[23][-40:].strip())
pw("typed")
for name, k in [("ctrl+a", b"\x01"), ("ctrl+c", b"\x03"), ("ctrl+x", b"\x18"), ("ctrl+shift+c", b"\x1b[99;6u"), ("ctrl+ins", b"\x1b[2;5~"), ("shift+del", b"\x1b[3;2~"), ("ctrl+shift+x", b"\x1b[120;6u"),("alt+c", b"\x1bc")]:
    h.send(k, .4); pw(name)
# mouse
y = 13
h.send("\x1b[<0;20;%dM\x1b[<32;40;%dM\x1b[<0;40;%dm" % (y, y, y), .4); pw("mouse drag")
h.send("\x1b[<0;20;%dM\x1b[<0;20;%dm\x1b[<0;20;%dM\x1b[<0;20;%dm" % (y, y, y, y), .4); pw("dblclick")
h.send("\x1b[<0;20;%dM\x1b[<0;20;%dm"*3 % ((y,)*6), .4); pw("tripleclick")
h.send("\x1b[<2;30;%dM\x1b[<2;30;%dm" % (y, y), .5); pw("rclick")
print([l for l in h.lines() if "menu" in l.lower()])
# paste to label
h.send(b"\x1b[Z", .3)
for _ in range(5): h.send(b"\x1b[Z", .2)
h.send(b"\x16", .4)
print([l.strip(" │┃") for l in h.lines() if "Label" in l])
show(h,7,18)
h.quit()

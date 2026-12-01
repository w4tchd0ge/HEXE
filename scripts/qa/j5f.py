exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "j5lib.py")).read())
DOWN, UP, RIGHT, LEFT, SRIGHT, SLEFT = b"\x1b[B", b"\x1b[A", b"\x1b[C", b"\x1b[D", b"\x1b[1;2C", b"\x1b[1;2D"
fresh()
p = freeport()
write_cfg(base_cfg(p, "") + '\n[oracle]\nbackend = "interactsh"\ntoken = "s3cr3t-TOKEN-value"\n')
h = H(24, 80)
def scr(label, a=1, b=24):
    print("--- SCREEN", label)
    for i, l in enumerate(h.lines()):
        if a <= i + 1 <= b: print("%2d %s" % (i + 1, l))
def F(l): print("--- FILE", l); print(toml_of().decode())
h.goto("Go to Settings")
h.send(DOWN * 5, .3); h.send(b"\r", .4)
scr("oracle", 2, 24)
h.send(DOWN * 2, .3)
scr("token row", 3, 24)
h.send(b"\x03", .5); scr("ctrl+c hidden copy", 22, 24)
h.send(b"v", .5); scr("v shown", 3, 12)
t0 = time.time()
h.send(DOWN, .5); scr("moved off (should hide)", 3, 12)
h.send(UP, .3); h.send(b"v", .4); scr("shown again", 3, 12)
h.send(b"\x03", .5); scr("ctrl+c shown", 22, 24)
# expiry
while time.time() - t0 < 33: h.pump(1)
scr("after 33s", 3, 12)
h.send(b"v", .3); h.goto("Go to Recast"); h.pump(.5); h.goto("Go to Settings"); scr("after tool switch", 3, 12)
# edit token
h.send(b"\r", .5); scr("editing token", 3, 12)
h.send(b"\x15new token\r", .8); F("token changed"); scr("", 3, 12)
# server_url http to other machine -> guard
h.send(UP, .3); h.send(b"\r", .3); h.send(b"\x15http://10.9.8.7:1234\r", .8); scr("server url guard", 3, 24)
h.send(b"\x1b", .4); F("after cancel")
# Verify with a https
h.send(b"\r", .3); h.send(b"\x15https://oast.example\r", .8); F("https url")
h.send(DOWN*3, .2); h.send(b" ", .6); scr("invalid certs guard", 3, 24)
h.send(b"\x1b", .4)
h.quit()

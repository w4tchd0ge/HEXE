exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "j5lib.py")).read())
DOWN, UP = b"\x1b[B", b"\x1b[A"
fresh()
p = freeport()
write_cfg(base_cfg(p, "") + '\n[oracle]\nbackend = "interactsh"\ntoken = "s3cr3t"\n')
h = H(24, 80)
def F(l): print("--- FILE", l); print(toml_of().decode().split("[oracle]")[1])
def setv(v):
    h.send(b"\r", .5); h.send(b"\x15", .2); h.paste(v.encode(), .3); h.send(b"\r", .3)
h.goto("Go to Settings")
h.send(DOWN * 5, .3); h.send(b"\r", .4); h.send(DOWN, .3)
for u in ["http://127.0.0.1@evil.com", "http://localhost:80@evil.com/", "http://127.0.0.1%2f@evil.com", "http://evil.com#@127.0.0.1", "http://evil.com\\@127.0.0.1", "http://127.0.0.1.:80", "http://2130706433/", "http://[::ffff:10.0.0.1]/", "http://LOCALHOST.:1"]:
    setv(u)
    g = h.wait("Esc cancels", 2.5)
    print("%-32s guard=%s" % (u, g), end=" ")
    if g:
        h.send(b"\x1b", .5)
        print("(cancelled; field editing=%s)" % bool(h.find(r"\[.*▏")), end=" ")
        h.pump(.3)
    else:
        h.pump(.5)
        print("status:", h.sc.lines()[23].strip()[-40:], end=" ")
    print("file:", [l for l in toml_of().decode().splitlines() if l.startswith("server_url")])
h.quit()

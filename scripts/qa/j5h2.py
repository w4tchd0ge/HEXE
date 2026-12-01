exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "j5lib.py")).read())
DOWN = b"\x1b[B"
fresh()
p = freeport()
write_cfg(base_cfg(p, "") + '\n[oracle]\nbackend = "interactsh"\ntoken = "s3cr3t"\n')
h = H(24, 80)
h.goto("Go to Settings")
h.send(DOWN * 5, .3); h.send(b"\r", .4); h.send(DOWN, .3); h.send(b"\r", .6)
for n in (3000, 4000, 4090, 5000):
    h.send(b"\x15", .5)
    h.paste(b"x" * n, 1.5); h.send(b"Z", 1.0)
    print(n, h.sc.lines()[9]); print(h.sc.lines()[10:12]); print(h.sc.lines()[23])
h.kill()

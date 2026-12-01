import sys, os, faulthandler
faulthandler.dump_traceback_later(100, exit=True)
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "e5lib.py")).read())
chunk = b"".join(b"\x1b[<35;%d;%dM" % (1 + (i * 7) % 118, 1 + (i * 3) % 29) for i in range(1000))
for flood in (False, True):
    s = mk(30, 120)
    s.send(b"\x11", .5)
    lines = s.text().splitlines()
    n = [i for i, l in enumerate(lines) if "[ Quit ]" in l][0] + 1; x = lines[n - 1].index("[ Quit ]") + 3
    if flood:
        os.set_blocking(s.fd, False)
        data = chunk * 30; off = 0
        while off < len(data):
            try: off += os.write(s.fd, data[off:])
            except BlockingIOError: pass
            try: os.read(s.fd, 1 << 20)
            except BlockingIOError: pass
        os.set_blocking(s.fd, True); s.pump(1.0)
    move(s, x, n, .3)
    t = time.time(); s.click(x, n, t=.3)
    while s.alive() and time.time() - t < 5: s.pump(.1)
    print("flood" if flood else "plain", "click Quit at", (x, n), "alive:", s.alive(), "took", round(time.time() - t, 1))
    if s.alive(): s.show("still")
    s.kill()

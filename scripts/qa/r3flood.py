import os, random
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
random.seed(7)
for proto in sys.argv[1].split(","):
    s = boot(paths=["/ok.png", "/text.svg", "/lines.txt", "/hexbin.bin", "/anim.gif"], rows=40, cols=120, extra_cfg='[render]\nprotocol = "%s"\n' % proto)
    sel(s, 0); s.send(ALT_R, 1.0)
    os.set_blocking(s.fd, False)
    t0 = time.time(); n = 0
    sizes = [(40, 120), (20, 70), (60, 200), (16, 60), (8, 20), (40, 120)]
    while time.time() - t0 < 6:
        ev = b""
        for _ in range(40):
            x, y = random.randint(1, 120), random.randint(1, 40)
            ev += random.choice([b"\x1b[<0;%d;%dM" % (x, y), b"\x1b[<0;%d;%dm" % (x, y), b"\x1b[<32;%d;%dM" % (x, y), b"\x1b[<35;%d;%dM" % (x, y), b"\x1b[<64;%d;%dM" % (x, y), b"\x1b[<65;%d;%dM" % (x, y), b"\x1b[<2;%d;%dM" % (x, y), b"\x1bn", b"\x1br", b"\x01", b"\x03", b"j", b"k", b"\x1b[B", b"\x1b[A", b"\x1b"])
        try: os.write(s.fd, ev)
        except BlockingIOError: pass
        try: d = os.read(s.fd, 1 << 20); s.raw += d; s.sc.feed(d)
        except BlockingIOError: pass
        n += 1
        if n % 25 == 0:
            r, c = random.choice(sizes); s.size(r, c)
    os.set_blocking(s.fd, True)
    s.size(40, 120); s.pump(1.5)
    ok = s.alive(); print(proto, "alive after flood", ok, "rss", s.rss())
    if ok:
        s.send(b"\x1b", .3)
        s.send(b"\x11", .6); lines = s.sc.lines(); q = [i for i, l in enumerate(lines) if "[ Quit ]" in l]
        nq = len(s.raw)
        if q: s.click(lines[q[0]].index("[ Quit ]") + 3, q[0] + 1, t=.2)
        t = time.time()
        while s.alive() and time.time() - t < 6: s.pump(.1)
        tail = s.raw[nq:]
        print("  quit: alive", s.alive(), "alt-screen off", b"\x1b[?1049l" in tail, "kitty d=A", b"a=d,d=A" in tail, "mouse off", b"\x1b[?1006l" in tail)
    s.kill()

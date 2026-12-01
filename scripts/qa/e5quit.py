import sys, os, faulthandler
faulthandler.dump_traceback_later(120, exit=True)
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "e5lib.py")).read())
MODES = re.compile(rb"\x1b\[\?(100[0-6]|1015|1004|2004|1049)([hl])")
def modes(raw):
    st = {}
    for m, v in MODES.findall(raw): st[m.decode()] = v.decode()
    return st
chunk = b"".join(b"\x1b[<35;%d;%dM" % (1 + (i * 7) % 118, 1 + (i * 3) % 29) for i in range(1000))
s = mk(30, 120)
s.send(b"\x11", .5)
lines = s.text().splitlines()
n = [i for i, l in enumerate(lines) if "[ Quit ]" in l][0] + 1; x = lines[n - 1].index("[ Quit ]") + 3
os.set_blocking(s.fd, False)
for _ in range(30):
    try: os.write(s.fd, chunk)
    except BlockingIOError: pass
    try: os.read(s.fd, 1 << 20)
    except BlockingIOError: pass
os.set_blocking(s.fd, True)
t = time.time(); s.click(x, n, t=.2)
while s.alive() and time.time() - t < 8: s.pump(.1)
print("click Quit under flood: alive:", s.alive(), "took", round(time.time() - t, 1), "modes", modes(s.raw))
s.kill()
for sig in (signal.SIGINT, signal.SIGHUP, signal.SIGQUIT):
    s = mk(30, 120); s.pump(.3); move(s, 28, 1)
    os.kill(s.pid, sig); t = time.time()
    while s.alive() and time.time() - t < 6: s.pump(.1)
    print(sig.name, "alive", s.alive(), "modes", modes(s.raw))
    s.kill()

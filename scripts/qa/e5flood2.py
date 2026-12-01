"""E5 flood: 50k motion events pushed as fast as the pty takes them; '?' injected midway; then quit under flood."""
import sys, os, faulthandler
faulthandler.dump_traceback_later(170, exit=True)
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "e5lib.py")).read())
MODES = re.compile(rb"\x1b\[\?(100[0-6]|1015|1004|2004|1049)([hl])")
def ev(n, k=0): return b"".join(b"\x1b[<35;%d;%dM" % (1 + ((i + k) * 7) % 118, 1 + ((i + k) * 3) % 29) for i in range(n))
chunk = ev(1000)
s = mk(30, 120)
os.set_blocking(s.fd, False)
def drain():
    try:
        while True:
            d = os.read(s.fd, 1 << 20)
            if not d: return
            s.raw += d; s.sc.feed(d)
    except (BlockingIOError, OSError): pass
def push(total_chunks, inject=None, at=None):
    sent = 0; off = 0; t0 = time.time(); injected = None
    while sent < total_chunks and time.time() - t0 < 120:
        if inject and sent == at and injected is None and off == 0:
            while True:
                try: os.write(s.fd, inject); break
                except BlockingIOError: drain()
            injected = time.time()
        try: off += os.write(s.fd, chunk[off:])
        except BlockingIOError: drain()
        if off >= len(chunk): off = 0; sent += 1
        drain()
    return time.time() - t0, injected
dur, inj = push(50, b"?", 25)
print("50k events pushed in", round(dur, 1), "s", flush=True)
seen = None
t_end = time.time() + 30
while time.time() < t_end:
    drain()
    if "Help" in s.text() or "Keybind" in s.text() or "help" in s.text().splitlines()[2].lower():
        seen = time.time() - inj; break
    time.sleep(.05)
print("overlay after '?': visible", None if seen is None else round(seen, 1), "s after injection (flood took %.1fs)" % dur, flush=True)
s.show("after flood")
os.set_blocking(s.fd, True)
s.send(b"\x1b", .5)
print("cpu after:", [round(cpu(s.pid, 1), 1) for _ in range(3)], flush=True)
os.set_blocking(s.fd, False)
dur, inj = push(30, b"\x11", 10)
print("ctrl+q injected; pushed", round(dur, 1), flush=True)
drain()
print("confirm dialog visible:", any("uit" in l for l in s.text().splitlines()), flush=True)
os.write(s.fd, b"y")
q = time.time()
while time.time() - q < 20 and s.alive():
    drain(); time.sleep(.05)
print("alive after quit confirm:", s.alive(), "after", round(time.time() - q, 1), "s", flush=True)
drain()
if s.alive():
    os.write(s.fd, b"\r"); q = time.time()
    while time.time() - q < 10 and s.alive(): drain(); time.sleep(.05)
    print("after Enter alive:", s.alive(), flush=True)
st = {}
for m, v in MODES.findall(s.raw): st[m] = v
print("final modes:", st)
s.kill()

import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "R4_lib.py")).read())
# usage: R4_f.py rows cols page : latency of renderer switches (screen-based)
rows, cols, pg = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
s = r4boot([pg], rows, cols)
sel(s, 0, t=.6)


def until(txt, lim=30):
    t = time.time()
    while time.time() - t < lim:
        s.pump(.05)
        if txt in s.text(): return round(time.time() - t, 2)
    return None


s.send(ALT_R, .01)
print("render text appears:", until("HTML text"))
for key, want in ((b"\x1b[17~", "HTML source"), (b"\x1b[17~", "Decoded body"), (b"\x1b[17~", "HTML text"), (b"\x1bn", "HTML source"), (b"\x1bn", "Decoded body"), (b"\x1bn", "HTML text")):
    s.pump(.5)
    s.send(key, .01)
    print(repr(key), want, until(want))
for i in range(20): os.write(s.fd, b"\x1b[17~")
s.pump(.5)
s.send(b"\x1bp", .01)
print("tab key after burst:", until("HTTP history"))
print("leaks", leaks(s.raw), "alive", s.alive())
s.kill()

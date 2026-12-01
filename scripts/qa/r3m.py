import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
MODES = re.compile(rb"\x1b\[\?(100[0-6]|1015|1004|2004|1049)([hl])")
def modes(raw):
    st = {}
    for m, v in MODES.findall(raw): st[m.decode()] = v.decode()
    return st
for env in ({"HEXE_TEST_PANIC": "1"}, {"HEXE_TEST_TASK_PANIC": "1"}):
    fresh(); s = mk(30, 120, extra_cfg='[render]\nprotocol = "kitty"\n', env=env)
    t = time.time()
    while s.alive() and time.time() - t < 5: s.pump(.2)
    print(env, "alive", s.alive(), "d=A:", b"a=d,d=A" in s.raw, "modes", modes(s.raw), "cursor shown", b"\x1b[?25h" in s.raw)
    s.kill()
for sig in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
    s = boot(paths=["/ok.png"], rows=40, cols=120, extra_cfg='[render]\nprotocol = "kitty"\n')
    sel(s, 0); s.send(ALT_R, 1.5); n0 = len(s.raw)
    os.kill(s.pid, sig); t = time.time()
    while s.alive() and time.time() - t < 6: s.pump(.1)
    tail = s.raw[n0:]
    print(sig.name, "alive", s.alive(), "d=A:", b"a=d,d=A" in tail, "modes", modes(s.raw), "altscreen-off", b"\x1b[?1049l" in tail)
    s.kill()

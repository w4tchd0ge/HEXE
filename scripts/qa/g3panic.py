import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
for env in ({"HEXE_TEST_PANIC": "1"}, {"HEXE_TEST_TASK_PANIC": "1"}):
    s = S(30, 110, env=env)
    s.pump(2.5)
    if env.get("HEXE_TEST_TASK_PANIC"):
        s.send(ALT("9"), .5)
        s.pump(1)
    alive = s.alive()
    raw = s.raw
    print(env, "alive:", alive)
    for name, seq in [("leave alt screen", b"\x1b[?1049l"), ("mouse off 1000", b"\x1b[?1000l"), ("sgr mouse off", b"\x1b[?1006l"),
                      ("show cursor", b"\x1b[?25h"), ("bracketed paste off", b"\x1b[?2004l"), ("kitty pop", b"\x1b[<1u")]:
        print("  %-22s %s" % (name, seq in raw))
    tail = raw[raw.rfind(b"\x1b[?1049l"):] if b"\x1b[?1049l" in raw else raw[-300:]
    print("  tail:", tail[:400])
    s.kill()

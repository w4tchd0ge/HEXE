import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r2lib.py")).read())
# panic restore while the app runs
s = boot(rows=30, cols=100, paths=("/json",), env={"HEXE_TEST_PANIC": "1"})
s.pump(1.5)
print("alive", s.alive())
for seq, name in ((b"\x1b[?1049l", "leave alt"), (b"\x1b[?1000l", "mouse off"), (b"\x1b[?25h", "cursor"), (b"\x1b[?1006l", "sgr mouse off"), (b"\x1b[?2004l", "paste off")):
    print(name, seq in s.raw)
print("panic text:", b"deliberate panic" in s.raw)

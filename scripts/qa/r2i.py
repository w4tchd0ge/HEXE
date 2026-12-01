import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r2lib.py")).read())
fresh()
mode = sys.argv[1] if len(sys.argv) > 1 else "ignore"

class Early(S):
    def __init__(s, rows, cols):
        e = dict(os.environ, HOME=QA + "/home", TMPDIR=QA + "/tmp", XDG_STATE_HOME=QA + "/state", XDG_CONFIG_HOME=QA + "/cfgx", XDG_DATA_HOME=QA + "/datax", TERM="xterm-256color")
        for k in ("COLORTERM", "NO_COLOR", "TERM_PROGRAM"): e.pop(k, None)
        s.port = freeport()
        open(QA + "/cfg/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:%d"\nupstream_tls_verify = false\n' % s.port)
        args = ["--data-dir", QA + "/data", "--config-dir", QA + "/cfg", "--log-dir", QA + "/log"]
        s.sc = Screen(rows, cols); s.raw = b""; s.dead = False
        s.pid, s.fd = pty.fork()
        if s.pid == 0: os.execve(BIN, [BIN] + args, e)
        s.size(rows, cols)
        import atexit
t0 = time.time()
s = Early(30, 120); _sessions.append(s)
# type immediately, as soon as first output arrives, and keep typing
s.pump(.15)
if mode == "fast":
    os.write(s.fd, b"\x1b_Gi=31;OK\x1b\\\x1b[6;20;10t\x1b[4;800;1000t\x1b[?62;4;22c")
os.write(s.fd, b"/")
for ch in b"typedduringstartup":
    os.write(s.fd, bytes([ch])); s.pump(.04)
if mode == "late":
    # emulate a terminal that answers late: kitty graphics ok, DA1 w/ sixel, cell size
    s.pump(float(sys.argv[2]) if len(sys.argv) > 2 else .5)
    os.write(s.fd, b"\x1b_Gi=31;OK\x1b\\\x1b[6;20;10t\x1b[4;800;1000t\x1b[?62;4;22c")
s.pump(4.0)
sh(s, "after", (1, 8)); 
print("took", time.time() - t0)
print("raw has DA query:", b"\x1b[c" in s.raw, b"\x1b_G" in s.raw, b"\x1b[16t" in s.raw, b"\x1b[?u" in s.raw)
os.write(s.fd, b"\x1b"); s.pump(.4)
sh(s, "esc", (1, 6))

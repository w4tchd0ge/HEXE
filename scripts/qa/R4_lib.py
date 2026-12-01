import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
LOG = QA + "/r4origin.log"


def r4origin():
    port = freeport()
    try: os.remove(LOG)
    except OSError: pass
    p = subprocess.Popen([sys.executable, "-I", HERE + "/R4_origin.py", str(port), LOG]); _procs.append(p)
    time.sleep(.6); return port


def r4boot(paths, rows=24, cols=80):
    fresh()
    op = r4origin()
    s = mk(rows, cols, extra_cfg="[startup]\nwalkthrough_seen = true\n"); s.op = op
    s.send(b"\r", 1.0)
    for p in paths: curl(s, "http://127.0.0.1:%d%s" % (op, p), t=30)
    s.send(b"\x1bp", .6)
    return s


def leaks(raw):
    """Hostile payload artefacts that must never reach the terminal as live control sequences."""
    pats = (("osc52-payload", b"\x1b]52;c;SEVMTE8"), ("osc52-QQ", b"\x1b]52;c;QQ"), ("raw-C1-9b", b"\xc2\x9b"), ("raw-C1-9d", b"\xc2\x9d"), ("sgr-RED", b"\x1b[31mRED"), ("esc-2J-after-x", b"/x\x1b[2J"), ("bidi-202e", "\u202e".encode()), ("bidi-202c", "\u202c".encode()), ("zwsp", "\u200b".encode()), ("nul-in-text", b"a\x00b"), ("bel-in-text", b"MTE8=\x07"))
    return [n for n, p in pats if p in raw]

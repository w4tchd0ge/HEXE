#!/usr/bin/env python3
"""R5 hands-on: python3 -I R5_run.py <scenario> ; scenarios: normal unavail slow cancel egress quit meta.
Needs a build with --features render-chromium at target/debug/hexe. 127.0.0.1 only."""
import json
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r2lib.py")).read())
F6 = b"\x1b[17~"
CFG = '[startup]\nwalkthrough_seen = true\n[render]\nprotocol = "kitty"\n[render.chromium]\ntimeout_secs = %d\n' + os.environ.get("R5CFG", "")


def pg(cmd):
    return subprocess.run(cmd, shell=True, capture_output=True, text=True).stdout.strip()


def chroms():
    return pg("pgrep -a chrom | grep -v pgrep | grep -c . ")


def profiles():
    return pg("ls -A /tmp/r5qa")


def start(paths, timeout=10, env=None):
    fresh()
    import shutil; shutil.rmtree("/tmp/r5qa", ignore_errors=True); os.makedirs("/tmp/r5qa")
    env = dict({"TMPDIR": "/tmp/r5qa"}, **(env or {}))
    lp = freeport(); lf = QA + "/listener.log"
    try: os.remove(lf)
    except OSError: pass
    p = subprocess.Popen([sys.executable, "-I", HERE + "/R5_listener.py", str(lp), lf]); _procs.append(p)
    op = freeport()
    p = subprocess.Popen([sys.executable, "-I", HERE + "/R5_origin.py", str(op), str(lp)]); _procs.append(p)
    time.sleep(.6)
    s = mk(int(os.environ.get("R5ROWS", 40)), int(os.environ.get("R5COLS", 120)), extra_cfg=CFG % timeout, env=env or {}); s.op = op; s.lf = lf
    s.send(b"\r", 1.0)
    for x in paths:
        curl(s, "http://127.0.0.1:%d%s" % (op, x), t=3)
    s.send(b"\x1bp", .6)
    return s


def top(s):
    return [l for l in s.sc.lines() if "HTML" in l or "hromium" in l or "Render" in l]


def open_render(s, i=0):
    s.click(30, 6 + i, t=.9); s.send(ALT_R, 2.5)


sc = sys.argv[1]
if sc == "normal":
    s = start(["/normal"]); open_render(s, 0); sh(s, "after alt+r", rows=(22, 40))
    for _ in range(4):
        s.send(ALT_N, 3.0); sh(s, "after alt+n", rows=(22, 40)); print(chroms(), "chromium procs")
    s.send(F6, 3.0); sh(s, "after F6", rows=(22, 40))
    print("chromium procs", chroms(), "kitty gfx escapes:", s.raw.count(b"\x1b_G")); s.kill()
elif sc == "unavail":
    s = start(["/normal"], env={"PATH": "/tmp/r5bin"}); open_render(s, 0); sh(s, "no chromium on PATH", rows=(22, 40))
    s.send(ALT_N, 2.0); sh(s, "alt+n", rows=(22, 40)); s.kill()
elif sc == "slow":
    s = start(["/normal"], timeout=30)
    cp = subprocess.Popen(["curl", "-s", "-m", "8", "-x", "http://127.0.0.1:%d" % s.port, "-o", "/dev/null", "http://127.0.0.1:%d/slow" % s.op]); s.pump(3)
    sh(s, "history while /slow in flight", rows=(1, 9)); cp.wait(); s.pump(1.5)
    sh(s, "history after curl gave up", rows=(1, 9))
    s.click(30, 6, t=.5); s.click(30, 7, t=.9)
    s.send(ALT_R, 2); sh(s, "slow selected render", rows=(22, 40))
    print("procs", chroms()); s.kill()
elif sc == "egress":
    s = start(["/egress"]); open_render(s, 0)
    s.send(ALT_N, 4.0) if "hromium" not in s.text() else None
    sh(s, "egress", rows=(22, 40)); time.sleep(3)
    print("LISTENER:", open(s.lf).read() if os.path.exists(s.lf) else "(no connections)"); s.kill()
elif sc == "meta":
    s = start(["/meta"]); open_render(s, 0); s.pump(3); sh(s, "meta", rows=(22, 40)); s.kill()
elif sc == "pin":
    s = start(["/normal"], env=json.loads(os.environ.get("R5ENV", "{}"))); open_render(s, 0)
    sh(s, "pin", rows=(18, 30)); s.kill()
elif sc == "heavy":
    tmo = int(os.environ.get("R5TMO", 30))
    s = start(["/heavy", "/normal"], timeout=tmo)
    t0 = time.time(); s.click(30, 6, t=.3); s.send(ALT_R, .3)
    last = None; pal = False
    while time.time() - t0 < tmo + 20:
        s.pump(1)
        el = time.time() - t0
        rows = s.sc.lines()
        hdr = [l[58:] .strip() for l in rows[22:39] if "HTML" in l or "ailed" in l or "imed" in l or "caling" in l or "endering" in l]
        if hdr != last: print("%5.1fs" % el, hdr); last = hdr
        if not pal and el > 4:
            pal = True; s.send(b"\x10", .8); t1 = "\n".join(s.sc.lines())
            print("%5.1fs palette opened:" % el, ("Command" in t1 or "palette" in t1.lower() or "Search" in t1)); s.send(b"\x1b", .5)
    sh(s, "heavy end", rows=(22, 40)); print("procs", chroms()); s.kill()
elif sc == "cancel":
    how = os.environ.get("R5HOW", "tab")
    s = start(["/heavy", "/normal"], timeout=30)
    s.click(30, 6, t=.3); s.send(ALT_R, 4.0)
    print("rendering?", "Rendering" in s.text(), "procs during:", chroms(), "profiles:", profiles())
    if how == "tab":
        s.click(25, 1, t=1.0)  # Recast tab
    elif how == "sel":
        s.click(30, 7, t=1.0)  # select other row
    elif how == "raw":
        s.send(ALT_R, 1.0)
    print("after switch -> tab line:", [l.strip()[:60] for l in s.sc.lines()[1:3]])
    def chcpu():
        out = pg("ps -eo pcpu,args | grep -i [c]hromium | awk '{s+=$1} END {print s}'"); return out
    for k in range(6):
        s.pump(2); print("cpu%%", chcpu(), end=" "); print("t+%ds procs=%s profiles=%r" % (2 * (k + 1), chroms(), profiles()))
    s.click(16, 1, t=1.0); s.send(b"\x1bp", .5)
    s.kill(); time.sleep(1.5); print("after quit procs", chroms(), "profiles", profiles())
elif sc == "idle":
    s = start(["/normal", "/heavy"], timeout=30)
    s.click(30, 6, t=.3); s.send(ALT_R, 4.0)
    print("rendered:", "px" in s.text(), "procs", chroms(), "profiles", profiles())
    for k in range(14):
        s.pump(10); print("t+%ds procs=%s profiles=%r" % (10 * (k + 1), chroms(), profiles()))
        if chroms() == "0": break
    s.kill()
elif sc == "quit":
    s = start(["/heavy", "/normal"], timeout=30)
    s.click(30, 6, t=.3); s.send(ALT_R, 3.0)
    print("rendering?", "Rendering" in s.text(), "procs", chroms(), "profiles", profiles())
    s.send(b"\x11", 1.5); s.send(b"\r", 1.0)
    print("after ctrl+q screen tail:", [l.strip()[:80] for l in s.sc.lines()[-4:]])
    time.sleep(1.0)
    try:
        r = os.waitpid(s.pid, os.WNOHANG); print("waitpid", r)
    except Exception as e: print("waitpid", e)
    print("procs", chroms(), "profiles", repr(profiles()))
    # terminal restored? alt-screen/mouse/raw-mode sequences in the tail
    tail = s.raw[-300:]
    print("tail has alt-screen leave:", b"\x1b[?1049l" in s.raw, "mouse off:", b"\x1b[?1000l" in s.raw or b"\x1b[?1006l" in s.raw)
    s.kill()
elif sc == "kill9":
    s = start(["/normal", "/egress"], timeout=10)
    s.click(30, 6, t=.3); s.send(ALT_R, 4.0); print("first:", [l[58:100].strip() for l in s.sc.lines()[23:39] if "px" in l])
    pg("pkill -9 -f hexe-chromium-%d-" % s.pid); time.sleep(1)
    s.click(30, 7, t=5.0); print("after kill -9 + select 2:", [l[58:120].strip() for l in s.sc.lines()[23:39] if l[58:120].strip(" │")])
    s.click(30, 6, t=.5); s.click(30, 7, t=6.0); print("again:", [l[58:120].strip() for l in s.sc.lines()[23:39] if "px" in l or "ail" in l or "navail" in l])
    print("alive", s.sc.lines()[0][:40]); s.send(b"\x11", 1); s.send(b"\r", 1); print("procs", chroms()); s.kill()

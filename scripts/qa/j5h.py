exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "j5lib.py")).read())
DOWN = b"\x1b[B"
def cpu(pid):
    f = open("/proc/%d/stat" % pid).read().rsplit(")", 1)[1].split()
    return (int(f[11]) + int(f[12])) / os.sysconf("SC_CLK_TCK")
fresh()
p = freeport()
write_cfg(base_cfg(p, "") + '\n[oracle]\nbackend = "interactsh"\ntoken = "s3cr3t"\n')
h = H(24, 80)
h.goto("Go to Settings")
h.send(DOWN * 5, .3); h.send(b"\r", .4); h.send(DOWN, .3); h.send(b"\r", .6)
for n in (5000, 50000, 500000):
    h.send(b"\x15", .5)
    c0 = cpu(h.pid); t0 = time.time(); h.paste(b"x" * n, .05)
    h.send(b"Z", .05)
    ok = h.wait(r"Z▏", 100); print("paste", n, "visible after", round(time.time() - t0, 2), ok, "cpu s", round(cpu(h.pid) - c0, 1), flush=True)
    if not ok: break
h.kill()

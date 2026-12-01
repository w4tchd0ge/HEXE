import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "L35_e.py")).read().split("if __name__")[0])
h = boot(cfg_extra=ACTS)
open(J + "/bin/nmap", "w").write(FAKE_NMAP); os.chmod(J + "/bin/nmap", 0o755)
h.send(b"\x1bm", .8); h.send(ENTER, .8); scr(h, "sub", 3, 12)
h.send(DOWN, .2); h.send(DOWN, .2); h.send(DOWN, .2); scr(h, "sub3", 3, 12)
h.send(ENTER, 1); scr(h, "nmap confirm", 1, rows)
h.quit()

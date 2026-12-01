import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s4lib.py")).read())
fresh('[[include]]\nhost = "10.0.0.0/8"\n[[include]]\nhost = "app.test"\n')
fake("nmap", r'''echo "nmap $@" >> $QA_DIR/argv.log; python3 -c "print('B'*300)"; sleep 7783''')
fake("ffuf", r'''echo "ffuf $@" >> $QA_DIR/argv.log; sleep 7784''')
wl = QA + "/home/my  lists"; os.makedirs(wl, exist_ok=True); open(wl + "/a.txt", "w").write("a\n")
s = mk(30, 100)
try:
    tools(s)
    run_job(s, "nmap", "10.0.0.1"); confirm(s, 1.0)
    for (r, c) in [(16, 60), (24, 80), (60, 200), (8, 20), (3, 6), (1, 1), (30, 100)]:
        s.size(r, c); s.pump(.7); sh(s, "jobs %dx%d" % (r, c))
    s.size(16, 60); s.pump(.5)
    s.send(b"n", .5); sh(s, "form 60x16")
    click_text(s, "ffuf", ymin=3, t=.4); sh(s, "ffuf form 60x16")
    s.send(TAB, .2); s.send(b"https://app.test/FUZZ", .2); s.send(TAB, .2); s.send(b"\x15", .05)
    s.send((wl + "/a.txt").encode(), .2); s.send(ENTER, .6); sh(s, "ffuf confirm 60x16 (double space path)")
    s.size(80, 24) if False else s.size(24, 80); s.pump(.6); sh(s, "ffuf confirm 80x24")
    s.size(8, 20); s.pump(.6); sh(s, "confirm 20x8")
    s.size(60, 200); s.pump(.6); sh(s, "confirm 200x60", (15, 45))
    s.size(24, 80); s.pump(.3)
    s.send(ESC, .3); s.send(ESC, .3)
finally:
    quit_(s); kill(s); time.sleep(.5); print(pg("sleep 778"))

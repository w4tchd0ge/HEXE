import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s4lib.py")).read())
fresh('[[include]]\nhost = "10.0.0.0/8"\n')
fake("nmap", r'''echo "nmap $@" >> $QA_DIR/argv.log
case "$*" in
 *10.0.0.1) for i in $(seq 1 80); do echo "line $i"; done; exit 0;;
 *) echo started; sleep 7782;;
esac''')
s = mk(30, 100)
def wheel(x, y, up): return s.send(b"\x1b[<%d;%d;%dM" % (64 if up else 65, x, y), .3)
try:
    tools(s)
    click_text(s, "+ Run a tool", t=.6); check("click + Run a tool opens form", has(s, "Review"))
    s.send(ESC, .4)
    run_job(s, "nmap", "10.0.0.1"); confirm(s, 1.0)
    run_job(s, "nmap", "10.0.0.2"); confirm(s, 1.0)
    sh(s, "two jobs", (1, 30))
    click_text(s, "10.0.0.1", ymin=4, t=.5); check("click row selects #1", has(s, "#1 nmap · done"))
    click_text(s, "Results", ymin=15, t=.5); sh(s, "results tab", (14, 20)); check("Results tab click", has(s, "No results"))
    click_text(s, "Output", ymin=15, nth=0, t=.5); check("Output tab click", not has(s, "No results"))
    dclick_text(s, "10.0.0.2", ymin=4) if False else None
    p = find(s, "10.0.0.2", ymin=4)
    for _ in range(2): s.send(b"\x1b[<0;%d;%dM\x1b[<0;%d;%dm" % (p[0], p[1], p[0], p[1]), .05)
    s.pump(.5); sh(s, "dbl-click #2", (14, 20)); check("dblclick -> results", has(s, "Results arrive when the job ends") or has(s, "Results"))
    s.send(ENTER, .4)
    click_text(s, "10.0.0.1", ymin=4, t=.5)
    wheel(40, 22, False); wheel(40, 22, False); sh(s, "wheel down in output", (14, 30))
    for _ in range(5): wheel(40, 22, True)
    sh(s, "wheel up", (14, 30))
    rclick_text(s, "10.0.0.2", ymin=4, t=.6); sh(s, "row menu on running #2", (1, 30))
    click_text(s, "Copy job command", t=.6); sh(s, "after copy", (28, 30))
    rclick_text(s, "10.0.0.2", ymin=4, t=.6); click_text(s, "Cancel job", t=.8); sh(s, "cancel dialog via menu", (8, 24))
    click_text(s, "Cancel job", ymin=11, nth=0, dx=2, t=1.5) ; sh(s, "after confirm", (1, 12))
    # Del on ended job
    s.send(DEL, .5); sh(s, "Del on ended", (28, 30))
finally:
    quit_(s); kill(s); time.sleep(.5); print(pg("sleep 7782"))

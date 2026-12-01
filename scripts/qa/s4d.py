import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s4lib.py")).read())
fresh('[[include]]\nhost = "10.0.0.0/8"\n[[include]]\nhost="127.0.0.1"\n')
fake("nmap", r'''echo "nmap $@" >> $QA_DIR/argv.log
case "$*" in
 *10.0.0.1) python3 -c "print('A'*230)"; echo "err line" >&2; echo "bad: \033]52;c;ZXZpbA==\007 \033[2J \342\200\256rtl"; exit 3;;
 *10.0.0.2) for i in 1 2 3; do echo line$i; sleep 1; done; exit 0;;
 *) sleep 7772;;
esac''')
s = mk(30, 100)
tools(s)
run_job(s, "nmap", "10.0.0.1"); confirm(s, 2.0)
sh(s, "failed job", (1, 30))
c = s.cellat(8, 4)  # status glyph position approx
print("cell", c.ch, c.fg, c.at)
for x in range(1, 20):
    c = s.cellat(x, 4)
    if c.ch == "✗": print("glyph x", x, "fg", c.fg, "bg", c.bg, c.at)
check("UTC header", has(s, "UTC"))
check("ctl chars not raw", s.sc.ctl == 0, s.sc.ctl)
check("no osc leaked", not hasattr(s.sc, "osc") or "52" not in s.sc.osc, getattr(s.sc, "osc", None))
s.send(ALT_Z, .5); sh(s, "alt+z (cut)", (15, 30))
s.send(ALT_Z, .5); sh(s, "alt+z (wrap)", (15, 30))
s.send(ENTER, .6); sh(s, "enter -> results", (15, 24))
s.send(ENTER, .6); sh(s, "enter -> output", (15, 24))
# second job live
run_job(s, "nmap", "10.0.0.2"); confirm(s, 1.2)
sh(s, "live", (1, 30))
s.pump(3.5); sh(s, "done", (1, 22))
quit_(s)
print(pg("sleep 7772"))

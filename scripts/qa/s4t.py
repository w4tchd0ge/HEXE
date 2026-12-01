import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s4lib.py")).read())
SCP = QA + "/data/projects/default/scope.toml"
fresh('[[include]]\nhost = "10.0.0.0/8"\n')
fake("nmap", r'''echo "nmap $@" >> $QA_DIR/argv.log; echo hi; exit 0''')
s = mk(30, 100)
tools(s); run_job(s, "nmap", "10.0.0.1"); confirm(s, 1.5); sh(s, "first run", (1, 6))
quit_(s); s.pump(1.5); kill(s)
os.makedirs(os.path.dirname(SCP), exist_ok=True)
open(SCP, "w").write('[[include]]\nhost = "10.0.0.0/8"\n[[exclude]]\nhost = "10.0.0.1"\n')
open(argvlog(), "w").write("")
s = mk(30, 100)
try:
    tools(s); sh(s, "reopened", (1, 6))
    s.send(b"r", .8); sh(s, "r on excluded", (1, 30))
    print("last:", s.sc.lines()[-1])
    check("no dialog for excluded", not has(s, "Run nmap again?"))
    # scope emptied -> out of scope ask
finally:
    quit_(s); s.pump(1.5); kill(s)
print("argv:", repr(open(argvlog()).read()))
open(SCP, "w").write('')
s = mk(30, 100)
try:
    tools(s); s.send(b"r", .8); sh(s, "r with empty scope", (9, 24))
    check("empty scope asks (destructive)", has(s, "Not in scope") and has(s, "Tab then Enter"))
    s.send(ENTER, .8); s.send(ENTER, .8)
    print("argv after 2 Enters:", repr(open(argvlog()).read()))
finally:
    s.send(ESC, .3); quit_(s); s.pump(1.5); kill(s)

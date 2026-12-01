import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s4lib.py")).read())
fresh('[[include]]\nhost = "10.0.0.0/8"\n')
fake("nmap", 'echo "nmap $@" >> $QA_DIR/argv.log; echo hi; sleep 7781')
s = mk(30, 100)
try:
    tools(s)
    run_job(s, "nmap", "10.0.0.1")
    check("confirm open", has(s, "Run nmap?"))
    s.send(b"\x1b5", .6); sh(s, "alt+5 with dialog", (1, 30))
    s.send(b"\x1b[1;5q", .1)
    # palette
    s.send(b"\x1b[80;6u", .5); sh(s, "ctrl+shift+p?", (1, 12))
finally:
    quit_(s); kill(s)

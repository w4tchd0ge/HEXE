import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s4lib.py")).read())
SC = QA + "/data/projects/default/scope.toml"
fresh('[[include]]\nhost = "10.0.0.0/8"\n')
fake("nmap", 'echo "nmap $@" >> $QA_DIR/argv.log; echo hi; sleep 7781')
s = mk(30, 100)
try:
    tools(s)
    run_job(s, "nmap", "10.0.0.1")
    check("confirm open", has(s, "Run nmap?"))
    open(SC, "w").write('[[include]]\nhost = "10.0.0.0/8"\n[[exclude]]\nhost = "10.0.0.1"\n')
    s.pump(3); sh(s, "after file change", (9, 24))
    s.send(ENTER, 1.5); sh(s, "after Enter", (1, 30))
    print("argv:", open(argvlog()).read() if os.path.exists(argvlog()) else None)
    # now in-app: change scope via Target > Scope? file may not be watched
finally:
    quit_(s); kill(s)

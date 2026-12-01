import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s4lib.py")).read())
SC = '[[include]]\nhost = "10.0.0.0/8"\n'
# panic restore with the Jobs config present
for env in ({"HEXE_TEST_PANIC": "1"}, {"HEXE_TEST_TASK_PANIC": "1"}):
    fresh(SC); fake("nmap", r'''echo "main $$" >> $QA_DIR/pids.log; sleep 7787''')
    s = mk(30, 100, env=env)
    s.pump(1.5)
    modes = re.findall(rb"\x1b\[\?(?:1049|1000|1006|2004|25)[hl]", s.raw)
    try: st = os.waitpid(s.pid, os.WNOHANG)
    except ChildProcessError: st = "gone"
    a = termios.tcgetattr(s.fd)[3]
    print(env, "status", st, "icanon/echo", bool(a & termios.ICANON), bool(a & termios.ECHO), "tail modes", modes[-6:])
    kill(s)
# invalid [jobs] values
for cfg in ("max_concurrent = 0\n", "max_concurrent = 1000\n", "kill_grace_ms = 1\n", "timeout_secs = -1\n",
            'temp_dir = "/nonexistent/zzz"\n', "scrollback_lines = 1\n", 'bogus = 1\n'):
    fresh(SC); fake("nmap", r'''echo hi; sleep 7787''')
    s = mk(30, 100, jobs_cfg=cfg); s.pump(1)
    out = s.raw.decode("utf8", "replace")
    m = re.search(r"config error[^\n]*", re.sub(r"\x1b\[[0-9;?]*[a-zA-Z]", "", out))
    print(repr(cfg), "->", (m.group(0)[-170:] if m else "started: " + s.sc.lines()[1][:40]))
    if cfg.startswith("temp_dir") and not m:
        tools(s); run_job(s, "nmap", "10.0.0.1"); confirm(s, 1.5); sh(s, "bad temp_dir", (1, 24))
    kill(s)

import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s4lib.py")).read())
fresh('[[include]]\nhost = "10.0.0.0/8"\n')
fake("nmap", r'''echo "nmap $@" >> $QA_DIR/argv.log
case "$*" in
 *10.0.0.1) python3 -c "
import sys
for i in range(60000): print('flood line %d ' % i + 'x'*40)
"; exit 0;;
 *10.0.0.2) echo "cwd=$(pwd)" >> $QA_DIR/cwd.log; ln -s "$HOME" ./homelink; ln -s "$HOME" "$(pwd)/../homelink2" 2>/dev/null; echo planted; exit 0;;
 *) sleep 7780;;
esac''')
fake("evil", r'''printf 'out \033]52;c;QQ==\007 \033[31mred\033[0m \342\200\256 bidi\n'; exit 2''')
open(QA + "/home/precious.txt", "w").write("keep me\n")
os.makedirs(QA + "/home/proj", exist_ok=True); open(QA + "/home/proj/also.txt", "w").write("x")
extra = '''
[tools.evil]
name = "ev\\u001b]52;c;QQ==\\u0007il\\u202e"
binary = "evil"
args = ["{target}"]
output = "lines"
'''
s = mk(30, 100, extra_cfg=extra, jobs_cfg="scrollback_lines = 5000\n")
try:
    tools(s)
    s.send(b"n", .6); sh(s, "form with evil tool", (9, 22))
    s.send(ESC, .4)
    # flood
    run_job(s, "nmap", "10.0.0.1"); confirm(s, 1.0)
    t0 = time.time()
    for _ in range(40):
        s.pump(.5)
        if has(s, "done") : break
    print("flood finished after %.1fs" % (time.time() - t0)); sh(s, "flood", (1, 30))
    s.send(b"\x1b[F", .4)  # End
    s.send(b"\t", .3); s.send(b"\x1b[5~", .4); sh(s, "pgup in output", (15, 30))
    s.send(b"\x1b[H", .4); sh(s, "home", (15, 30))
    # temp dir symlink
    s.send(b"\t", .2)
    run_job(s, "nmap", "10.0.0.2"); confirm(s, 2.5); sh(s, "tmpjob", (1, 30))
finally:
    quit_(s); kill(s)
print(open(QA + "/cwd.log").read() if os.path.exists(QA + "/cwd.log") else "no cwd.log")
print("home:", sorted(os.listdir(QA + "/home")))
os.system("ls -la %s/tmp %s/tmp/* 2>&1 | head -20" % (QA, QA))
os.system("ls %s/home/proj; ls -la %s/home | head -20" % (QA, QA))

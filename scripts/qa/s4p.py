import os, random
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s4lib.py")).read())
fresh('[[include]]\nhost = "10.0.0.0/8"\n[[include]]\nhost = "198.51.100.5"\n[[include]]\nhost = "scanme.example"\n[[include]]\nhost = "app.test"\n')
import shutil
shutil.copy(ROOT + "/crates/hexe-core/tests/fixtures/tools/nmap_multi.xml", QA + "/home/scan.xml")
fake("nmap", r'''echo "nmap $@" >> $QA_DIR/argv.log; echo hi; exit 1''')
fake("ffuf", r'''[ "$1" = -V ] && { echo ffuf 2; exit 0; }; echo "ffuf $@" >> $QA_DIR/argv.log; ls -la . >> $QA_DIR/ffufcwd.log; echo "{}" > "${@: -1}" 2>/dev/null; sleep 7785''')
fake("evil", r'''[ "$1" = --version ] && { echo 1; exit 0; }; printf 'out \033]52;c;QQ==\007 \033[31mred\n'; exit 2''')
extra = '''
[tools.evil]
name = "evil\\u202e\\u200b"
binary = "evil"
args = ["{target}"]
output = "lines"

[[actions]]
id = "qa.evil"
label = "evil\\u202e\\u200bx"
tool = "evil"
class = "active"
match = { port = [80] }
args = ["{host}"]
output = "lines"
'''
s = mk(36, 120, extra_cfg=extra)
PASTE = lambda t: b"\x1b[200~" + t + b"\x1b[201~"
try:
    # hostile paste into form target / wordlist
    tools(s); s.send(b"n", .5)
    s.send(PASTE(b"10.0.0.1\x1b[2J\x1b]52;c;QQ==\x07"), .4); s.send(ENTER, .6); sh(s, "hostile target", (9, 24))
    check("no raw ctl", s.sc.ctl == 0, s.sc.ctl)
    s.send(b"\x15", .05); s.send(b"10.0.0.1", .1)
    click_text(s, "ffuf", ymin=11, t=.3); s.send(TAB, .2); s.send(b"\x15", .05); s.send(b"https://app.test/FUZZ", .2)
    s.send(TAB, .2); s.send(b"\x15", .05)
    s.send(PASTE(QA.encode() + b"/home/wl\x1b[2J\xe2\x80\xaeevil  x.txt"), .3); s.send(ENTER, .6); sh(s, "hostile wordlist", (9, 24))
    check("no raw ctl 2", s.sc.ctl == 0, s.sc.ctl)
    s.send(ESC, .3); s.send(ESC, .3)
    # service action with hostile label
    s.send(b"\x1b5", .5); click_text(s, "Services", ymin=2, t=.6)
    s.send(b"i", .5); s.send((QA + "/home/scan.xml").encode(), .2); s.send(ENTER, 1.2)
    click_text(s, "80/tcp", ymin=3, t=.5); rclick_text(s, "80/tcp", ymin=3, t=.6); s.pump(2)
    click_text(s, "Run", ymin=3, t=.8); sh(s, "hostile label submenu", (3, 14))
    check("no raw ctl 3", s.sc.ctl == 0, s.sc.ctl)
    click_text(s, "evil", ymin=3, t=.8); sh(s, "evil confirm", (3, 30))
    s.send(ENTER, 1.5); sh(s, "after evil run", (30, 36))
    s.pump(2); sh(s, "after evil run +2s", (30, 36))
    s.send(b"\x1bJ", .8); sh(s, "tools evil", (1, 24)); sh(s, "toast", (36, 36))
    check("no raw ctl 4", s.sc.ctl == 0, s.sc.ctl)
    # rapid input fuzz
    random.seed(4)
    keys = [b"n", b"r", b"c", DEL, ENTER, ESC, TAB, b"\x1b[Z", b"y", b"j", b"k", ALT_Z if False else b"\x1bz", b"\x1b[A", b"\x1b[B", b"\x1b[5~", b"\x1b[6~", b"\x1b[H", b"\x1b[F", b"x", b"\x1bm", b"\x1b[3;2~"]
    for i in range(1500):
        k = random.choice(keys); os.write(s.fd, k)
        if i % 50 == 0: s.pump(.05)
        if random.random() < .05: os.write(s.fd, b"\x1b[<%d;%d;%dM" % (random.choice([0, 2, 64, 65]), random.randint(1, 120), random.randint(1, 36)))
    s.pump(1.5); sh(s, "after fuzz", (1, 36))
    try: print("alive", os.waitpid(s.pid, os.WNOHANG))
    except ChildProcessError: print("gone")
finally:
    s.send(ESC, .2); s.send(ESC, .2); quit_(s); s.pump(1); kill(s); time.sleep(.5)
    print("sleeps:", pg("sleep 778"))
    os.system("ls -la %s/tmp" % QA)

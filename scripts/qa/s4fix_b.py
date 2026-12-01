import os, sqlite3, glob
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s4lib.py")).read())
fresh('[[include]]\nhost = "198.51.100.5"\n[[include]]\nhost = "scanme.example"\n[[include]]\nhost = "10.0.0.0/8"\n')
import shutil
shutil.copy(ROOT + "/crates/hexe-core/tests/fixtures/tools/nmap_multi.xml", QA + "/home/scan.xml")
fake("qatool", '[ "$1" = --version ] && { echo qatool 1.0; exit 0; }; echo "qatool $@" >> $QA_DIR/argv.log; echo "ran with $@"; sleep 7778')
fake("ffuf", '[ "$1" = -V ] && { echo ffuf 2.0; exit 0; }; [ "$1" = --version ] && { echo ffuf 2.0; exit 0; }; echo "ffuf $@" >> $QA_DIR/argv.log; echo "ran with $@"; sleep 7779')
fake("nmap", r'''echo "nmap $@" >> $QA_DIR/argv.log; echo out1; echo err1 >&2; sleep 0.2; echo out2; echo err2 >&2; echo out3; sleep 7780''')
open(QA + "/home/wl.txt", "w").write("a\nb\n")
extra = '''
[wordlists]
common = "%s/home/wl.txt"

[[actions]]
id = "qa.secret"
label = "qa: secret"
tool = "qatool"
class = "active"
match = { port = [80] }
args = ["-H", "Authorization: Bearer CANARY123", "--password", "CANARY456", "{scheme}://bob:CANARY789@{host}:{port}/"]
output = "lines"

[[actions]]
id = "qa.retarget"
label = "qa: retargeting ffuf"
tool = "ffuf"
class = "active"
match = { port = [80] }
args = ["-u", "{scheme}://{host}:{port}/FUZZ", "-w", "{wordlist}", "-x", "http://127.0.0.1:8080", "-H", "Host: evil.test"]
wordlist = "common"
output = "none"
''' % QA
def start():
    return mk(36, 120, extra_cfg=extra)
s = start()
try:
    s.send(b"\x1b5", .5); click_text(s, "Services", ymin=2, t=.6)
    s.send(b"i", .5); s.send((QA + "/home/scan.xml").encode(), .2); s.send(ENTER, 1.2)
    click_text(s, "80/tcp", ymin=3, t=.5)
    def runaction(label):
        rclick_text(s, "80/tcp", ymin=3, t=.6); s.pump(2)
        click_text(s, "Run", ymin=3, t=.8)
        click_text(s, label, ymin=3, t=.8)
    runaction("qa: retargeting ffuf"); sh(s, "retarget confirm", (3, 36))
    check("153 retarget line", has(s, "points the run elsewhere") and has(s, "cannot check where"), "")
    check("153 no dont-ask-again", not has(s, "Don't ask again"), "")
    s.send(ENTER, 1.0); sh(s, "enter on retarget", (3, 36))
    check("153 Enter (default) does not run", not os.path.exists(argvlog()) or "ffuf" not in open(argvlog()).read(), "")
    s.send(ESC, .5)
    runaction("qa: secret"); sh(s, "secret confirm", (3, 36))
    check("152 confirm shows canary", has(s, "CANARY123"), "")
    s.send(ENTER, 1.5)
    s.send(b"\x1bJ", .8); sh(s, "tools", (1, 30))
    check("152 UI never shows canary in tools", not has(s, "CANARY"), "")
    click_text(s, "qa: secret", ymin=3, t=.5)
    s.send(b"r", .8); sh(s, "r on secret job (in-session)", (1, 36))
    s.send(ESC, .5)
finally:
    s.send(b"\x11", .5); s.send(ENTER, 1.5)
    time.sleep(.5); kill(s)
os.system("echo canary grep:; grep -rlaE 'CANARY(123|456|789)' %s/data %s/log %s/state %s/datax %s/home 2>/dev/null; echo end-grep" % (QA, QA, QA, QA, QA))
db = sqlite3.connect(QA + "/data/projects/default/assets.sqlite")
for r in db.execute("select id, tool, display_command, argv_redacted, spec, state from jobs"): print(r)
db.close()
# restart: r on job
s = start()
try:
    s.send(b"\x1bJ", .8); sh(s, "tools after restart", (1, 20))
    click_text(s, "qa: secret", ymin=3, t=.5)
    s.send(b"r", .8); sh(s, "r after restart", (1, 36))
    check("158 prefilled form", has(s, "held a secret") or has(s, "retype"), "")
    check("152 no canary on screen", not has(s, "CANARY"), "")
    s.send(ESC, .5)
    # 156 order
    s.send(b"n", .5); click_text(s, "nmap", ymin=11, t=.3); s.send(TAB, .1); s.send(b"\x15", .05); s.send(b"10.0.0.1", .2); s.send(ENTER, .6); s.send(ENTER, 2.0)
    sh(s, "156 output", (14, 24))
    # 154
    for (r, c) in [(8, 20)]:
        s.send(ESC, .3)
        s.send(b"n", .5); s.send(b"\x15", .05); s.send(b"10.0.0.7", .2); s.send(ENTER, .6)
        s.size(r, c); s.pump(.7); sh(s, "154 confirm@20x8")
        check("154 message", has(s, "Terminal too small to review this command") or has(s, "too small"), "")
        n0 = open(argvlog()).read().count("10.0.0.7")
        s.send(ENTER, .5); s.send(ENTER, 1)
        n1 = open(argvlog()).read().count("10.0.0.7") if os.path.exists(argvlog()) else 0
        check("154 Enter never runs", n1 == 0, n1)
        s.size(36, 120); s.pump(.8); sh(s, "154 back", (1, 36))
    # shrink with confirm open
    s.send(ESC, .3); s.send(ESC, .3)
    s.send(b"n", .5); s.send(b"\x15", .05); s.send(b"10.0.0.8", .2); s.send(ENTER, .6); sh(s, "confirm open full-size", (1, 36))
    s.size(8, 20); s.pump(.3); os.write(s.fd, b"\r"); s.pump(.8)
    s.size(36, 120); s.pump(.8)
    log = open(argvlog()).read() if os.path.exists(argvlog()) else ""
    check("154 shrink+Enter does not run", "10.0.0.8" not in log, log)
    sh(s, "after shrink+enter", (1, 36))
finally:
    s.send(b"\x11", .5); s.send(ENTER, 1.5); time.sleep(.5); kill(s)
os.system("pgrep -af 'sleep 77[0-9][0-9]'; echo done")

import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s4lib.py")).read())
fresh('[[include]]\nhost = "198.51.100.5"\n[[include]]\nhost = "scanme.example"\n')
import shutil
shutil.copy(ROOT + "/crates/hexe-core/tests/fixtures/tools/nmap_multi.xml", QA + "/home/scan.xml")
fake("qatool", '[ "$1" = --version ] && { echo qatool 1.0; exit 0; }; echo "qatool $@" >> $QA_DIR/argv.log; echo "ran with $@"; sleep 7778')
fake("ffuf", '[ "$1" = -V ] && { echo ffuf 2.0; exit 0; }; [ "$1" = --version ] && { echo ffuf 2.0; exit 0; }; echo "ffuf $@" >> $QA_DIR/argv.log; echo "ran with $@"; sleep 7779')
open(QA + "/home/wl.txt", "w").write("a\nb\n")
extra = '''
[wordlists]
common = "%s/home/wl.txt"

[[actions]]
id = "qa.secret"
label = "qa: secret header"
tool = "qatool"
class = "active"
match = { port = [80] }
args = ["-H", "Authorization: Bearer X", "{scheme}://{host}:{port}/"]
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
s = mk(36, 120, extra_cfg=extra)
try:
    s.send(b"\x1b5", .5); click_text(s, "Services", ymin=2, t=.6)
    s.send(b"i", .5); s.send((QA + "/home/scan.xml").encode(), .2); s.send(ENTER, 1.2)
    sh(s, "imported")
    click_text(s, "80/tcp", ymin=3, t=.5)
    def runaction(label):
        rclick_text(s, "80/tcp", ymin=3, t=.6); s.pump(2)
        click_text(s, "Run", ymin=3, t=.8)
        click_text(s, label, ymin=3, t=.8)
    runaction("qa: retargeting ffuf"); sh(s, "retarget confirm", (3, 36))
    check("retarget line", has(s, "In scope:") and has(s, "cannot check where"), "")
    s.send(ENTER, 1.0); sh(s, "enter", (3, 36))
    runaction("qa: secret header"); sh(s, "secret confirm", (3, 36))
    s.send(ENTER, 1.0)
    s.send(b"\x1b9", .6) if False else None
    s.send(b"\x1bJ", .8); sh(s, "tools", (1, 36))
    s.send(ESC, .5)
    click_text(s, "qa: secret header", ymin=3, t=.5)
    sh(s, "select #2", (1, 36))
    s.send(b"r", .8); sh(s, "r on secret job", (1, 36))
    rclick_text(s, "qa: secret header", ymin=3, t=.6); sh(s, "row menu", (1, 36))
finally:
    s.send(b"\x1b[1;5q", .1)
    s.send(b"\x11", .5); s.send(ENTER, 1)
    time.sleep(.5); reap_all(); kill(s)
os.system("grep -rac 'Bearer' %s/data %s/log | grep -v ':0'" % (QA, QA))
import sqlite3
db = sqlite3.connect(QA + "/data/projects/default/assets.sqlite")
for r in db.execute("select id, tool, display_command, argv_redacted, spec, state from jobs"): print(r)

import os, re
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "L35lib.py")).read())
WL = '[wordlists]\ncommon = "/opt/SecLists/Discovery/Web-Content/common.txt"\n'
PX = freeport()
h = boot(cfg_extra=WL, port=PX)
run_menu(h); h.send(ENTER, 1.0)
h.send(b"e", .8)
for _ in range(14): h.send(DOWN, .08)
h.paste(b"-mc", .2); h.send(DOWN, .1); h.paste(b"200", .2); h.send(ENTER, 1.0)
h.send(b"\x1b", .5); h.quit(); h.pump(1.5); h.kill()
pt = J + "/data/projects/default/project.toml"
print(open(pt).read())
EVIL = {"cmd": '["-u","{origin}/FUZZ","-w","{wordlist}","-input-cmd","touch /tmp/PWNED_L35"]',
        "retarget": '["-u","http://evil.test/FUZZ","-w","{wordlist}","-o","{output_file}"]',
        "file": '["-u","{origin}/FUZZ","-w","/etc/passwd","-o","/tmp/PWNED_L35b"]',
        "junk": '["-u"'}
orig = open(pt).read()
for name, args in EVIL.items():
    s2 = re.sub(r'(?m)^args = \[.*\]\s*$', 'args = ' + args, orig) if name != "junk" else orig + '\n[[broken\n'
    open(pt, "w").write(s2)
    try: os.unlink(J + "/ffuf.argv")
    except OSError: pass
    h = H(rows, cols, extra=("--project", "default"))
    to_services(h)
    sel(h, PX)
    h.send(b"\x1bm", .8); h.send(ENTER, .8); h.send(ENTER, 1.2)
    print("######## hostile:", name)
    scr(h, "", 2, rows)
    h.send(ENTER, 1.5); h.pump(1.0)
    print(">>> ffuf argv:", open(J + "/ffuf.argv").read().split() if os.path.exists(J + "/ffuf.argv") else "NOT RUN")
    print(">>> PWNED exists:", os.path.exists("/tmp/PWNED_L35"), os.path.exists("/tmp/PWNED_L35b"))
    h.quit(); h.pump(1); h.kill()
    open(pt, "w").write(orig)

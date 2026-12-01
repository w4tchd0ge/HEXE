import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "L35lib.py")).read())
open("/tmp/l35_wl_a.txt", "w").write("a\n") if False else None
fresh_pre = None
PORT = None
def go():
    global PORT
    h = boot(cfg_extra='[wordlists]\ncommon = "/opt/SecLists/Discovery/Web-Content/common.txt"\nraft-small-directories = "/opt/SecLists/Discovery/Web-Content/raft-small-directories.txt"\n')
    return h
h = go()
run_menu(h); h.send(ENTER, .8); scr(h, "confirm", 1, rows)
h.send(b"w", .6); scr(h, "wordlist menu", 1, rows)
h.send(DOWN, .2); h.send(ENTER, .8); scr(h, "confirm raft", 1, rows)
h.send(b"w", .6); h.send(ENTER, .8)
# Mouse: click Edit command
h.clickt(r"\[ Edit"); h.pump(.8); scr(h, "edit", 1, rows)
h.send(ESC if False else b"\x1b", .5); scr(h, "after esc", 1, rows)
h.send(ENTER, 1.5); scr(h, "after run", 1, rows)
print(open(J + "/ffuf.argv").read() if os.path.exists(J + "/ffuf.argv") else "NO ARGV")
h.quit()

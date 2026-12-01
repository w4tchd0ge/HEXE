import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "L35lib.py")).read())
WL = '[wordlists]\ncommon = "/opt/SecLists/Discovery/Web-Content/common.txt"\n'
h = boot(cfg_extra=WL, ports=[(443, "https", True)], port=443)
def dlg(label, a=4, b=None):
    print("=== " + label)
    for i, l in enumerate(h.lines()):
        if "┃" in l and a <= i + 1 <= (b or rows - 1) and l.split("┃")[1].strip(" ┃│") != "": print("%2d %s" % (i + 1, l))
    print(" status:", h.lines()[rows - 1])
def edit_open(): h.send(b"e", .8)
run_menu(h); h.send(ENTER, 1.0)
edit_open()
for _ in range(14): h.send(DOWN, .08)
h.paste(b"-mc 200", .3); h.send(ENTER, 1.0); dlg("space: first Enter", 14, 22)
h.send(ENTER, 1.0); dlg("space: second Enter keeps")
# reset
edit_open()
for _ in range(16): h.send(DOWN, .08)
dlg("on Reset row?", 14, 19)
h.send(ENTER, 1.0); dlg("after reset")
# dont ask again then edit
h.send(b" ", .4); dlg("ticked", 14, 22)
h.send(b"e", .8)
for _ in range(14): h.send(DOWN, .08)
h.paste(b"-mc", .2); h.send(DOWN, .1); h.paste(b"200", .2); h.send(ENTER, 1.0); dlg("edited with dont-ask ticked earlier", 4, 23)
h.send(ENTER, 1.5); h.pump(1.0)
print("argv:", open(J + "/ffuf.argv").read().split())
# reopen: dont-ask state?
run_menu(h); h.send(ENTER, 1.0); dlg("reopen after tick+edited run", 4, 23)
h.quit()

import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "L35lib.py")).read())
WL = '[wordlists]\ncommon = "/opt/SecLists/Discovery/Web-Content/common.txt"\n'
h = boot(cfg_extra=WL, ports=[(443, "https", True), (80, "http", False)], port=443)
def dlg(label):
    print("=== " + label)
    for i, l in enumerate(h.lines()):
        if "┃" in l and 3 <= i + 1 <= rows - 1 and l.split("┃")[1].strip(" ┃│") != "": print("%2d %s" % (i + 1, l))
    print(" status:", h.lines()[rows - 1])
run_menu(h); h.send(ENTER, 1.0); dlg("443 confirm")

def ed():
    print("=== editor")
    for i, l in enumerate(h.lines()):
        if 3 <= i + 1 <= rows - 1 and "┃" in l: print("%2d %s" % (i + 1, l))
    print(" status:", h.lines()[rows - 1])
h.send(b"e", .8)
h.send(b"\x15", .1)
for _ in range(14): h.send(DOWN, .08)
h.paste(b"-mc 200", .3); ed()                     # a space in one field
h.send(b"\x15", .1); h.paste(b"-mc", .2); h.send(DOWN, .2); h.paste(b"200", .2)
h.send(ENTER, 1.0); dlg("after apply -mc 200")
h.send(b"e", .8); ed()
h.send(b"\x1b", .6); dlg("esc from editor -> confirm?")
h.send(b"e", .8)
h.send(DOWN, .1)   # field 2
h.send(b"\x15", .1); h.send(ENTER, .8); dlg("cleared field 1 (-u) + apply")
h.send(b"\x1b", .5); h.send(b"\x1b", .5)
h.send(b"e", .8)
for _ in range(17): h.send(DOWN, .08)
ed()
h.send(ENTER, 1.0); dlg("after Reset")
h.send(b" ", .4); dlg("ticked don't ask")
h.send(ENTER, 1.5); scr(h, "ran", 20, rows)
# second run with don't-ask ticked: should run straight?
run_menu(h); h.send(ENTER, 1.0); scr(h, "2nd (dont ask)", 3, rows)
h.pump(1.0)
h.quit()

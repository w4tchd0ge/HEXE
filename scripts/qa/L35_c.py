import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "L35lib.py")).read())
fresh(); p = freeport()
open(J + "/real.txt", "w").write("a\n"); os.makedirs(J + "/dir")
write_cfg('# top comment\n[proxy]\nlisten = "127.0.0.1:%d"\n\n[wordlists]\n# the main list\ncommon = "%s/real.txt"  # inline\nmissing = "%s/nope.txt"\nadir = "%s/dir"\nraft-small-directories = "~/x.txt"\n\n[ui]\n# after\n' % (p, J, J, J))
h = H(rows, cols, extra=("--project", "default"))
def cfg(): print("CFG>>", open(cfgpath()).read().replace(J, "$J").replace("\n", "\n    "))
h.goto("Settings"); h.clickt(r"Wordlists   "); h.pump(.6)
h.send(ENTER, .6)   # focus the list
scr(h, "focus list", 1, rows)
h.send(DOWN, .3); scr(h, "on common", 18, rows)   # footer
h.send(ENTER, .5); scr(h, "edit common", 1, rows)
h.send(b"\x15", .2); h.paste(b"/zzz-nope", .3); h.send(ENTER, .8); scr(h, "after edit", 1, rows); cfg()
h.send(b"\x1b[3~", .8); scr(h, "after del", 1, rows); cfg()
h.send(b"\x1a", .6); scr(h, "after ctrl+z", 1, rows); cfg()
h.quit()

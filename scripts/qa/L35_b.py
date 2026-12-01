import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "L35lib.py")).read())
mode = sys.argv[1]
h = boot()
os.makedirs(J + "/dd"); os.mkfifo(J + "/ff"); os.symlink("/opt/SecLists/Discovery/Web-Content/common.txt", J + "/sl.txt")
os.symlink(J + "/ff", J + "/slff"); os.symlink(J + "/dd", J + "/sldd")
os.symlink(J + "/nowhere", J + "/dangling.txt"); open(J + "/ok.txt", "w").write("x\n")
run_menu(h); h.send(ENTER, .8)
if mode == "mouse":
    h.clickt(r"\[ Use this list \]", dx=3); h.pump(1); scr(h, "after mouse use")
    print(open(cfgpath()).read())
else:
    h.send(b"c", .6); scr(h, "prompt", 3, 24)
    for path in [J + "/slff", J + "/sldd", J + "/nope.txt", J + "/dd", J + "/ff", J + "/dangling.txt", "relative.txt", "~/nothing", "", " ", J + "/sl.txt"]:
        h.send(b"\x15", .1)
        h.paste(path.encode(), .2); h.send(ENTER, 1.0)
        print("=== path %r" % path.replace(J, "$J")); scr(h, "", 11, 13)
        if mode == "one": break
    print(open(cfgpath()).read())
h.quit()

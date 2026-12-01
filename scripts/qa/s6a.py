exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s6lib.py")).read())
h = s6boot(24, 80)
print("to_creds", to_creds(h)); show(h, 1, 24, "creds empty")
h.send(b"a", .6); show(h, 1, 24, "form")
for k in range(3):
    h.send(b"\t", .3)
show(h, 1, 24, "after 3 tabs")
h.send(b"\x1b", .5); show(h, 1, 24, "after esc")
h.quit()

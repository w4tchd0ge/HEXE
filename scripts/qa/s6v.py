exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s6lib.py")).read())
h = s6boot(24, 80, kc="memory")
to_creds(h)
h.click(5, 5, 0, .6)  # + Add


def form():
    return [l.strip(" │┃") for l in h.lines()[7:14]]


for row, name in ((8, "label"), (10, "user"), (11, "domain"), (12, "hosts"), (13, "secret")):
    h.click(30, row, 0, .4)
    h.send(("T" + name).encode(), .3)
    print(name, "->", form())
h.click(30, 9, 0, .4)
print("kind click:", form()[1])
h.click(30, 9, 0, .4)
print("kind click2:", form()[1])
h.quit()

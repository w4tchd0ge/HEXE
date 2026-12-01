exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L9_lib.py")).read())
import sys
rows = int(os.environ.get("ROWS", "24")); cols = int(os.environ.get("COLS", "80"))


def review(h, target, prof=0):
    h.send(b"n", .6)
    h.send(b"\x7f" * 80, .2)
    h.send(target.encode(), .3)
    for _ in range(prof):
        h.send(DOWN, .1)
    h.send(ENTER, 1.2)
    return [l for l in h.lines() if l.strip()]


SCOPES = {
    "pathonly": '[[include]]\npath = "/app"\n',
    "star": '[[include]]\nhost = "*"\n',
    "portlim": '[[include]]\nhost = "127.0.0.1"\nport = "443"\n',
    "none": None,
    "lo": '[[include]]\nhost = "127.0.0.1"\n',
    "net": '[[include]]\nhost = "10.0.0.0/8"\n',
}
which = sys.argv[1]
prof = int(os.environ.get("PROF", "0"))
targets = sys.argv[2:]
h = l9boot(rows, cols, scope=SCOPES[which])
to_services(h)
for t in targets:
    ls = review(h, t, prof)
    print("=== scope", which, "target", t)
    for l in ls[3:-1]:
        print(l)
    h.send(b"\x1b", .4)
    h.send(b"\x1b", .4)
print("argv.log:", argv())
print("alive", h.alive())
h.quit()

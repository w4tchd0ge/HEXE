exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L10_lib2.py")).read())
# path-only include: nothing is in scope; port-limited include; empty-state toasts
P = 41000
for label, SC in (("path-only", '[[include]]\npath = "/app"\n'), ("port-limited", '[[include]]\nhost = "127.0.0.1"\nport = "41001"\n')):
    h = boot_hosts({"127.0.0.1": [P, P+1, P+2]}, SC)
    palette(h, "Run action on matching")
    h.send(ENTER, 1.0)
    show(h, 1, rows, label + " pick")
    h.send(ENTER, 1.5)
    print(label, "last:", h.lines()[rows-1])
    show(h, 1, rows, label + " after enter")
    h.send(b"\x1b", .5)
    print(runs())
    h.quit()
# filter that shows nothing
h = boot_hosts({"127.0.0.1": [P, P+1]}, '[[include]]\nhost = "127.0.0.1"\n')
h.send(b"/", .3)
h.send(b"zzzz", .3)
h.send(ENTER, .5)
palette(h, "Run action on matching")
h.send(ENTER, 1.0)
print("nothing shown:", h.lines()[rows-1])
h.quit()

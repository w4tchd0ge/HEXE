exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L10_lib2.py")).read())
# QA-530 re-check, case 4: narrow an include (no explicit exclude) while jobs are queued. ROWS=40.
P = 41000
SC = '[[include]]\nhost = "127.0.0.1"\n\n[[include]]\nhost = "127.0.0.3"\n'
h = boot_hosts({"127.0.0.1": [P, P+1, P+2], "127.0.0.3": [P+3, P+4, P+5]}, SC)
open(J + "/hold", "w").close()
palette(h, "Run action on matching"); h.send(ENTER, 1.0); h.send(ENTER, 1.5); h.send(ENTER, 2.5)
print(runs())
x, y = [t for t in h.find(r"Scope 2") if t[1] == 2][0]
h.click(x, y, t=1.0)
show(h, 1, 14, "scope tab")
h.send(b"j", .3)
h.send(b"\x10", .2); h.wait("Command palette", 5); h.send(b"Disable", .5); show(h, 1, 14, "pal"); h.send(ENTER, 1.0)
show(h, 1, 14, "after disable")
os.remove(J + "/hold"); h.pump(10)
print(runs())
h.send(b"\x1bJ", 1.0)
show(h, 1, 11, "jobs")
h.quit()

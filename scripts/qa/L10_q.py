exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L10_lib2.py")).read())
# QA-530 re-check, case 2: single (non-batch) Tools jobs queued behind a held one, host then excluded. ROWS=40.
P = 41000
SC = '[[include]]\nhost = "127.0.0.0/24"\n'
h = boot_hosts({"127.0.0.1": [P, P+1, P+2]}, SC)
open(J + "/hold", "w").close()
for port in (P, P+1, P+2):
    sel(h, port)
    h.send(b"\x1bm", .8); h.send(ENTER, .8); h.send(ENTER, 1.0); h.send(ENTER, 1.5)
print(runs())
for x, y in h.find(r"127\.0\.0\.1"):
    if y > 3:
        h.click(x, y, t=.5)
        break
h.send(b"e", 1.0)
print(h.lines()[rows-1])
os.remove(J + "/hold")
h.pump(8)
print(runs())
h.send(b"\x1bJ", 1.0)
show(h, 1, 11, "jobs")
h.send(ENTER, 1.0)
show(h, 1, 30, "detail")
h.quit()

exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L10_lib2.py")).read())
P = 41000
SC = '[[include]]\nhost = "127.0.0.0/24"\n'
h = boot_hosts({"127.0.0.1": [P, P+1, P+2], "127.0.0.3": [P+3, P+4, P+5]}, SC)
open(J + "/hold", "w").close()
palette(h, "Run action on matching"); h.send(ENTER, 1.0); h.send(ENTER, 1.5); show(h, 1, 12, "confirm")
h.send(ENTER, 2.5)
print(runs())
for x, y in h.find(r"127\.0\.0\.3"):
    if y > 3:
        h.click(x, y, t=.5)
        break
h.send(b"e", 1.0)
print(h.lines()[rows-1])
show(h, 3, 12, "after exclude")
os.remove(J + "/hold")
h.pump(10)
print(runs())
print(h.lines()[rows-1])
h.send(b"\x1bJ", 1.0)
show(h, 1, 11, "jobs")
h.quit()

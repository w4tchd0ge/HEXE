exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L10_lib2.py")).read())
import time
# 150 services on 15 hosts, 15 running at once held open: Shift+S must stop every running and queued job; a new batch then starts
SC = '[[include]]\nhost = "127.0.0.0/24"\n'
hosts = {"127.0.0.%d" % (i + 1): [42000 + j for j in range(10)] for i in range(15)}
h = boot_hosts(hosts, SC)
open(J + "/hold", "w").close()
palette(h, "Run action on matching")
h.send(ENTER, 1.2)
h.send(ENTER, 2.5)
h.send(ENTER, 3.0)
print("running procs:", alive(), "starts:", len(runs()))
print(h.lines()[2][:60])
h.send(b"S", 0.3)
print(h.lines()[rows-1])
for i in range(20):
    h.pump(.5)
    if alive() == 0:
        break
print("alive after stop:", alive(), "t~", i * .5)
h.pump(3)
print("starts after:", len(runs()), h.lines()[rows-1], "|", h.lines()[2][:50])
# second batch right after stop is accepted
os.remove(J + "/hold")
palette(h, "Run action on matching")
h.send(ENTER, 1.2)
h.send(ENTER, 2.5)
h.send(ENTER, 1.0)
print("2nd:", h.lines()[rows-1])
for i in range(40):
    h.pump(.5)
    if "ffuf done" in h.lines()[rows-1] or "ffuf on" in h.lines()[rows-1]:
        break
print(h.lines()[rows-1], "alive", alive())
h.quit()

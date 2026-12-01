exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L10_lib2.py")).read())
import time
# many services: >256 is refused; 120 quick jobs (burst) must end the batch (QA-471) and Stop must clear one
SC = '[[include]]\nhost = "127.0.0.0/24"\n'
N = int(os.environ.get("N", "300"))
hosts = {"127.0.0.%d" % (i + 1): [42000 + j for j in range(10)] for i in range(N // 10)}
h = boot_hosts(hosts, SC)
h.pump(2)
if os.environ.get("NOISY"): open(J + "/noisy", "w").close()
palette(h, "Run action on matching")
h.send(ENTER, 0.6); print("toast?", h.lines()[rows-1]); h.pump(1)
print("pick:", [l for l in h.lines() if "Run on" in l])
h.send(ENTER, 2.5)
print("last:", h.lines()[rows-1])
show(h, 1, rows, "after enter") if N > 256 else None
if N <= 256:
    h.send(ENTER, 1.0)
    t0 = time.time()
    seen = ""
    while time.time() - t0 < 240:
        h.pump(.5)
        L = h.lines()
        if "ffuf" in L[2] and L[2] != seen:
            seen = L[2]
            print(int(time.time() - t0), L[2][:60])
        if "ffuf on" in L[rows-1] or "ffuf done" in L[rows-1] or "ffuf ·" in L[rows-1]:
            print("END toast", L[rows-1])
            break
    print("title now:", h.lines()[2][:60])
    print("started", len([r for r in runs() if r.startswith("START")]), "alive", alive())
h.quit()

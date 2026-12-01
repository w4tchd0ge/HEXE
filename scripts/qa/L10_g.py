exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L10_lib2.py")).read())
# summary toast at the end + kill -9 of one job + title progress
P = 41000
SC = '[[include]]\nhost = "127.0.0.0/24"\n'
h = boot_hosts({"127.0.0.1": [P, P+1, P+2, P+3, P+4]}, SC)
open(J + "/hold", "w").close()
palette(h, "Run action on matching"); h.send(ENTER, 1.0); h.send(ENTER, 1.5); h.send(ENTER, 2.0)
print(runs())
# kill -9 the running ffuf
out = subprocess.run("ps -eo pid,args | grep '[l]10/bin/ffuf' | awk '{print $1}'", shell=True, capture_output=True, text=True).stdout.split()
print("pids", out)
for p in out:
    os.kill(int(p), 9)
os.remove(J + "/hold")
seen = []
for i in range(60):
    h.pump(.3)
    L = h.lines()
    t = L[2]
    if not seen or seen[-1][0] != t:
        seen.append((t, L[rows-1]))
    if "done" in L[rows-1] or "ffuf on" in L[rows-1] or "ffuf ·" in L[rows-1]:
        print("TOAST:", L[rows-1])
for s in seen:
    print(s)
print(runs())
h.quit()

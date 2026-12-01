import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
s = boot(40, 120, nfind=1)
time.sleep(2.5)
s.send(b"\t", .3)
s.send(b"\x1b[B\x1b[B", .2)  # severity
t0 = time.time()
for i in range(60):
    os.write(s.fd, b"\x1b[C" if (i // 6) % 2 == 0 else b"\x1b[D")
s.pump(1.5)
print("rapid done", time.time() - t0)
sh(s, "after rapid", (2, 8)); print(status(s))
# rapid status via mouse clicks
p = s.find("Confirmed")[0]
for i in range(30): os.write(s.fd, b"\x1b[<0;%d;%dM\x1b[<0;%d;%dm" % (p[0]+1, p[1], p[0]+1, p[1]))
s.pump(1.5); sh(s, "after clicks", (2, 8)); print(status(s))
# concurrency: unsaved description + add evidence from elsewhere
for i in range(7): s.send(b"\x1b[B", .1)
sh(s, "pos", (2, 14))
print("alive", s.alive())
s.kill()

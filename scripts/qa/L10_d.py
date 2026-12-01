exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L10_lib.py")).read())
import subprocess as sp
P = 41000
h = boot([P, P+1, P+2, P+3, P+4, P+5], oos_ports=[P+8, P+9])
def pick(label):
    palette(h, "Run action on matching"); h.send(ENTER, 1.0)
    L = h.lines(); print(label, [l for l in L if "Run on" in l])
    h.send(b"\x1b", .4)
h.send(b"/", .3); h.send(b"name:http", .3); h.send(ENTER, .5)
pick("name:http")
h.clickt(r"scope", dx=1, ymin=4); h.pump(.5); show(h, 3, 6, "scope chip clicked")
pick("name:http + scope")
open(J + "/hold", "w").close()
palette(h, "Run action on matching"); h.send(ENTER, 1.0); h.send(ENTER, 1.5)
show(h, 1, rows, "confirm")
h.send(ENTER, 2.5); show(h, 1, 8, "running"); print(runs())
print("ffuf procs:", sp.run("ps -eo pid,ppid,args | grep '[l]10/bin/ffuf' | wc -l", shell=True, capture_output=True, text=True).stdout)
# status bar hints
print(h.lines()[rows-1])
# stop via shift+s
h.send(b"S", 1.0); show(h, 3, 4, "title after S"); print(h.lines()[rows-1])
h.pump(3); print(h.lines()[rows-1]); show(h, 3, 4, "title end")
print("alive ffuf:", sp.run("ps -eo pid,ppid,args | grep '[l]10/bin/ffuf' | wc -l", shell=True, capture_output=True, text=True).stdout)
h.send(b"\x1bJ", 1.0); show(h, 1, 14, "jobs")
h.quit()

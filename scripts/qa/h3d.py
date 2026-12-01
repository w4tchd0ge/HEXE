#!/usr/bin/env python3
"""H3: palette diff, step toasts, swap/remove/clear, synced scroll, status hints."""
import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "h3lib.py")).read())

s = S(24, 80)
s.send(ALT("8"), .6); s.click(5, 4)
a = "".join("row %02d value=%d\r\n" % (i, i if i % 7 else -i) for i in range(60))
b = "".join("row %02d value=%d\r\n" % (i, i) for i in range(60))
s.paste(a); s.paste(b); s.send(ALT("w"), .6)
s.show("long diff")
# status bar hints when diff focused
s.click(5, 14)
print([l for l in s.sc.lines()][-1])
s.send("\x1b[1;3C", .3)
# step to the end
for i in range(12): s.send(RIGHT_ALT, .15)
check("Last difference toast", s.has("Last difference"), s.sc.lines()[-1])
for i in range(14): s.send(LEFT_ALT, .15)
check("First difference toast", s.has("First difference"), s.sc.lines()[-1])
# synced scroll: wheel over left diff
l0 = [l[:38] for l in s.sc.lines()[10:12]]
s.wheel(10, 15, up=False, n=5)
s.show("after wheel x5 over left diff")
rows = s.sc.lines()
lf = [l[1:38].strip() for l in rows[10:22]]; rt = [l[41:78].strip() for l in rows[10:22]]
print(lf[:3], rt[:3])
check("synced wheel same first row #", lf[0][:6] == rt[0][:6], (lf[0], rt[0]))
s.wheel(60, 15, up=True, n=2)
rows = s.sc.lines(); lf = [l[1:38].strip() for l in rows[10:22]]; rt = [l[41:78].strip() for l in rows[10:22]]
check("synced wheel up over right", lf[0][:6] == rt[0][:6], (lf[0], rt[0]))
s.send("\x1b[1;5B", .3)  # ctrl+down
rows = s.sc.lines(); lf = [l[1:38].strip() for l in rows[10:22]]; rt = [l[41:78].strip() for l in rows[10:22]]
check("ctrl+down syncs", lf[0][:6] == rt[0][:6], (lf[0], rt[0]))
s.send("\x1b[6~", .3)
rows = s.sc.lines(); lf = [l[1:38].strip() for l in rows[10:22]]; rt = [l[41:78].strip() for l in rows[10:22]]
check("pgdn syncs", lf[0][:6] == rt[0][:6], (lf[0], rt[0]))
s.show("after pgdn")
# palette: diff
s.send("\x1b[112;6u", .4)
s.send("diff", .5)
s.show("palette 'diff'")
t = s.text()
for k in ("Compare words", "Compare bytes", "Next difference", "Previous difference", "Send to Comparer", "Send response to Comparer"):
    check("palette diff finds " + k, k in t)
s.send("\x1b", .3)
# swap via palette
s.send("\x1b[112;6u", .4); s.send("Swap", .4); s.send("\r", .5)
s.show("after swap")
s.send("\x1b[112;6u", .4); s.send("Remove Comparer", .4); s.send("\r", .5)
s.show("after remove")
s.send("\x1b[112;6u", .4); s.send("Clear Comparer", .4); s.send("\r", .5)
s.show("after clear")
check("Cleared toast", s.has("Cleared"), s.sc.lines()[-1])
s.kill()

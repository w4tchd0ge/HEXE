#!/usr/bin/env python3
"""H3: wheel over lists keeps the pick; list scroll after hidden-tab sends; intercept label."""
import sys, os, time
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "h3lib.py")).read())
s = S(24, 80)
s.send(ALT("8"), .6); s.click(5, 4)
for i in range(20):
    s.paste("item number %d\r\nbody\r\n" % i, .1)
s.show("20 items")
title = s.sc.lines()[2]
s.wheel(10, 5, up=True, n=10)
s.show("after wheel up x10 over list1")
check("wheel keeps pick", title[:20] == s.sc.lines()[2][:20] or "#" in s.sc.lines()[2], (title, s.sc.lines()[2]))
s.wheel(10, 5, up=False, n=3)
print(s.sc.lines()[2], "|", s.sc.lines()[3])
# page keys in list
s.send("\x1b[5~", .3); print("pgup:", s.sc.lines()[2])
s.send("g", .3); print("g:", s.sc.lines()[2])
# keyboard: Enter compares words; remove via palette
s.send("\r", .6); print("enter:", [l for l in s.sc.lines() if "Compare:" in l])
s.send("\x1b[112;6u", .4); s.send("Remove Comparer", .4); s.send("\r", .6); print("remove:", s.sc.lines()[-1].strip()[-40:], s.sc.lines()[2])
s.kill()

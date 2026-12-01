#!/usr/bin/env python3
"""B5 intercept arming via menu + palette."""
import sys, subprocess, os, shutil
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "b5lib.py")).read())
shutil.rmtree(QA + "/data", ignore_errors=True)
OP = origin()
s = S(24, 80)
s.send(ALT("W"), .8)
s.click(30, 6, b=2, t=.5); s.show("right-click table (empty)")
s.send("\x1b", .3)
s.send("\x1b[27;6;80~", .5); s.show("palette? ")

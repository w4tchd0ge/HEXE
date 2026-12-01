"""Rapid disable/enable cycles of the demo plugin with action keys mashed in between.
usage: tv4_cycle.py NAME N   (app NAME already booted, on the Hosts tab)"""
import os, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from tv4lib import *

name, n = sys.argv[1], int(sys.argv[2])
a = App.__new__(App)
a.sock = "tv4" + name
a.d = os.path.join(SCR, name)
a.bin = BIN


def goto(title):
    a.tm("send-keys", "-t", "qa", "C-p")
    time.sleep(0.15)
    a.tm("send-keys", "-t", "qa", "-l", title)
    time.sleep(0.15)
    a.tm("send-keys", "-t", "qa", "Enter")
    time.sleep(0.2)


goto("Go to Extens")
for i in range(n):
    # select the Demo row, disable, enable, mash keys
    a.tm("send-keys", "-t", "qa", "Home", "d", "e", "d", "e", "d")
    time.sleep(0.1)
    a.tm("send-keys", "-t", "qa", "e")
    time.sleep(0.15)
    if i % 5 == 0:
        goto("Go to Hosts seen")
        a.tm("send-keys", "-t", "qa", "n", "s", "n", "M-m", "Escape", "n")
        time.sleep(0.15)
        goto("Go to Extens")
time.sleep(1)
print("alive", a.alive())
print(a.screen())

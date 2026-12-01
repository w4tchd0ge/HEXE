import sys, os, subprocess, faulthandler
faulthandler.dump_traceback_later(150, exit=True)
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "e5lib.py")).read())
def bg(s, x, y): return s.cellat(x, y).bg
s = mk(30, 120)
base = bg(s, 28, 1)
move(s, 28, 1); print("hover tab:", bg(s, 28, 1), "base", base)
s.send(b"\x10", .4)
print("palette opened over hovered tab: tab bg", bg(s, 28, 1), "palette visible", "Command palette" in s.text())
s.send(b"\x1b", .4)
print("after palette closed (no motion): tab bg", bg(s, 28, 1))
move(s, 28, 1); print("re-hover", bg(s, 28, 1))
# resize clears
s.size(30, 100); s.pump(.5); print("after resize (no motion) tab bg", bg(s, 28, 1), "(expect base)")
move(s, 28, 1); print("hover after resize", bg(s, 28, 1))
s.size(30, 120); s.pump(.5)
# resize tiny while hovering
move(s, 28, 1); s.size(8, 20); s.pump(.4); s.size(30, 120); s.pump(.5); print("alive after tiny", s.alive(), "bg", bg(s, 28, 1))
# menu opened by keyboard while mouse parked on a row, then close via Esc
s.send(b"\x1b[<2;50;7M", .3); s.send(b"\x1b[<2;50;7m", .3)
print("menu open:", "Send to Recast" in s.text())
move(s, 60, 30); s.send(b"\x1b", .3)
print("menu closed:", "Send to Recast" not in s.text())
# dialog (quit) hover on Cancel then Esc
s.send(b"\x11", .4); lines = s.text().splitlines()
n = [i for i, l in enumerate(lines) if "[ Cancel ]" in l][0] + 1; x = lines[n - 1].index("[ Cancel ]") + 3
a = bg(s, x, n); move(s, x, n); print("Cancel hover", a, "->", bg(s, x, n))
s.send(b"\x1b", .3); print("dialog closed:", "Quit hexe" not in s.text(), "cancel cell now", bg(s, x, n))
s.kill()
# drag with hover=false
s = mk(30, 120, "[mouse]\nhover = false\n")
s.send(b"\x1b[<0;10;22M", .2); os.write(s.fd, b"\x1b[<32;30;22M"); s.pump(.2); s.send(b"\x1b[<32;50;23M", .2); s.send(b"\x1b[<0;50;23m", .3)
print("alive after drag with hover=false:", s.alive())
# splitter drag: find border between request/response at col 60/61?
s.click(28, 1); print("click tab works with hover=false:", s.has("Recast"))
s.kill()

exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L6_lib.py")).read())
for l in h.lines()[30:59]: print(l[78:])
print(h.lines()[-1])

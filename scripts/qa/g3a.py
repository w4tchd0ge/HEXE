import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
s = S(24, 80)
s.show("start")
print(s.find(r"Logger"))
curl(s, "/a?x=1"); curl(s, "/nf"); curl(s, "/err", "POST")
for k in "1234567890":
    pass
done(s)

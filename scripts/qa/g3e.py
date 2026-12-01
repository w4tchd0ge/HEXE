import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
s = S(30, 110)
seed(s)
s.send(ALT("9"), .6)
print(title(s)); print("\n".join(rows(s)))
for f in ["nf", "host:localhost", "method:post", "status:4xx", "status:200-204", "status:204-200", "status:404", "source:recast", "tool:proxy", "method:get status:2xx", "status:x", "host:", "NF", "host:LOCALHOST", "method:get method:put", "source:ffuf", "source:proxy source:recast"]:
    filt(s, f)
    print("=== filter", repr(f)); print(title(s)); print("\n".join(rows(s))[:900])
    ln(s, 3, 4)
done(s)

import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
s = S(30, 110)
seed(s)
s.send(ALT("9"), .6)
cases = ['"', "'", "*", "%", "_", "NEAR(a b)", "a OR b", "nf AND x", "'; DROP TABLE history;--", "\\", "host:%", "host:'", "method:\"", "status:99999999999",
         "status:-1", "status:1-", "status:-", "status:4xx-5xx", "status:0", "status:65536", "source:", "source:%", "‮evil‬", "a\u0000b", "\x1b[31mred\x1b[0m\x1b]0;pwned\x07",
         "​zero", "😀" * 50, "nf" * 5000, "x" * 100000, "ab", "a", "é", "host:‮localhost"]
for c in cases:
    s.send("/", .15); s.send(b"\x15", .05)
    if len(c) > 200: s.paste(c, .5)
    else: s.paste(c, .2) if ("\x1b" in c or "\x00" in c) else s.send(c, .2)
    s.send("\r", .5)
    alive = s.alive()
    t = title(s)
    print(repr(c[:30]), len(c), "alive" if alive else "DEAD", "|", re.sub(r"[━]+", "━", t)[:70], "| rows", len(rows(s)), "| bar:", s.sc.lines()[-1].strip()[-50:])
    if not alive: break
    # check no stray escape effects: window title / screen
    s.send("x", .2)
ln(s, 0, 6, "end")
# the terminal title or odd cells
print("raw has OSC0 pwned:", b"pwned" in s.raw.split(b"\x1b]0;")[-1][:10] if b"\x1b]0;" in s.raw else "no OSC0 emitted")
print("rss", s.rss())
done(s)

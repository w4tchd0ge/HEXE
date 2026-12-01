"""S2: Copy host / Copy host:port never copies unverified names. S23_ID=w"""
import os, re, string, base64
os.environ.setdefault("S23_ID", "w")
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(40, 120)
to_services(s)
import_file(s, Q + "/hostile.xml")
import_file(s, Q + "/scopes.xml")


def copied(since):
    out = []
    for m in re.finditer(rb"\x1b\]52;[a-z]*;([A-Za-z0-9+/=]*)(?:\x07|\x1b\\)", s.raw[since:]):
        out.append(base64.b64decode(m.group(1)))
    return out


def menu_item(label):
    s.send(b"\x1bm", .6)
    for x, y in s.find(re.escape(label) + r"\s*(?:│|┃|$|\s)"):
        pass
    for y, l in enumerate(s.sc.lines()):
        i = l.find(label)
        if i >= 0 and "┃" in l:
            s.click(i + 3, y + 1, t=.6); return True
    return False


for flt, svc in (("192.0.2.10", 2), ("192.0.2.20", 2), ("192.0.2.41", 2), ("192.0.2.25", 2), ("multi.example", 0), ("ptronly", 0), ("noaddr", 0), ("192.0.2.23", 2)):
    pick(s, flt, svc)
    for label in ("Copy host:port", "Copy host", "Copy URL"):
        # "Copy host" substring also matches "Copy host:port": find exact by regex on row
        n0 = len(s.raw)
        s.send(b"\x1bm", .6)
        found = False
        for y, l in enumerate(s.sc.lines()):
            if "┃" in l and re.search(r"┃\s+" + re.escape(label) + r"(\s{2,}|\s*┃)", l):
                i = l.find(label); s.click(i + 3, y + 1, t=.7); found = True; break
        print(flt, svc, label, "=>", copied(n0) if found else "(row not found/disabled)", "|", s.sc.lines()[-1][-50:].strip())
        s.send(ESC, .2); s.send(ESC, .2)

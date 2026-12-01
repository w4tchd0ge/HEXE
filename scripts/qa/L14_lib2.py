exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L14_lib.py")).read())

SCOPE = "".join('[[include]]\nhost = "%s"\n\n' % x for x in ["127.0.0.1", "localhost"] + ["127.0.0.%d" % i for i in range(2, 12)])


def fake_nmap_map(mapping, sleep=0):
    """mapping: {last-arg target: fixture name}. Prints the fixture to stdout (nmap -oX -)."""
    cases = "".join('  %s) f=%s ;;\n' % (t, FX + n) for t, n in mapping.items())
    open(J + "/bin/nmap", "w").write('''#!/bin/bash
[ "$1" = "--version" ] && { echo "Nmap version 7.94SVN ( https://nmap.org )"; exit 0; }
for a; do t="$a"; done
case "$t" in
%s  *) f=/dev/null ;;
esac
sleep %s
cat "$f"
''' % (cases, sleep)); os.chmod(J + "/bin/nmap", 0o755)
    for t in ("sleep", "cat"):
        if not os.path.exists(J + "/bin/" + t): os.symlink("/bin/" + t, J + "/bin/" + t)


def run_nmap(h, target, wait=0.3):
    h.goto("Tools"); h.send(b"n", .6); h.paste(target.encode(), .2); h.send(ENTER, .6); h.send(ENTER, wait)


def bar(h): return h.lines()[rows - 1].strip()


def watch(h, secs):
    seen = []; end = time.time() + secs
    while time.time() < end:
        h.pump(.1); m = re.sub(r"^.*?Intercept (on|off)\s+", "", bar(h))
        if m and (not seen or seen[-1] != m): seen.append(m)
    return seen


def results_tab(h):
    for x, y in h.find(r"Results"):
        if y > 10: h.click(x + 1, y, t=.6); return True
    return False

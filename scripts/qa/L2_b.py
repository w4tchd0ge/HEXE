exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
# Tools-tab runs of fake [tools.*]. usage: COLS= ROWS= python3 L2_b.py SCENARIO...
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))
h = s5boot(rows, cols, cfg_extra="[jobs]\ntimeout_secs = 4\nkill_grace_ms = 300\n")


os.symlink("/bin/sleep", J + "/bin/sleep")


def tool(name, body):
    p = J + "/bin/" + name
    open(p, "w").write("#!/bin/bash\n" + body + "\n"); os.chmod(p, 0o755)


HOSTILE = r'''printf 'a\033]52;c;ZXZpbA==\007b\n'
printf 'dcs\033P1$r0m\033\\x\n'
printf 'bidi \342\200\256evil\342\200\254 \342\201\246iso\342\201\251 zw\342\200\213x\n'
printf 'cr AAAAAAAA\rBBBB\n'
printf 'col \033[31mred\033[0m \033[38;2;1;2;3mtrue\033[0m \033[1;42mbg\033[0m\n'
printf 'csi cursor \033[2J\033[H\033[10;10Hjump\n'
printf 'title \033]0;pwned\007 \033]8;;http://x\007link\033]8;;\007\n'
printf 'c1 \302\233 31m \302\235 52;c;AA \n'
printf 'nul \000 bell \007 bs \010\010 tab\there\n'
printf 'incomplete \033]52;c;QUJD' '''


def tools_tab():
    h.goto("Tools")


FIRST = [True]


def run(name, target="127.0.0.1", wait=1.0):
    """name: nmap (default chip) or subfinder (two right arrows)."""
    h.send(b"n", .6)
    if name == "subfinder": h.send(b"\x1b[C\x1b[C", .3)
    if FIRST[0]: h.send(target.encode(), .2); FIRST[0] = False
    h.send(ENTER, .6); h.send(ENTER, wait)


tools_tab()
for sc in sys.argv[1:]:
    if sc == "timeout":
        tool("nmap", 'echo started; sleep 30'); run("nmap"); h.pump(8); show(h, 1, rows, "timeout")
    if sc == "hostile":
        tool("nmap", HOSTILE); run("nmap"); h.pump(2); show(h, 1, rows, "hostile")
        h.wheel(30, 18, True, 10); show(h, 12, 23, "hostile scrolled up")
        for y, l in enumerate(h.lines(), 1):
            for w in ("red", "true", "bg"):
                i = l.find("col red true bg")
                if i >= 0 and w == "red": print("cell attrs", [(c.ch, c.fg, c.bg, c.at) for c in (h.cellat(i + 5 + k, y) for k in (0, 4, 9))], "ref", (lambda c: (c.ch, c.fg, c.bg, c.at))(h.cellat(i + 1, y)))
        for pat in (b"\x1b]52", b"\x1bP1$r", b"\xe2\x80\xae", b"\xe2\x81\xa6", b"pwned", b"\x1b]0;hexe", b"\x1b]8;", b"\xc2\x9b", b"\xc2\x9d"):
            print("RAW contains", pat, pat in h.raw)
h.quit()

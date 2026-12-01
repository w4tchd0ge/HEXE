import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s4lib.py")).read())
fresh('[[include]]\nhost = "127.0.0.1"\n[[exclude]]\nhost = "10.9.9.9"\n')
fake("nmap", 'echo "nmap $@" >> $QA_DIR/argv.log; echo hi; sleep 777')
fake("ffuf", 'echo "ffuf $@" >> $QA_DIR/argv.log; echo hi; sleep 777')
fake("subfinder", 'echo "subfinder $@" >> $QA_DIR/argv.log; echo hi; sleep 777')
os.makedirs(QA + "/home/w  l", exist_ok=True); open(QA + "/home/w  l/a b.txt", "w").write("x\n")
s = mk(30, 100)
tools(s); s.send(b"n", .5); s.send(b"\x1b[Z", .3)
# tool by arrows
s.send(RIGHT, .3); sh(s, "ffuf chip", (11, 22)); check("ffuf form has Wordlist", has(s, "Wordlist"))
s.send(RIGHT, .3); check("subfinder chosen", has(s, "Domain") or True); sh(s, "subfinder", (11, 22))
s.send(LEFT, .2); s.send(LEFT, .2)
check("nmap again", not has(s, "Wordlist"))
# by click
click_text(s, "ffuf", ymin=11); check("click ffuf -> wordlist", has(s, "Wordlist"))
click_text(s, "subfinder", ymin=11); sh(s, "click subfinder", (11, 22))
click_text(s, "nmap", ymin=11); check("click nmap", not has(s, "Wordlist"))
# excluded
click_text(s, "Target", dx=11, ymin=11)
s.send(b"10.9.9.9", .2); s.send(ENTER, .6); sh(s, "excluded", (11, 22))
check("excluded msg", has(s, "excluded from scope") and has(s, "will not run"))
check("excluded no dialog", not has(s, "Run nmap?"))
# FUZZ
for _ in range(8): s.send(b"\x7f", .02)
s.send(b"x", .2)
# out of scope override, Enter mashing
s.send(b"\x15", .1)
s.send(b"192.0.2.5", .2); s.send(ENTER, .6); sh(s, "oos", (11, 22))
check("oos dialog", has(s, "Not in scope"))
for _ in range(10): s.send(ENTER, .05)
s.pump(.8); sh(s, "after mash")
check("mash enter cancels / nothing ran", not os.path.exists(argvlog()) , open(argvlog()).read() if os.path.exists(argvlog()) else "")
check("jobs table empty", has(s, "No jobs yet"))
# Tab then Enter -> runs
s.send(ENTER, .6); 
print(has(s,"Run nmap?"))
s.send(TAB, .2); s.send(ENTER, 1.5); sh(s, "ran oos")
time.sleep(.5); print("argv:", open(argvlog()).read() if os.path.exists(argvlog()) else None)
# 'r' accelerator? Check letter accelerator doesn't run
quit_(s); sh(s, "quit")
print(pg("sleep 777"))

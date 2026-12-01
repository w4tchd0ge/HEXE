#!/usr/bin/env python3
"""A7 logging/crash QA. usage: a7.py  (runs all scenarios, prints results)"""
import os, pty, sys, time, select, signal, subprocess, tempfile, glob, shutil, re
B = os.environ.get("HEXE_BIN") or os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "target", "debug", "hexe")
def cli(args, env=None):
    e = dict(os.environ); e.update(env or {})
    r = subprocess.run([B]+args, capture_output=True, stdin=subprocess.DEVNULL, env=e, timeout=10)
    return r.returncode, r.stdout.decode(errors="replace"), r.stderr.decode(errors="replace")
def drain(fd, t=0.6):
    out=b""; end=time.time()+t
    while time.time()<end:
        if select.select([fd],[],[],0.05)[0]:
            try: d=os.read(fd,65536)
            except OSError: break
            if not d: break
            out+=d
    return out
def run(args, env=None, keys=None, sig=None, pre=1.0, post=1.5):
    pid, fd = pty.fork()
    if pid==0:
        e=dict(os.environ, TERM="xterm-256color", COLORTERM="truecolor"); e.update(env or {})
        os.execve(B,[B]+args,e)
    import fcntl, termios, struct
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH",30,100,0,0))
    o=drain(fd,pre)
    # answer kitty/DA1 query
    if b"\x1b[c" in o or b"\x1b[?u" in o: os.write(fd,b"\x1b[?0u\x1b[?62c"); o+=drain(fd,0.3)
    mid=o
    if sig: os.kill(pid,sig)
    if keys: os.write(fd,keys)
    o+=drain(fd,post)
    end=time.time()+4; st=None
    while time.time()<end:
        p,s=os.waitpid(pid,os.WNOHANG)
        if p: st=s; break
        time.sleep(0.05)
    if st is None: os.kill(pid,9); os.waitpid(pid,0); st="HUNG"
    else: st = os.waitstatus_to_exitcode(st)
    return st, o
def strip(b):
    s=b.decode("utf8","replace"); return re.sub(r"\x1b\[[0-9;?<>=]*[ -/]*[@-~]|\x1b[()][A-Z0-9]|\x1b[=>]"," ",s)
def logs(d): return "".join(open(f,errors="replace").read() for f in sorted(glob.glob(d+"/hexe.*.log")))
def T(n=""): return tempfile.mkdtemp(prefix="hexe-qa-"+n)
def show(title, *a):
    print("==",title); [print("  ",x) for x in a]
if __name__=="__main__":
    for a in (["--help"],["-h"],["--version"],["-V"],["--bogus"],["--log-dir"],["--debug","--debug"],["--log-dir","/tmp/a","--log-dir","/tmp/b"],["--help","--debug"],["extra"]):
        rc,o,e=cli(a); show("cli "+" ".join(a), f"rc={rc}", "out="+o[:80].replace("\n","|"), "err="+e[:120].replace("\n","|"))
    d=T("n"); st,o=run(["--log-dir",d],keys=b"\x11"); show("normal quit",f"st={st}", "files="+str(os.listdir(d)), "term-text="+strip(o)[-150:].strip()); print(logs(d))
    d=T("d"); st,o=run(["--log-dir",d,"--debug"],keys=b"\x11"); show("debug",f"st={st}"); print(logs(d))
    d=T("t"); st,o=run(["--log-dir",d],env={"HEXE_LOG":"trace"},keys=b"\x11"); show("trace",f"st={st}", f"lines={len(logs(d).splitlines())}")
    d=T("i"); st,o=run(["--log-dir",d],env={"HEXE_LOG":"[[bad=="},keys=b"\x11"); show("invalid",f"st={st}"); print(logs(d))

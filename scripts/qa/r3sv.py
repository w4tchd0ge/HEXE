import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
CPAL = b"\x1b[112;6u"
s = boot(paths=["/ok.png"], rows=40, cols=120)
sel(s, 0); s.send(ALT_R, 1.2)
s.send(CPAL, .5); s.send("backend and protocol as", .5); s.send(b"\r", .3); print("toast:", s.sc.lines()[-1].strip()[-80:]); s.pump(1)
print(open(cfgpath()).read())
# save with a symlinked config
s.kill()
os.remove(cfgpath()); real = QA + "/cfg/real.toml"
open(real, "w").write('# keep me\n[proxy]\nlisten = "127.0.0.1:%d"\n' % freeport())
os.symlink(real, cfgpath())
s = mk(40, 120); s.op = rorigin(); curl(s, "http://127.0.0.1:%d/ok.png" % s.op); s.send(b"\x1bp", .5)
open(real, "w").write('# keep me\n[proxy]\nlisten = "127.0.0.1:%d"\n' % s.port)
sel(s, 0); s.send(ALT_R, 1.2)
s.send(CPAL, .5); s.send("image protocol", .5); s.send(b"\r", .4); s.send(CPAL, .5); s.send("backend and protocol as", .5); s.send(b"\r", .3); print("toast:", s.sc.lines()[-1].strip()[-80:]); s.pump(1)
print("symlink still link:", os.path.islink(cfgpath())); print(open(real).read())
s.kill(); os.remove(cfgpath())

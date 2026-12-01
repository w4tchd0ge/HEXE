import sys, os, subprocess, shutil
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
cases = {
 "bidi": '[history]\n"history.comment" = "ctrl+‮k"\n"history.clear_filters" = "‮x"\n[global]\n"app.quit" = ["ctrl+​q"]\n',
 "zw": '[recast]\n"recast.cast" = ["ctrl+​‍space", "f​5"]\n',
 "combining": '[history]\n"history.comment" = "ć́́́́́́́́́"\n"history.sort_next_column" = "́"\n',
 "garbage": '\x00\x01[[[[ = = =\n"a" = \n\xff\xfe',
 "badtype": '[global]\n"app.quit" = 5\n"x" = {a=1}\n[nope]\n"y"="z"\n',
 "huge": '[history]\n' + ''.join('"history.comment%d" = "ctrl+k"\n' % i for i in range(200000)),
 "longchord": '[history]\n"history.comment" = "' + "ctrl+" * 50000 + 'k"\n',
 "unicode_action": '[history]\n"‮history.comment" = "ctrl+k"\n',
 "dup": '[history]\n"history.comment" = "s"\n"history.sort_next_column" = "s"\n',
 "dup2": '[history]\n"history.comment" = "s"\n[global]\n"app.help" = "s"\n',
}
for name, body in cases.items():
    d = os.path.join(Q, "cfg_h_" + name); os.makedirs(d, exist_ok=True)
    open(os.path.join(d, "keymap.toml"), "wb").write(body.encode("utf8", "surrogatepass") if name != "garbage" else body.encode("latin1"))
    open(os.path.join(d, "config.toml"), "w").write('[proxy]\nlisten = "127.0.0.1:%d"\n' % (18780 + list(cases).index(name)))
    ARGS = ["--project", "j1h", "--config-dir", d, "--data-dir", os.path.join(Q, "data1")]
    t = T(30, 110, args=ARGS)
    alive = t.alive()
    print("=====", name, "alive:", alive)
    if alive:
        t.send("\x1b2", .4)
        print("status:", t.sc.lines()[-1].strip()[:100])
        print("top:", t.sc.lines()[0].strip()[:100])
        t.send("?", .6)
        L = t.sc.lines()
        print("\n".join(l[:110] for l in L[1:12]))
        t.send("\x1b", .2)
        t.send("\x11", .3); t.send("\r", .5)
        print("after quit alive:", t.alive())
    else:
        print(t.sc.text()[:600])
    t.kill()

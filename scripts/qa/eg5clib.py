"""EG5b real-app harness: like eg5lib, but every XDG dir (state, config, data) points under the
scratch dir, so a run never writes ~/.local/state, ~/.config or ~/.local/share.
Scratch root: target/qa-eg5b-real (EG5_QA)."""
import os, sys, time
os.environ.setdefault("EG5_QA", "qa-eg5b-real")
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg5_seed import *  # noqa: F401,F403
import eg2lib


def _env(d):
    return ("env -u DISPLAY HEXE_KEYCHAIN=memory XDG_STATE_HOME={d}/xdg/state XDG_CONFIG_HOME={d}/xdg/config "
            "XDG_DATA_HOME={d}/xdg/data XDG_CACHE_HOME={d}/xdg/cache").format(d=d)


class CApp(eg2lib.App):
    """App with all XDG dirs scratch-local."""

    def __init__(self, *a, keymap=None, **k):
        super().__init__(*a, **k)
        for s in ("state", "config", "data", "cache"):
            os.makedirs(self.d + "/xdg/" + s, exist_ok=True)
        if keymap is not None:
            with open(self.d + "/cfg/keymap.toml", "w") as f:
                f.write(keymap)

    def start(self, wait=3.0, project=None, example=False):
        tgt = "--example" if example else "--project %s" % (project or self.project)
        cmd = "%s %s --config-dir %s/cfg --data-dir %s/data --log-dir %s/log %s" % (
            _env(self.d), self.bin, self.d, self.d, self.d, tgt)
        self.tm("new-session", "-d", "-s", "qa", "-x", str(self.cols), "-y", str(self.rows), cmd)
        time.sleep(wait)

    def quit(self):
        t0 = time.time()
        self.key("C-q", t=0.3)
        self.key("Enter", t=0.1)
        while self.alive() and time.time() - t0 < 15:
            time.sleep(0.05)
        dt = time.time() - t0
        self.kill()
        return dt


def at(a, needle):
    return find(a, needle)


def clickon(a, needle, dx=1, b=0, t=0.8):
    p = find(a, needle)
    if not p:
        print("!! not found:", needle)
        return False
    a.click(p[0] + dx, p[1], b=b, t=t)
    return True


def show(a, label="", width=None):
    s = a.screen()
    lines = [l.rstrip() for l in s.splitlines()]
    print("=== " + label)
    print("\n".join(l[:width] if width else l for l in lines if l.strip()))
    return s

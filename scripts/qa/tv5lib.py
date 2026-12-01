"""TV4 QA harness: private tmux server, throwaway dirs, loopback only."""
import os, sys, time, subprocess, shutil, socket, threading
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import eg2lib
from eg2lib import App as _App, sh, proxy_get

SCR = "/home/user/.claude/jobs/7ed083d4/tmp/qa-tv5"
BIN = eg2lib.MINE


class App(_App):
    def __init__(self, name, shell="lens", rows=40, cols=120, port=18600, keymap=None, extra_cfg=""):
        d = os.path.join(SCR, name)
        super().__init__(BIN, "tv5" + name, port, d, shell=shell, rows=rows, cols=cols, extra_cfg=extra_cfg)
        if keymap is not None:
            with open(d + "/cfg/keymap.toml", "w") as f:
                f.write(keymap)

    def start(self, wait=3.0, project=None):
        os.makedirs(self.d + "/state", exist_ok=True)
        xe = os.environ.get("TV5_ENV", "")
        cmd = "env -u DISPLAY -u WAYLAND_DISPLAY HOME=%s/fakehome XDG_CONFIG_HOME=%s/xc XDG_STATE_HOME=%s/state XDG_DATA_HOME=%s/xd XDG_CACHE_HOME=%s/xca " % ((self.d,)*5) + xe + " HEXE_KEYCHAIN=memory %s --config-dir %s/cfg --data-dir %s/data --log-dir %s/log --project %s" % (
            self.bin, self.d, self.d, self.d, project or self.project)
        self.tm("new-session", "-d", "-s", "qa", "-x", str(self.cols), "-y", str(self.rows), cmd)
        time.sleep(wait)

    def wait_for(self, s, t=5):
        end = time.time() + t
        while time.time() < end:
            if s in self.screen():
                return True
            time.sleep(0.2)
        return False

    def find(self, s):
        for i, l in enumerate(self.screen().splitlines()):
            j = l.find(s)
            if j >= 0:
                return (j + 1, i + 1)
        return None

    def resize(self, c, r):
        self.tm("resize-window", "-t", "qa", "-x", str(c), "-y", str(r))
        time.sleep(0.8)


SERVER_CODE = r'''
import http.server, sys
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(s):
        open(sys.argv[2],"a").write("%s %s %s\n"%(s.command,s.path,s.headers.get("Host")))
        s.send_response(200); s.send_header("Content-Length","2"); s.end_headers(); s.wfile.write(b"ok")
    do_POST=do_GET
    def log_message(*a): pass
http.server.ThreadingHTTPServer(("127.0.0.1",int(sys.argv[1])),H).serve_forever()
'''


def start_server(port, logfile):
    return subprocess.Popen(["python3", "-I", "-c", SERVER_CODE, str(port), logfile])

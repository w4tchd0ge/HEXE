#!/usr/bin/env python3
"""One isolated HEXE session inside one terminal (optionally under tmux).

Session(spec) builds the scratch dirs + config, starts the display server,
the terminal and HEXE, and offers key sending, window resize and capture.

spec keys (all optional except terminal):
  terminal   kitty | xterm-sixel | xterm-plain | wezterm | foot
  tmux       none | plain | passthrough
  font       point size (float)
  screen     (w, h) display pixels
  win        (w, h) terminal window pixels (default = screen)
  settings   dict: protocol, image_backend, cell_px, viewport, timeout, html_renderer,
             passthrough_opt; run 2 adds enabled, chromium_on_halfblocks, cache_mb,
             scale, images, binary; run 3 adds kitty_placeholders
  scratch    directory for this session
"""
import json
import os
import sys
import shutil
import subprocess
import tempfile
import itertools
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import ralib as R  # noqa: E402

KEYS_XDO = {  # logical key -> xdotool keysym chord
    "enter": "Return", "esc": "Escape", "tab": "Tab", "down": "Down", "up": "Up",
    "left": "Left", "right": "Right", "pgdn": "Next", "pgup": "Prior", "home": "Home",
    "end": "End", "space": "space", "f6": "F6", "equal": "equal", "minus": "minus",
}
KEYS_BYTES = {  # logical key -> legacy bytes (relay / tmux send-keys -H)
    "enter": b"\r", "esc": b"\x1b", "tab": b"\t", "down": b"\x1b[B", "up": b"\x1b[A",
    "left": b"\x1b[D", "right": b"\x1b[C", "pgdn": b"\x1b[6~", "pgup": b"\x1b[5~",
    "home": b"\x1b[H", "end": b"\x1b[F", "space": b" ", "f6": b"\x1b[17~",
}
_SOCK_SEQ = itertools.count(1)  # run 4: one tmux socket per session (--jobs N gave two cases one name)
_SOCK_LOCK = threading.Lock()

TMUX_KEYS = {"enter": "Enter", "esc": "Escape", "tab": "Tab", "down": "Down", "up": "Up",
             "left": "Left", "right": "Right", "pgdn": "NPage", "pgup": "PPage",
             "home": "Home", "end": "End", "space": "Space", "f6": "F6"}


CSI_TILDE = {"f5": 15, "f6": 17, "f7": 18, "f8": 19, "f9": 20, "f10": 21, "f11": 23, "f12": 24,
             "pgup": 5, "pgdn": 6, "insert": 2, "delete": 3}
CSI_LETTER = {"up": "A", "down": "B", "right": "C", "left": "D", "home": "H", "end": "F"}
PUNCT = {"period": ".", "comma": ",", "semicolon": ";", "question": "?", "slash": "/"}


def legacy_bytes(k):
    """xterm-style legacy encoding of a chord like 'ctrl+f11', 'alt+period', 'shift+tab'."""
    parts = k.lower().split("+")
    mods, base = parts[:-1], parts[-1]
    base = PUNCT.get(base, base)
    m = 1 + ("shift" in mods) + 2 * ("alt" in mods) + 4 * ("ctrl" in mods)
    if base in CSI_TILDE:
        n = CSI_TILDE[base]
        return f"\x1b[{n}~".encode() if m == 1 else f"\x1b[{n};{m}~".encode()
    if base in CSI_LETTER:
        c = CSI_LETTER[base]
        return f"\x1b[{c}".encode() if m == 1 else f"\x1b[1;{m}{c}".encode()
    if base == "tab" and "shift" in mods:
        return b"\x1b[Z"
    b = KEYS_BYTES.get(base, base.encode())
    if "ctrl" in mods and len(base) == 1 and base.isalpha():
        b = bytes([ord(base) & 0x1f])
    if "alt" in mods:
        b = b"\x1b" + b
    return b


def toml_val(v):
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return str(v)
    if isinstance(v, (list, tuple)):
        return "[" + ", ".join(toml_val(x) for x in v) + "]"
    return json.dumps(str(v))


class Session:
    def __init__(self, spec, proxy_port):
        self.spec = spec
        self.term = spec["terminal"]
        self.tmux = spec.get("tmux", "none")
        self.font = spec.get("font", 11)
        self.screen = tuple(spec.get("screen", (1920, 1080)))
        self.win = tuple(spec.get("win", self.screen))
        self.settings = spec.get("settings", {})
        self.scratch = spec["scratch"]
        self.proxy_port = proxy_port
        self.display = None
        self.wid = None
        self.wl = None
        self.rundir = None
        self.fifo = None
        self.sock = None
        self.procs = []
        self.events = []

    # ------------------------------------------------------------ setup
    def write_config(self):
        s = self.settings
        d = {k: os.path.join(self.scratch, k) for k in ("home", "cfg", "data", "log", "xdg")}
        for p in d.values():
            os.makedirs(p, exist_ok=True)
        self.dirs = d
        lines = [
            "[proxy]", f'listen = "127.0.0.1:{self.proxy_port}"',
            "[startup]", 'mode = "temporary"', "walkthrough_seen = true", "terminal_seen = true",
            "[tutorial]", 'mode = "off"',
            "[ui]", 'shell = "lens"',
            "[render]", f'protocol = {toml_val(s.get("protocol", "auto"))}',
            f'image_backend = {toml_val(s.get("image_backend", "builtin"))}',
        ]
        if s.get("cell_px") not in (None, "auto"):
            lines.append(f"cell_px = {toml_val(s['cell_px'])}")
        if s.get("passthrough_opt"):
            lines.append("allow_tmux_passthrough = true")
        # run-2 keys: written only when the case sets them, so run-1 cases keep their config
        for key in ("enabled", "chromium_on_halfblocks", "cache_mb", "kitty_placeholders"):  # run 3: placeholders
            if key in s:
                lines.append(f"{key} = {toml_val(s[key])}")
        if s.get("html_renderer"):
            lines += ["[render.renderer]", f"html = {toml_val(s['html_renderer'])}"]
        lines += ["[render.chromium]", f"viewport = {toml_val(s.get('viewport', 'auto'))}",
                  f"timeout_secs = {toml_val(s.get('timeout', 10))}"]
        for key in ("scale", "images", "binary"):
            if key in s:
                lines.append(f"{key} = {toml_val(s[key])}")
        with open(os.path.join(d["cfg"], "config.toml"), "w") as fh:
            fh.write("\n".join(lines) + "\n")
        self.config_text = "\n".join(lines)

    def inner_cmd(self):
        """Shell command run inside the terminal (or tmux)."""
        d = self.dirs
        env = {
            "HOME": d["home"], "XDG_CONFIG_HOME": os.path.join(d["xdg"], "config"),
            "XDG_DATA_HOME": os.path.join(d["xdg"], "data"),
            "XDG_STATE_HOME": os.path.join(d["xdg"], "state"),
            "XDG_CACHE_HOME": os.path.join(d["xdg"], "cache"),
            "HEXE_KEYCHAIN": "memory", "HEXE_LOG": "hexe=debug,info",
        }
        hexe = (f"{R.q(self.spec.get('hexe_bin') or R.HEXE)} --temp --config-dir {R.q(d['cfg'])} --data-dir {R.q(d['data'])} "
                f"--log-dir {R.q(d['log'])}")
        envs = " ".join(f"{k}={R.q(v)}" for k, v in env.items())
        sizef = R.q(os.path.join(self.scratch, "ttysize.txt"))
        return f"sleep 1.5; stty size > {sizef}; exec env {envs} {hexe}"

    def term_cmd(self):
        """argv of the terminal, running inner (wrapped in tmux / relay)."""
        inner = self.inner_cmd()
        if self.tmux != "none":
            with _SOCK_LOCK:
                self.sock = f"ra{os.getpid()}_{next(_SOCK_SEQ)}_{os.path.basename(self.scratch)[:40]}"
            conf = os.path.join(self.scratch, "tmux.conf")
            with open(conf, "w") as fh:
                fh.write('set -g default-terminal "tmux-256color"\nset -g status off\n'
                         "set -g escape-time 10\nset -g extended-keys on\n")
                if self.tmux == "passthrough":
                    fh.write("set -g allow-passthrough on\n")
            run = (f"tmux -L {self.sock} -f {R.q(conf)} new-session -s ra "
                   f"{R.q('sh -c ' + R.q(inner))}")
        elif self.term == "foot":
            self.fifo = os.path.join(self.scratch, "keys.fifo")
            os.mkfifo(self.fifo)
            run = f"python3 -I {R.q(os.path.join(R.TOOLS, 'ptyrelay.py'))} {R.q(self.fifo)} -- sh -c {R.q(inner)}"
        else:
            run = inner
        f = self.font
        W, H = self.win
        if self.term == "kitty":
            return ["kitty", "--config", "NONE", "-o", f"font_size={f}", "-o", "font_family=DejaVu Sans Mono",
                    "-o", "remember_window_size=no", "-o", f"initial_window_width={W}",
                    "-o", f"initial_window_height={H}", "-o", "window_padding_width=0",
                    "-o", "placement_strategy=top-left", "-o", "confirm_os_window_close=0",
                    "-o", "enable_audio_bell=no", "-o", "linux_display_server=x11",
                    "sh", "-c", run]
        if self.term in ("xterm-sixel", "xterm-plain"):
            argv = ["xterm", "-fa", "DejaVu Sans Mono", "-fs", str(f), "-geometry", "80x24+0+0",
                    "-xrm", "XTerm*metaSendsEscape: true", "-xrm", "XTerm*internalBorder: 0",
                    "-xrm", "XTerm*scrollBar: false", "-xrm", "XTerm*allowWindowOps: true",
                    "-xrm", "XTerm*disallowedWindowOps: ", "-xrm", "XTerm*termName: xterm-256color",
                    "-bg", "black", "-fg", "white"]
            if self.term == "xterm-sixel":
                argv += ["-ti", "vt340", "-xrm", "XTerm*numColorRegisters: 1024",
                         "-xrm", "XTerm*maxGraphicSize: 4096x4096", "-xrm", "XTerm*sixelScrolling: true"]
            return argv + ["-e", "sh", "-c", run]
        if self.term == "wezterm":
            cfg = os.path.join(self.scratch, "wezterm.lua")
            with open(cfg, "w") as fh:
                fh.write("return { font_size = %s, font = require('wezterm').font('DejaVu Sans Mono'),"
                         " window_decorations = 'NONE', enable_tab_bar = false, front_end = 'Software',"
                         " enable_wayland = false, window_padding = {left=0,right=0,top=0,bottom=0},"
                         " initial_cols = 80, initial_rows = 24, check_for_updates = false,"
                         " audible_bell = 'Disabled', adjust_window_size_when_changing_font_size = false }\n" % f)
            return ["wezterm", "--config-file", cfg, "start", "--always-new-process", "--",
                    "sh", "-c", run]
        if self.term == "foot":
            return ["foot", "-o", f"font=DejaVu Sans Mono:size={f}", "-o", "pad=0x0",
                    "-o", "dpi-aware=no", "sh", "-c", run]
        raise ValueError(self.term)

    def start(self):
        self.write_config()
        argv = self.term_cmd()
        self.argv = argv
        W, H = self.screen
        tenv = {"HOME": self.dirs["home"], "XDG_CONFIG_HOME": os.path.join(self.dirs["xdg"], "tcfg"),
                # short path: a Wayland socket path must fit in sun_path (108 bytes)
                "XDG_RUNTIME_DIR": tempfile.mkdtemp(prefix="ra-run-"),
                "LANG": "C.UTF-8", "LC_ALL": "C.UTF-8"}
        if self.spec.get("fake_tmux_env"):
            # run 4: the terminal was launched from inside a tmux pane (inherits TMUX, TMUX_PANE,
            # TERM_PROGRAM=tmux) but runs HEXE directly, without tmux in between
            # The socket path must not exist: run 4's first pass used /tmp/tmux-<uid>/default, and
            # HEXE then asked the real tmux server there (read-only show-options/display-message).
            sockp = os.path.join(self.scratch, "no-tmux-server")
            if self.spec.get("fake_tmux_env") == "dead":
                # run 5: a DEAD socket: the file exists (bound, never listening, closed), so a
                # connect fails with ECONNREFUSED instead of ENOENT. It is our own file.
                import socket as _so
                # short dir: a unix socket path must fit in sun_path (108 bytes)
                self.dead_dir = tempfile.mkdtemp(prefix="ra5-dead-")
                sockp = os.path.join(self.dead_dir, "default")
                _s = _so.socket(_so.AF_UNIX, _so.SOCK_STREAM)
                _s.bind(sockp)
                _s.close()
            tenv.update({"TMUX": sockp + ",4242,0", "TMUX_PANE": "%0",
                         "TERM_PROGRAM": "tmux", "TERM_PROGRAM_VERSION": "3.5a"})
        os.makedirs(tenv["XDG_RUNTIME_DIR"], mode=0o700, exist_ok=True)
        self.tmp_run = tenv["XDG_RUNTIME_DIR"]
        if self.term == "foot":
            self.rundir = tenv["XDG_RUNTIME_DIR"]
            extra = {k: v for k, v in tenv.items() if k != "XDG_RUNTIME_DIR"}
            if self.spec.get("compositor", "sway") == "cage":  # cage: fixed 1280x720 output
                p, self.wl, _ = R.start_cage(argv, extra, W, H, self.rundir)
            else:
                p, self.wl, _ = R.start_sway(argv, extra, W, H, self.rundir,
                                             os.path.join(self.scratch, "sway"))
            self.procs.append(p)
            time.sleep(3)
            return
        xp, self.display = R.start_xvfb(W, H)
        self.procs.append(xp)
        env = R.clean_env(DISPLAY=self.display, **tenv)
        if self.term == "kitty":
            env["LIBGL_ALWAYS_SOFTWARE"] = "1"
        tp = R.spawn(self.term, argv, env, stderr=open(os.path.join(self.scratch, "term.stderr"), "w"))
        self.procs.append(tp)
        self.wid = R.find_window(self.display, timeout=25)
        if not self.wid:
            raise RuntimeError("terminal window did not appear")
        time.sleep(0.5)
        self.resize_window(*self.win)
        time.sleep(2.5)

    def resize_window(self, w, h):
        if self.term == "foot" and self.spec.get("compositor", "sway") == "sway":
            R.swaymsg(self.rundir, "output", "HEADLESS-1", "mode", f"{w}x{h}")
            self.events.append(f"{time.strftime('%H:%M:%S')} output resize {w}x{h}")
            return
        if self.display and self.wid:
            R.xdo(self.display, "windowmove", self.wid, "0", "0")
            R.xdo(self.display, "windowsize", self.wid, str(w), str(h))
            R.xdo(self.display, "windowfocus", "--sync", self.wid)
            self.events.append(f"{time.strftime('%H:%M:%S')} window resize {w}x{h}")

    # ------------------------------------------------------------ input
    def key(self, k, n=1, delay=0.08):
        """k: logical key ('enter'), a chord 'alt+r' / 'ctrl+shift+e', or text 'type:abc'."""
        for _ in range(n):
            self._key(k)
            time.sleep(delay)
        self.events.append(f"{time.strftime('%H:%M:%S')} key {k} x{n}")

    def _key(self, k):
        if k.startswith("type:"):
            text = k[5:]
            if self.tmux != "none":
                subprocess.run(["tmux", "-L", self.sock, "send-keys", "-t", "ra", "-l", text],
                               env=R.clean_env(), check=False)
            elif self.fifo:
                self._fifo(text.encode())
            else:
                R.xdo(self.display, "type", "--delay", "30", text)
            return
        if self.tmux != "none":
            parts = k.split("+")
            mods, base = parts[:-1], parts[-1]
            name = TMUX_KEYS.get(base, PUNCT.get(base, base))
            if base.startswith("f") and base[1:].isdigit():
                name = base.upper()
            pre = "".join({"ctrl": "C-", "alt": "M-", "shift": "S-"}[m] for m in mods)
            subprocess.run(["tmux", "-L", self.sock, "send-keys", "-t", "ra", pre + name],
                           env=R.clean_env(), check=False)
            return
        if self.fifo:
            self._fifo(legacy_bytes(k))
            return
        parts = k.split("+")
        sym = KEYS_XDO.get(parts[-1], parts[-1])
        if sym.startswith("f") and sym[1:].isdigit():
            sym = sym.upper()
        R.xdo(self.display, "key", "--window", self.wid, "+".join(parts[:-1] + [sym]))

    def _fifo(self, b):
        fd = os.open(self.fifo, os.O_WRONLY | os.O_NONBLOCK)
        os.write(fd, b)
        os.close(fd)

    def click(self, x, y, button=1):
        if self.display:
            R.xdo(self.display, "mousemove", "--window", self.wid, str(x), str(y))
            R.xdo(self.display, "click", str(button))
            self.events.append(f"{time.strftime('%H:%M:%S')} click {x},{y}")

    def drag(self, x0, y0, x1, y1):
        if self.display:
            R.xdo(self.display, "mousemove", "--window", self.wid, str(x0), str(y0))
            R.xdo(self.display, "mousedown", "1")
            for i in range(1, 9):
                R.xdo(self.display, "mousemove", "--window", self.wid,
                      str(int(x0 + (x1 - x0) * i / 8)), str(int(y0 + (y1 - y0) * i / 8)))
                time.sleep(0.05)
            R.xdo(self.display, "mouseup", "1")
            self.events.append(f"{time.strftime('%H:%M:%S')} drag {x0},{y0}->{x1},{y1}")

    # ------------------------------------------------------------ capture
    def shot(self, path):
        if self.term == "foot":
            return R.grim(self.rundir, self.wl, path)
        # root capture: the terminal window sits at 0,0 and fills the screen
        R.xshot(self.display, path)
        return path

    def tty_size(self):
        try:
            with open(os.path.join(self.scratch, "ttysize.txt")) as fh:
                r, c = fh.read().split()
                return int(c), int(r)
        except (OSError, ValueError):
            return None

    def hexe_log(self):
        out = []
        for root, _, files in os.walk(self.dirs["log"]):
            for f in files:
                try:
                    with open(os.path.join(root, f), errors="replace") as fh:
                        out.append(fh.read())
                except OSError:
                    pass
        return "\n".join(out)

    def stop(self):
        if self.sock:
            subprocess.run(["tmux", "-L", self.sock, "kill-server"], env=R.clean_env(),
                           capture_output=True)
        for p in reversed(self.procs):
            R.stop(p)
        if self.rundir or getattr(self, "tmp_run", None):
            shutil.rmtree(self.rundir or self.tmp_run, ignore_errors=True)
        self.procs.clear()
        if getattr(self, "dead_dir", None):
            shutil.rmtree(self.dead_dir, ignore_errors=True)
        for name, p in list(R.PROCS):
            if p.poll() is not None:
                R.PROCS.remove((name, p))

#!/usr/bin/env python3
"""Renderer-audit primitives: displays, terminals, HEXE isolation, keys, capture.

Every process is started with an explicit DISPLAY / WAYLAND_DISPLAY (never the
inherited one) and recorded in PROCS so it can be stopped by PID.
"""
import os
import shlex
import shutil
import signal
import socket
import subprocess
import threading
import time

XLOCK = threading.Lock()

TOOLS = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(TOOLS, "..", "..", ".."))
HEXE = os.environ.get("RA_HEXE") or os.path.join(REPO, "target", "debug", "hexe")
PAGES = os.path.join(TOOLS, "pages")
PROCS = []  # (name, Popen)


def log(*a):
    print("[ra]", *a, flush=True)


def clean_env(**extra):
    """An environment without the inherited DISPLAY / WAYLAND_DISPLAY."""
    env = {k: v for k, v in os.environ.items()
           if k not in ("DISPLAY", "WAYLAND_DISPLAY", "TMUX", "TMUX_PANE", "TERM_PROGRAM",
                        "TERM_PROGRAM_VERSION", "KITTY_WINDOW_ID", "WEZTERM_PANE",
                        "LC_TERMINAL", "LC_TERMINAL_VERSION", "VTE_VERSION", "COLORTERM",
                        "XTERM_VERSION", "KONSOLE_VERSION", "WT_SESSION")}
    env.update({k: str(v) for k, v in extra.items()})
    return env


def spawn(name, argv, env, **kw):
    p = subprocess.Popen(argv, env=env, stdin=subprocess.DEVNULL,
                         stdout=kw.pop("stdout", subprocess.DEVNULL),
                         stderr=kw.pop("stderr", subprocess.DEVNULL),
                         start_new_session=True, **kw)
    PROCS.append((name, p))
    return p


def stop(p, sig=signal.SIGTERM, wait=3.0):
    if p.poll() is not None:
        return
    try:
        os.killpg(p.pid, sig)  # own session started by spawn(): pgid == pid
    except ProcessLookupError:
        return
    try:
        p.wait(wait)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        p.wait(2)


def stop_all():
    while PROCS:
        name, p = PROCS.pop()
        stop(p)


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def free_display(lo=90, hi=140):
    for n in range(lo, hi):
        if not os.path.exists(f"/tmp/.X11-unix/X{n}") and not os.path.exists(f"/tmp/.X{n}-lock"):
            return n
    raise RuntimeError("no free X display")


# ---------------------------------------------------------------- page server
def start_server(serve_dir=None):
    """Serve a copy of pages/ plus imageabs.html (the image page with an absolute URL)."""
    port = free_port()
    d = serve_dir or PAGES
    if serve_dir:
        shutil.rmtree(d, ignore_errors=True)
        shutil.copytree(PAGES, d)
        with open(os.path.join(d, "image.html")) as fh:
            html = fh.read()
        with open(os.path.join(d, "imageabs.html"), "w") as fh:
            fh.write(html.replace('src="/photo.png"', f'src="http://127.0.0.1:{port}/photo.png"')
                     .replace("<h2>Photo page</h2>", "<h2>Photo page (absolute URL)</h2>"))
    p = spawn("http.server", ["python3", "-I", "-m", "http.server", "--bind", "127.0.0.1",
                              str(port), "--directory", d], clean_env())
    for _ in range(50):
        try:
            socket.create_connection(("127.0.0.1", port), 0.2).close()
            return p, port
        except OSError:
            time.sleep(0.1)
    raise RuntimeError("page server did not start")


# ---------------------------------------------------------------- X server
def start_xvfb(w, h):
    with XLOCK:
        return _start_xvfb(w, h)


def _start_xvfb(w, h):
    n = free_display()
    p = spawn("Xvfb", ["Xvfb", f":{n}", "-screen", "0", f"{w}x{h}x24", "-nolisten", "tcp",
                       "-dpi", "96"], clean_env())
    for _ in range(100):
        if os.path.exists(f"/tmp/.X11-unix/X{n}"):
            time.sleep(0.2)
            return p, f":{n}"
        time.sleep(0.05)
    raise RuntimeError("Xvfb did not start")


def xdo(display, *args, check=False):
    r = subprocess.run(["xdotool", *args], env=clean_env(DISPLAY=display),
                       capture_output=True, text=True)
    if check and r.returncode:
        raise RuntimeError(f"xdotool {args}: {r.stderr}")
    return r.stdout.strip()


def find_window(display, pid=None, name=None, timeout=20):
    t0 = time.time()
    while time.time() - t0 < timeout:
        args = ["search", "--onlyvisible"]
        if pid:
            args += ["--pid", str(pid)]
        if name:
            args += ["--name", name]
        out = xdo(display, *args)
        if out:
            return out.split()[-1]
        out = xdo(display, "search", "--onlyvisible", "--name", ".")
        if out and not pid and not name:
            return out.split()[-1]
        time.sleep(0.3)
    # fallback: any visible window
    out = xdo(display, "search", "--onlyvisible", "--name", ".")
    return out.split()[-1] if out else None


def xwd_image(display, wid=None):
    """Run 4: root (or window) capture straight into a PIL image (no ImageMagick round trip).

    Parses xwd's ZPixmap output for 24/32 bpp TrueColor (what Xvfb -screen ...x24 gives);
    returns None for anything else so the caller can fall back to convert.
    """
    import struct
    from PIL import Image
    target = ["-id", wid] if wid else ["-root"]
    out = subprocess.run(["xwd", "-silent", *target], env=clean_env(DISPLAY=display),
                         capture_output=True).stdout
    if len(out) < 100:
        return None, out
    f = struct.unpack(">25I", out[:100])
    hsize, fmt, depth, w, h = f[0], f[2], f[3], f[4], f[5]
    byte_order, bpp, bpl, ncolors = f[7], f[11], f[12], f[19]
    if fmt != 2 or bpp != 32 or depth not in (24, 32):
        return None, out
    off = hsize + ncolors * 12
    raw = "BGRX" if byte_order == 0 else "XRGB"
    return Image.frombuffer("RGB", (w, h), out[off:off + bpl * h], "raw", raw, bpl, 1), out


def xshot(display, path, wid=None):
    """Screenshot of the root (or one window) to PNG."""
    im, out = xwd_image(display, wid)
    if im is not None:
        im.save(path, compress_level=1)
        return path
    subprocess.run(["convert", "xwd:-", path], input=out, check=True)
    return path


# ---------------------------------------------------------------- Wayland (cage)
def start_cage(cmd, env_extra, w, h, rundir):
    os.makedirs(rundir, mode=0o700, exist_ok=True)
    env = clean_env(XDG_RUNTIME_DIR=rundir, WLR_BACKENDS="headless", WLR_RENDERER="pixman",
                    WLR_LIBINPUT_NO_DEVICES="1", WLR_HEADLESS_OUTPUTS="1", **env_extra)
    before = set(os.listdir(rundir))
    p = spawn("cage", ["cage", "--", *cmd], env)
    for _ in range(100):
        new = [f for f in os.listdir(rundir) if f.startswith("wayland-") and not f.endswith(".lock")
               and f not in before]
        if new:
            return p, new[0], env
        time.sleep(0.1)
    raise RuntimeError("cage did not start")


def start_sway(cmd, env_extra, w, h, rundir, confdir):
    """foot (or any client) alone in a headless sway; output size w x h, resizable."""
    os.makedirs(rundir, mode=0o700, exist_ok=True)
    os.makedirs(confdir, exist_ok=True)
    conf = os.path.join(confdir, "sway.conf")
    with open(conf, "w") as fh:
        fh.write(f"output HEADLESS-1 mode {w}x{h} position 0 0 scale 1\n"
                 "default_border none\ndefault_floating_border none\nfocus_follows_mouse no\n"
                 "xwayland disable\nseat * hide_cursor 100\n"
                 f"exec {' '.join(q(c) for c in cmd)}\n")
    env = clean_env(XDG_RUNTIME_DIR=rundir, WLR_BACKENDS="headless", WLR_RENDERER="pixman",
                    WLR_LIBINPUT_NO_DEVICES="1", **env_extra)
    before = set(os.listdir(rundir))
    p = spawn("sway", ["sway", "--unsupported-gpu", "-c", conf], env)
    for _ in range(100):
        new = [f for f in os.listdir(rundir) if f.startswith("wayland-") and not f.endswith(".lock")
               and f not in before]
        if new:
            return p, new[0], env
        time.sleep(0.1)
    raise RuntimeError("sway did not start")


def swaymsg(rundir, *args):
    socks = [f for f in os.listdir(rundir) if f.startswith("sway-ipc")]
    env = clean_env(XDG_RUNTIME_DIR=rundir)
    if socks:
        env["SWAYSOCK"] = os.path.join(rundir, socks[0])
    return subprocess.run(["swaymsg", *args], env=env, capture_output=True, text=True)


def grim(rundir, wl, path):
    subprocess.run(["grim", path], env=clean_env(XDG_RUNTIME_DIR=rundir, WAYLAND_DISPLAY=wl),
                   check=True, capture_output=True)
    return path


def tool_versions():
    out = {}
    for name, argv in [("chromium", ["chromium", "--version"]), ("kitty", ["kitty", "--version"]),
                       ("xterm", ["xterm", "-version"]), ("foot", ["foot", "--version"]),
                       ("wezterm", ["wezterm", "--version"]), ("tmux", ["tmux", "-V"]),
                       ("cage", ["cage", "-v"]), ("Xvfb", ["Xvfb", "-version"])]:
        try:
            r = subprocess.run(argv, capture_output=True, text=True, timeout=10, env=clean_env())
            out[name] = (r.stdout + r.stderr).strip().splitlines()[0] if (r.stdout + r.stderr).strip() else "?"
        except Exception as e:  # noqa: BLE001
            out[name] = f"missing ({e})"
    return out


def which_all(names):
    return {n: shutil.which(n) for n in names}


def q(s):
    return shlex.quote(str(s))

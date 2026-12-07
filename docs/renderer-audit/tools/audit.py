#!/usr/bin/env python3
"""Run renderer-audit cases: capture HEXE's Chromium render on real terminals.

usage:
  audit.py run RUN_DIR MATRIX.json [--jobs N] [--only ID[,ID...]] [--scratch DIR]
  audit.py list MATRIX.json

Per case it writes into RUN_DIR:
  <id>__terminal.png    the real window at the end of the case (> 1920 px wide: 50 % copy)
  <id>__pane.png        1:1 crop of the render pane (located by the page's aspect marker)
  <id>__truth-dpr1.png  Chromium headless, same CSS viewport, DPR 1
  <id>__truth-dpr2.png  same at DPR 2
  <id>__notes.txt       setup, keys, timings, metrics
  <id>__<step>.png      intermediate shots (before / overlay / scrolled / resized)
and RUN_DIR/results.json (all cases).
"""
import concurrent.futures as cf
import json
import os
import shutil
import subprocess
import sys
import threading
import time
import traceback

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import analyze as A  # noqa: E402
import ralib as R  # noqa: E402
from hexe_session import Session  # noqa: E402
from PIL import Image  # noqa: E402

LOCK = threading.Lock()
TERM_VERSIONS = {}


def curl(proxy_port, url):
    r = subprocess.run(["curl", "-s", "-o", "/dev/null", "-w", "%{http_code}", "--max-time", "10",
                        "-x", f"http://127.0.0.1:{proxy_port}", url],
                       capture_output=True, text=True, env=R.clean_env())
    return r.stdout.strip()


def save_shot(src, dst):
    im = Image.open(src).convert("RGB")
    if im.size[0] > 1920:
        im = im.resize((im.size[0] // 2, im.size[1] // 2), Image.LANCZOS)
    im.save(dst, optimize=True)


def pane_sig(path, geo):
    im = Image.open(path).convert("RGB")
    if geo:
        l, t, r, b = geo["pane"]
        im = im.crop((l, t, r + 1, b + 1))
    return im.resize((64, 64)).tobytes()


def wait_stable(s, scratch, name, timeout, need_marker=True, min_wait=1.5):
    """Shoot every ~0.8 s until the picture (pane) is unchanged twice. Returns (path, geo, t)."""
    t0 = time.time()
    time.sleep(min_wait)
    prev = None
    first_marker = None
    path = os.path.join(scratch, f"{name}.png")
    geo = None
    while True:
        s.shot(path)
        geo = A.geometry(Image.open(path), cell=s.cell or (9, 18))
        if geo and first_marker is None:
            first_marker = round(time.time() - t0, 1)
        sig = pane_sig(path, geo) if geo else Image.open(path).convert("RGB").resize((96, 54)).tobytes()
        if prev is not None and sig == prev and (geo or not need_marker):
            break
        prev = sig
        if time.time() - t0 > timeout:
            break
        time.sleep(0.8)
    return path, geo, round(time.time() - t0, 1), first_marker


def snap(s, scratch, run_dir, cid, name):
    """One immediate (unsettled) shot, saved as <cid>__<name>.png."""
    p = os.path.join(scratch, f"{name}.png")
    s.shot(p)
    save_shot(p, os.path.join(run_dir, f"{cid}__{name}.png"))
    return p


def cell_size(s, shot=None):
    ts = s.tty_size()
    if not ts:
        return None
    cols, rows = ts
    W, H = s.win
    if shot:
        W, H = Image.open(shot).size
    return (W // cols, H // rows) if cols and rows else None


def tmux_text(s):
    if not s.sock:
        return ""
    r = subprocess.run(["tmux", "-L", s.sock, "capture-pane", "-p", "-t", "ra"],
                       capture_output=True, text=True, env=R.clean_env())
    return r.stdout


# ---------------------------------------------------------------- run 4: fast timed polling
def grab(s):
    """One capture as a PIL image (in memory on X; via grim on foot)."""
    if s.display:
        im, _ = R.xwd_image(s.display)
        if im is not None:
            return im
    p = os.path.join(s.scratch, "grab.png")
    s.shot(p)
    return Image.open(p).convert("RGB")


def box_sig(im, box):
    l, t, r, b = box
    return im.crop((l, t, r + 1, b + 1)).resize((96, 96)).tobytes()


def poll_settle(s, box, t0, pre_sig, timeout=15.0, stable_n=3):
    """Poll ~every 0.1 s after an input at t0. Returns dict with first-change and settle times,
    the number of distinct intermediate frames, and the first changed + settled images."""
    first = None
    first_im = None
    last = None
    same = 0
    frames = set()
    im = None
    while time.time() - t0 < timeout:
        im = grab(s)
        t = time.time() - t0
        sig = box_sig(im, box)
        if first is None and sig != pre_sig:
            first, first_im = round(t, 2), im
        if first is not None:
            frames.add(sig)
        if sig == last:
            same += 1
            if same >= stable_n - 1 and (first is not None or t > 2.0):
                return {"first_change_s": first, "settled_s": round(t, 2), "distinct_frames": len(frames),
                        "changed": first is not None}, first_im, im
        else:
            same = 0
        last = sig
        time.sleep(0.07)
    return {"first_change_s": first, "settled_s": None, "distinct_frames": len(frames),
            "changed": first is not None, "timeout": True}, first_im, im


def wheel(s, box, button, n):
    """Mouse wheel over the pane centre: xdotool on X, SGR mouse bytes through the foot relay."""
    l, t, r, b = box
    x, y = (l + r) // 2, (t + b) // 2
    if s.display:
        R.xdo(s.display, "mousemove", "--window", s.wid, str(x), str(y))
        for _ in range(n):
            R.xdo(s.display, "click", str(button))
            time.sleep(0.03)
    elif s.fifo:
        cw, ch = s.cell or (9, 18)
        code = 65 if button == 5 else 64
        for _ in range(n):
            s._fifo(f"\x1b[<{code};{x // cw + 1};{y // ch + 1}M".encode())
            time.sleep(0.03)
    s.events.append(f"{time.strftime('%H:%M:%S')} wheel button {button} x{n} at {x},{y}")


def hwheel(s, box, kind, n):
    """Run 6: horizontal pan by mouse over the pane centre. kind: 'right' / 'left' (horizontal
    wheel, X buttons 7 / 6, SGR 67 / 66) or 'shift-down' / 'shift-up' (Shift + vertical wheel,
    SGR 69 / 68). Under tmux the mouse is not forwarded (no `mouse on`), so tmux cases pan by keys."""
    l, t, r, b = box
    x, y = (l + r) // 2, (t + b) // 2
    btn = {"right": 7, "left": 6, "shift-down": 5, "shift-up": 4}[kind]
    shift = kind.startswith("shift")
    if s.display:
        R.xdo(s.display, "mousemove", "--window", s.wid, str(x), str(y))
        if shift:
            R.xdo(s.display, "keydown", "--window", s.wid, "shift")
        for _ in range(n):
            R.xdo(s.display, "click", str(btn))
            time.sleep(0.03)
        if shift:
            R.xdo(s.display, "keyup", "--window", s.wid, "shift")
    elif s.fifo:
        cw, ch = s.cell or (9, 18)
        code = {"right": 67, "left": 66, "shift-down": 69, "shift-up": 68}[kind]
        for _ in range(n):
            s._fifo(f"\x1b[<{code};{x // cw + 1};{y // ch + 1}M".encode())
            time.sleep(0.03)
    s.events.append(f"{time.strftime('%H:%M:%S')} hwheel {kind} x{n} at {x},{y}")


def timed_steps(s, run_dir, cid, box, steps):
    """Run 6: run each (name, action) step, poll until settled, save first + settled frames.
    action: ('key', chord, n) or ('hwheel', kind, n) or ('wheel', button, n)."""
    timings = {}
    cur = box_sig(grab(s), box)
    for i, (name, act) in enumerate(steps):
        t0 = time.time()
        if act[0] == "key":
            s.key(act[1], act[2], delay=0.05)
        elif act[0] == "hwheel":
            hwheel(s, box, act[1], act[2])
        else:
            wheel(s, box, act[1], act[2])
        sent = round(time.time() - t0, 2)
        r_, fim, sim = poll_settle(s, box, t0, cur)
        r_["input_sent_s"] = sent
        timings[name] = r_
        save_im(fim, os.path.join(run_dir, f"{cid}__p{i}-{name}-first.png"))
        save_im(sim, os.path.join(run_dir, f"{cid}__p{i}-{name}.png"))
        if sim is not None:
            cur = box_sig(sim, box)
        time.sleep(0.4)
    return timings


PAN_STEPS = [("right", ("key", "right", 1)), ("right5", ("key", "right", 5)),
             ("end", ("key", "shift+right", 1)), ("left", ("key", "left", 1)),
             ("start", ("key", "shift+left", 1)),
             ("wheel-right", ("hwheel", "right", 5)), ("wheel-left", ("hwheel", "left", 5)),
             ("shiftwheel-down", ("hwheel", "shift-down", 3)), ("shiftwheel-up", ("hwheel", "shift-up", 3)),
             ("start2", ("key", "shift+left", 1))]
PAN_STEPS_TMUX = [s_ for s_ in PAN_STEPS if s_[1][0] == "key"]
PAN_SCROLL_STEPS = [("end-v", ("key", "end", 1)), ("end-h", ("key", "shift+right", 1)),
                    ("pgup", ("key", "pgup", 1)), ("left", ("key", "left", 2)),
                    ("home", ("key", "home", 1)), ("start", ("key", "shift+left", 1))]
WIDE_PX = {"wide3k": 3000, "wide20k": 20000, "widelong": 3000, "wide": 2400}


def save_im(im, dst):
    if im is None:
        return
    if im.size[0] > 1920:
        im = im.resize((im.size[0] // 2, im.size[1] // 2), Image.LANCZOS)
    im.save(dst, optimize=True)


# ---------------------------------------------------------------- run 5 helpers
def zoom(s, direction, n=3):
    """Change the terminal's cell size while HEXE runs (sent to the terminal, never to tmux).
    kitty ctrl+shift+=/-, WezTerm ctrl+=/-, xterm shift+KP_Add/KP_Subtract (xterm then grows its
    window to keep cols x rows, so it is put back to the case's window size, as a tiling WM
    would), foot: the sway output scale 2 / 1 (foot dpi-aware=no scales its font with it)."""
    up = direction > 0
    if s.term == "foot":
        R.swaymsg(s.rundir, "output", "HEADLESS-1", "scale", "2" if up else "1")
        s.events.append(f"{time.strftime('%H:%M:%S')} sway output scale {'2' if up else '1'}")
        return "sway output scale " + ("2" if up else "1")
    if s.term == "kitty":
        chord = "ctrl+shift+equal" if up else "ctrl+shift+minus"
    elif s.term == "wezterm":
        chord = "ctrl+equal" if up else "ctrl+minus"
    else:
        chord = "shift+KP_Add" if up else "shift+KP_Subtract"
    for _ in range(n):
        R.xdo(s.display, "key", "--window", s.wid, chord)
        time.sleep(0.3)
    s.events.append(f"{time.strftime('%H:%M:%S')} zoom {chord} x{n}")
    if s.term.startswith("xterm"):
        time.sleep(0.3)
        s.resize_window(*s.win)
    return f"{chord} x{n}"


def timed(s, scratch, run_dir, cid, t0, labels=(("t0.1s", 0.1), ("t0.3s", 0.3), ("t1s", 1.0))):
    """Shots at fixed times after t0; returns the real shot times."""
    taken = {}
    for label, at in labels:
        d = at - (time.time() - t0)
        if d > 0:
            time.sleep(d)
        taken[label] = round(time.time() - t0, 2)
        snap(s, scratch, run_dir, cid, label)
    return taken


def run_case(case, run_dir, server_port, scratch_root):
    cid = case["id"]
    scratch = os.path.join(scratch_root, cid)
    shutil.rmtree(scratch, ignore_errors=True)
    os.makedirs(scratch)
    pport = R.free_port()
    spec = dict(case)
    spec["scratch"] = scratch
    s = Session(spec, pport)
    s.cell = None
    notes = {"id": cid, "case": case, "events": [], "shots": {}}
    res = {"id": cid, "ok": False}
    t_start = time.time()
    try:
        s.start()
        s.cell = cell_size(s)
        notes["tty_size"] = s.tty_size()
        notes["cell_px_real_est"] = s.cell
        page = case["content"]
        base = f"http://127.0.0.1:{server_port}/"
        nrows = 1
        if page in ("image", "imageabs"):
            notes["curl_photo"] = curl(pport, base + "photo.png")
            nrows = 2
            time.sleep(0.3)
        notes["curl_page"] = curl(pport, base + f"{page}.html")
        time.sleep(1.0)
        s.key("down", nrows)
        s.key("enter")
        time.sleep(0.8)
        layout = case.get("layout", "default")
        if layout in ("scroll_pending", "pan_pending"):
            s.key("tab")  # focus the Response pane first, so PgDn scrolls the picture
            time.sleep(0.5)
        s.key(case.get("toggle_key", "alt+r"))
        t_toggle = time.time()
        timeout = float(case.get("settings", {}).get("timeout", 10)) + 20
        pend = {}
        if layout == "tabswitch_pending":
            # run 5: switch away while the render is still pending, come back after it finished
            time.sleep(0.2)
            s.key("alt+period")
            time.sleep(4.0)
            snap(s, scratch, run_dir, cid, "away")
            t0 = time.time()
            s.key("alt+comma")
            pend["shots"] = timed(s, scratch, run_dir, cid, t0,
                                  (("back-0.1s", 0.1), ("back-0.3s", 0.3), ("back-1s", 1.0)))
        elif layout == "scroll_pending":
            time.sleep(0.3)
            s.key("pgdn", 2, delay=0.15)  # scroll before the first picture arrived
            t0 = time.time()
            pend["shots"] = timed(s, scratch, run_dir, cid, t0,
                                  (("t0.3s", 0.3), ("t1s", 1.0), ("t3s", 3.0)))
        elif layout == "pan_pending":
            # run 6: pan keys pressed before the first picture arrived
            time.sleep(0.3)
            s.key("right", 3, delay=0.15)
            t0 = time.time()
            pend["shots"] = timed(s, scratch, run_dir, cid, t0,
                                  (("t0.3s", 0.3), ("t1s", 1.0), ("t3s", 3.0)))
        path, geo, waited, first = wait_stable(s, scratch, "base", timeout,
                                               need_marker=layout not in ("scroll_pending", "pan_pending"))
        notes["render_wait_s"] = waited
        notes["first_marker_s"] = first
        shutil.copy(path, os.path.join(scratch, "final.png"))
        base_geo = geo
        final = path
        extra = dict(pend)
        if layout in ("pane_small", "pane_large", "scroll", "overlay"):
            s.key("tab")  # focus the Response pane (focus.next)
            time.sleep(0.6)
        if layout == "pane_small":
            s.key("ctrl+f11", 4, delay=0.4)
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
        elif layout == "pane_large":
            s.key("shift+f11", 4, delay=0.4)
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
        elif layout == "resize_live":
            save_shot(path, os.path.join(run_dir, f"{cid}__before.png"))
            if s.display or (s.term == "foot" and case.get("compositor", "sway") == "sway"):
                W, H = s.win
                s.resize_window(int(W * 0.72), int(H * 0.8))
                notes["resized_to"] = [int(W * 0.72), int(H * 0.8)]
            else:
                s.key("tab")
                s.key("ctrl+f11", 3, delay=0.2)  # no window manager in cage: shrink the pane live
                notes["resized_to"] = "pane shrink x3 (cage window cannot resize)"
            # catch the transition, then the settled state
            time.sleep(0.4)
            s.shot(os.path.join(scratch, "mid.png"))
            save_shot(os.path.join(scratch, "mid.png"), os.path.join(run_dir, f"{cid}__during.png"))
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
        elif layout == "tabswitch":
            save_shot(path, os.path.join(run_dir, f"{cid}__before.png"))
            s.key("alt+period")
            time.sleep(1.5)
            s.shot(os.path.join(scratch, "away.png"))
            save_shot(os.path.join(scratch, "away.png"), os.path.join(run_dir, f"{cid}__away.png"))
            s.key("alt+comma")
            time.sleep(0.3)
            s.shot(os.path.join(scratch, "back0.png"))
            save_shot(os.path.join(scratch, "back0.png"), os.path.join(run_dir, f"{cid}__back-0.3s.png"))
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
            extra["identical_after_return"] = pane_sig(final, base_geo) == pane_sig(path, base_geo)
        # ---- run-2 layouts: resize while shown and tab-switch variants
        elif layout == "resize_grow":
            save_shot(path, os.path.join(run_dir, f"{cid}__before.png"))
            gw, gh = case["grow_to"]
            s.resize_window(gw, gh)
            notes["resized_to"] = [gw, gh]
            time.sleep(0.4)
            snap(s, scratch, run_dir, cid, "during")
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
        # ---- run-3 layouts: shrink / grow while shown, shots at ~0.1 / 0.3 / 1 s after the resize
        elif layout in ("shrink_timed", "grow_timed"):
            save_shot(path, os.path.join(run_dir, f"{cid}__before.png"))
            if layout == "grow_timed":
                tw, th = case["grow_to"]
            else:
                W, H = s.win
                tw, th = int(W * 0.7), int(H * 0.7)
            t0 = time.time()
            s.resize_window(tw, th)
            notes["resized_to"] = [tw, th]
            taken = {}
            for label, at in (("t0.1s", 0.1), ("t0.3s", 0.3), ("t1s", 1.0)):
                d = at - (time.time() - t0)
                if d > 0:
                    time.sleep(d)
                taken[label] = round(time.time() - t0, 2)
                p_ = os.path.join(scratch, f"{label}.png")
                s.shot(p_)
                taken[label + "_done"] = round(time.time() - t0, 2)
                shutil.copy(p_, os.path.join(scratch, f"{label}.keep.png"))
            for label in ("t0.1s", "t0.3s", "t1s"):
                save_shot(os.path.join(scratch, f"{label}.keep.png"), os.path.join(run_dir, f"{cid}__{label}.png"))
            extra["shot_times_s"] = taken
            # run 4: fast polling of the whole screen after the 1 s shot: when does it stop changing?
            im1 = Image.open(os.path.join(scratch, "t1s.keep.png")).convert("RGB")
            W1, H1 = im1.size  # the response pane side; skips the header clock and the status bar
            full = (int(W1 * 0.45), int(H1 * 0.05), W1 - 1, int(H1 * 0.93))
            r_, _, _ = poll_settle(s, full, t0, box_sig(im1, full), timeout=20, stable_n=4)
            extra["settle_poll"] = r_  # times from the resize; first_change_s = first change after the 1 s shot
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
        elif layout == "resize_burst":
            save_shot(path, os.path.join(run_dir, f"{cid}__before.png"))
            W, H = s.win
            seq = [(0.6, 0.75), (0.9, 0.9), (0.7, 0.6), (1.0, 1.0)]
            for fx, fy in seq:
                s.resize_window(int(W * fx), int(H * fy))
                time.sleep(0.25)
            notes["resized_to"] = [[int(W * fx), int(H * fy)] for fx, fy in seq]
            time.sleep(0.15)
            snap(s, scratch, run_dir, cid, "during")
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
            extra["identical_after_return"] = pane_sig(final, base_geo) == pane_sig(path, base_geo)
        elif layout == "pane_live":
            save_shot(path, os.path.join(run_dir, f"{cid}__before.png"))
            s.key("tab")
            time.sleep(0.4)
            s.key("ctrl+f11", 3, delay=0.12)
            time.sleep(0.2)
            snap(s, scratch, run_dir, cid, "during")
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
        elif layout == "tabswitch_scrolled":
            s.key("tab")
            time.sleep(0.5)
            s.key("pgdn", 3, delay=0.3)
            sc, sgeo, _, _ = wait_stable(s, scratch, "scrolled", 15, need_marker=False)
            save_shot(sc, os.path.join(run_dir, f"{cid}__scrolled.png"))
            s.key("alt+period")
            time.sleep(1.5)
            snap(s, scratch, run_dir, cid, "away")
            s.key("alt+comma")
            time.sleep(0.3)
            snap(s, scratch, run_dir, cid, "back-0.3s")
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25, need_marker=False)
            # the marker scrolled away: compare whole screens instead of panes
            extra["identical_after_return"] = pane_sig(final, None) == pane_sig(sc, None)
            geo = geo or None
        elif layout == "tabswitch_resize":
            save_shot(path, os.path.join(run_dir, f"{cid}__before.png"))
            s.key("alt+period")
            time.sleep(1.0)
            W, H = s.win
            s.resize_window(int(W * 0.75), int(H * 0.8))
            notes["resized_to"] = [int(W * 0.75), int(H * 0.8)]
            time.sleep(1.0)
            snap(s, scratch, run_dir, cid, "away")
            s.key("alt+comma")
            time.sleep(0.3)
            snap(s, scratch, run_dir, cid, "back-0.3s")
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
        elif layout == "tabswitch_rapid":
            save_shot(path, os.path.join(run_dir, f"{cid}__before.png"))
            for _ in range(4):
                s.key("alt+period")
                time.sleep(0.15)
                s.key("alt+comma")
                time.sleep(0.15)
            time.sleep(0.15)
            snap(s, scratch, run_dir, cid, "back-0.3s")
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
            extra["identical_after_return"] = pane_sig(final, base_geo) == pane_sig(path, base_geo)
        elif layout == "font_zoom" and s.term in ("kitty", "wezterm"):
            save_shot(path, os.path.join(run_dir, f"{cid}__before.png"))
            zkey = "ctrl+shift+equal" if s.term == "kitty" else "ctrl+equal"
            s.key(zkey, 3, delay=0.3)
            notes["font_zoom_key"] = zkey
            time.sleep(0.4)
            snap(s, scratch, run_dir, cid, "during")
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
        # ---- run 5 layouts
        elif layout == "font_zoom_inout" or (layout == "font_zoom" and s.term not in ("kitty", "wezterm")):
            # (kitty + WezTerm font_zoom keep their run-2 path above; other terminals and in/out use zoom())
            save_shot(path, os.path.join(run_dir, f"{cid}__before.png"))
            t0 = time.time()
            notes["font_zoom_key"] = zoom(s, +1)
            extra["shot_times_s"] = timed(s, scratch, run_dir, cid, t0,
                                          (("during", 0.4), ("zoom-t1s", 1.0), ("zoom-t3s", 3.0)))
            zp, zgeo, _, _ = wait_stable(s, scratch, "zoomed", 25)
            save_shot(zp, os.path.join(run_dir, f"{cid}__zoomed.png"))
            extra["zoomed_geometry"] = zgeo
            extra["tty_after_zoom"] = s.tty_size()
            if layout == "font_zoom_inout":
                t0 = time.time()
                zoom(s, -1)
                extra["shot_times_out_s"] = timed(s, scratch, run_dir, cid, t0,
                                                  (("out-0.4s", 0.4), ("out-t1s", 1.0)))
                final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
                extra["identical_after_return"] = pane_sig(final, base_geo) == pane_sig(path, base_geo)
            else:
                final, geo, waited = zp, zgeo, 0
        elif layout == "resize_rapid5":
            save_shot(path, os.path.join(run_dir, f"{cid}__before.png"))
            W, H = s.win
            seq = [(0.6, 0.7), (0.9, 0.85), (0.7, 0.6), (0.85, 0.95), (1.0, 1.0)]
            t_first = time.time()
            for i, (fx, fy) in enumerate(seq):
                s.resize_window(int(W * fx), int(H * fy))
                if i < len(seq) - 1:
                    time.sleep(0.2)
            notes["resized_to"] = [[int(W * fx), int(H * fy)] for fx, fy in seq]
            t0 = time.time()
            extra["burst_s"] = round(t0 - t_first, 2)
            extra["shot_times_s"] = timed(s, scratch, run_dir, cid, t0)
            im1 = Image.open(os.path.join(scratch, "t1s.png")).convert("RGB")
            W1, H1 = im1.size
            full = (int(W1 * 0.45), int(H1 * 0.05), W1 - 1, int(H1 * 0.93))
            r_, _, _ = poll_settle(s, full, t0, box_sig(im1, full), timeout=20, stable_n=4)
            extra["settle_poll"] = r_
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
            extra["identical_after_return"] = pane_sig(final, base_geo) == pane_sig(path, base_geo)
        elif layout == "overlay_resize":
            save_shot(path, os.path.join(run_dir, f"{cid}__before.png"))
            W, H = s.win
            t0 = time.time()
            s.resize_window(int(W * 0.75), int(H * 0.8))
            notes["resized_to"] = [int(W * 0.75), int(H * 0.8)]
            time.sleep(0.1)
            s.key(case.get("palette_key", "ctrl+p"))
            extra["shot_times_s"] = timed(s, scratch, run_dir, cid, t0,
                                          (("overlay", 0.6), ("overlay-3s", 3.0)))
            s.key("esc")
            t1 = time.time()
            extra["shot_times_closed_s"] = timed(s, scratch, run_dir, cid, t1,
                                                 (("closed-0.3s", 0.3), ("closed-1s", 1.0)))
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
        elif layout in ("pane_min", "pane_max"):
            save_shot(path, os.path.join(run_dir, f"{cid}__before.png"))
            s.key("tab")
            time.sleep(0.5)
            if layout == "pane_min":
                s.key("ctrl+f11", 12, delay=0.15)
            else:
                s.key("shift+f11", 25, delay=0.1)
            t0 = time.time()
            extra["shot_times_s"] = timed(s, scratch, run_dir, cid, t0, (("t0.3s", 0.3), ("t1s", 1.0)))
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
        elif layout == "wheel_fast":
            s.key("tab")
            time.sleep(0.5)
            box = base_geo["pane"] if base_geo else None
            if box is None:
                raise RuntimeError("no picture to scroll")
            l, t, r, b = box
            if s.display:
                R.xdo(s.display, "mousemove", "--window", s.wid, str((l + r) // 2), str((t + b) // 2))
                R.xdo(s.display, "click", "--repeat", "30", "--delay", "15", "5")
                snap(s, scratch, run_dir, cid, "down-0s")
                time.sleep(0.6)
                snap(s, scratch, run_dir, cid, "down-0.6s")
                R.xdo(s.display, "click", "--repeat", "30", "--delay", "15", "4")
            else:
                wheel(s, box, 5, 30)
                snap(s, scratch, run_dir, cid, "down-0s")
                time.sleep(0.6)
                snap(s, scratch, run_dir, cid, "down-0.6s")
                wheel(s, box, 4, 30)
            s.events.append(f"{time.strftime('%H:%M:%S')} wheel down x30 then up x30 (15 ms apart)")
            t0 = time.time()
            extra["shot_times_s"] = timed(s, scratch, run_dir, cid, t0, (("up-0.1s", 0.1), ("up-0.5s", 0.5)))
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
            extra["identical_after_return"] = pane_sig(final, base_geo) == pane_sig(path, base_geo)
        elif layout == "toggle_rapid":
            save_shot(path, os.path.join(run_dir, f"{cid}__before.png"))
            s.key("alt+r", 4, delay=0.12)  # off, on, off, on
            t0 = time.time()
            extra["shot_times_s"] = timed(s, scratch, run_dir, cid, t0, (("t0.3s", 0.3), ("t1s", 1.0)))
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
            extra["identical_after_return"] = pane_sig(final, base_geo) == pane_sig(path, base_geo)
        elif layout == "hscroll":
            s.key("tab")
            time.sleep(0.5)
            s.key("right", 10, delay=0.1)
            sc, _, _, _ = wait_stable(s, scratch, "right", 15, need_marker=False)
            save_shot(sc, os.path.join(run_dir, f"{cid}__right.png"))
            s.key("left", 10, delay=0.1)
            final, geo, waited, _ = wait_stable(s, scratch, "after", 15)
            extra["identical_after_return"] = pane_sig(final, base_geo) == pane_sig(path, base_geo)
        # ---- run 6: sideways panning of a page wider than the pane
        elif layout in ("pan", "pan_scroll"):
            s.key("tab")
            time.sleep(0.6)
            box = base_geo["pane"] if base_geo else None
            if box is None:
                raise RuntimeError("no picture to pan")
            steps = PAN_SCROLL_STEPS if layout == "pan_scroll" else (
                PAN_STEPS_TMUX if s.tmux != "none" else PAN_STEPS)
            extra["pan_timings"] = timed_steps(s, run_dir, cid, box, steps)
            extra["pan_box"] = box
            final, geo, waited, _ = wait_stable(s, scratch, "after", 15, need_marker=False)
            extra["identical_after_return"] = pane_sig(final, base_geo) == pane_sig(path, base_geo)
        elif layout == "pan_resize":
            # run 6: pan while the re-render after a window resize is still pending
            s.key("tab")
            time.sleep(0.6)
            save_shot(path, os.path.join(run_dir, f"{cid}__before.png"))
            W, H = s.win
            t0 = time.time()
            s.resize_window(int(W * 0.8), int(H * 0.85))
            notes["resized_to"] = [int(W * 0.8), int(H * 0.85)]
            time.sleep(0.1)
            s.key("right", 3, delay=0.05)
            extra["shot_times_s"] = timed(s, scratch, run_dir, cid, t0,
                                          (("t0.3s", 0.3), ("t1s", 1.0), ("t3s", 3.0)))
            pr, pgeo, _, _ = wait_stable(s, scratch, "panned", 20, need_marker=False)
            save_shot(pr, os.path.join(run_dir, f"{cid}__panned.png"))
            s.key("shift+left")
            final, geo, waited, _ = wait_stable(s, scratch, "after", 15)
        elif layout in ("tabswitch_pending", "scroll_pending", "pan_pending"):
            extra["marker_visible_at_settle"] = geo is not None
            if layout == "pan_pending":
                save_shot(path, os.path.join(run_dir, f"{cid}__scrolled.png"))
                s.key("shift+left")
                final, geo, waited, _ = wait_stable(s, scratch, "after", 15)
                base_geo = base_geo or geo
            if layout == "scroll_pending":
                save_shot(path, os.path.join(run_dir, f"{cid}__scrolled.png"))
                s.key("home")
                final, geo, waited, _ = wait_stable(s, scratch, "after", 15)
                base_geo = base_geo or geo
        elif layout == "overlay":
            s.key(case.get("palette_key", "ctrl+p"))
            time.sleep(1.5)
            s.shot(os.path.join(scratch, "overlay.png"))
            save_shot(os.path.join(scratch, "overlay.png"), os.path.join(run_dir, f"{cid}__overlay.png"))
            s.key("esc")
            time.sleep(0.3)
            s.shot(os.path.join(scratch, "closed0.png"))
            save_shot(os.path.join(scratch, "closed0.png"), os.path.join(run_dir, f"{cid}__closed-0.3s.png"))
            final, geo, waited, _ = wait_stable(s, scratch, "after", 25)
            extra["identical_after_close"] = pane_sig(final, base_geo) == pane_sig(path, base_geo)
        # ---- run 4: scroll with timings (PgDn, End, Home, wheel down / up)
        elif layout == "scroll_timed":
            s.key("tab")
            time.sleep(0.6)
            box = base_geo["pane"] if base_geo else None
            if box is None:
                raise RuntimeError("no picture to scroll")
            steps = [("pgdn", "key"), ("pgdn2", "key"), ("end", "key"), ("home", "key"),
                     ("wheel-down", 5), ("wheel-up", 4)]
            timings = {}
            cur = box_sig(grab(s), box)
            for i, (name, kind) in enumerate(steps):
                t0 = time.time()
                if kind == "key":
                    s.key(name.rstrip("2"), delay=0)
                else:
                    wheel(s, box, kind, 5)
                sent = round(time.time() - t0, 2)
                r_, fim, sim = poll_settle(s, box, t0, cur)
                r_["input_sent_s"] = sent  # times are from the first key/click, not the last
                timings[name] = r_
                save_im(fim, os.path.join(run_dir, f"{cid}__s{i}-{name}-first.png"))
                save_im(sim, os.path.join(run_dir, f"{cid}__s{i}-{name}.png"))
                if sim is not None:
                    cur = box_sig(sim, box)
                time.sleep(0.4)
            extra["scroll_timings"] = timings
            final, geo, waited, _ = wait_stable(s, scratch, "after", 15, need_marker=False)
        elif layout == "scroll":
            s.key("pgdn", 3, delay=0.3)
            sc, _, _, _ = wait_stable(s, scratch, "scrolled", 15, need_marker=False)
            save_shot(sc, os.path.join(run_dir, f"{cid}__scrolled.png"))
            if base_geo:
                A.crop(sc, base_geo["pane"], os.path.join(run_dir, f"{cid}__scrolled-pane.png"))
            if case["content"] == "long":
                s.key("end")
                en, _, _, _ = wait_stable(s, scratch, "end", 15, need_marker=False)
                save_shot(en, os.path.join(run_dir, f"{cid}__end.png"))
                if base_geo:
                    A.crop(en, base_geo["pane"], os.path.join(run_dir, f"{cid}__end-pane.png"))
                s.key("home")
            else:
                s.key("pgup", 3, delay=0.3)
            final, geo, waited, _ = wait_stable(s, scratch, "after", 15)
            extra["identical_after_return"] = pane_sig(final, base_geo) == pane_sig(path, base_geo)
        notes["layout_extra"] = extra
        notes["tmux_capture"] = tmux_text(s)
        if final != path:
            save_shot(path, os.path.join(run_dir, f"{cid}__before.png")) if not os.path.exists(
                os.path.join(run_dir, f"{cid}__before.png")) else None
        save_shot(final, os.path.join(run_dir, f"{cid}__terminal.png"))
        g = geo or base_geo
        notes["geometry_final"] = geo
        notes["geometry_base"] = base_geo
        res["geometry"] = g
        res["extra"] = extra
        if g:
            A.crop(final, g["pane"], os.path.join(run_dir, f"{cid}__pane.png"))
            wcss = int(round(g["W_css_est"]))
            vis_h = int(round((g["pane"][3] - g["pane"][1] + 1) / g["sy"]))
            notes["truth_viewport"] = [wcss, vis_h]
            url = f"http://127.0.0.1:{server_port}/{page}.html"
            t1 = os.path.join(run_dir, f"{cid}__truth-dpr1.png")
            t2 = os.path.join(run_dir, f"{cid}__truth-dpr2.png")
            A.truth(url, wcss, vis_h, t1, 1, scratch)
            A.truth(url, wcss, vis_h, t2, 2, scratch)
            if page in WIDE_PX and page != "wide":
                # run 6: the whole laid-out width (capped at HEXE's 6990 px capture cap) for the
                # panned shots; the window is that wide, so the marker sits at its right edge
                A.truth(url, min(WIDE_PX[page], 6990), vis_h,
                        os.path.join(run_dir, f"{cid}__truth-full.png"), 1, scratch)
            if geo:
                res["metrics"] = A.metrics(os.path.join(run_dir, f"{cid}__pane.png"), t1, t2, scratch)
            res["ok"] = True
        else:
            # no marker: no Chromium picture visible; crop the right half for evidence
            im = Image.open(final)
            w, h = im.size
            A.crop(final, (w // 2, 0, w - 1, h - 1), os.path.join(run_dir, f"{cid}__pane.png"))
            res["error"] = "no rendered page found (aspect marker missing)"
    except Exception as e:  # noqa: BLE001
        res["error"] = f"{type(e).__name__}: {e}"
        notes["traceback"] = traceback.format_exc()
        try:
            p = os.path.join(scratch, "crash.png")
            s.shot(p)
            save_shot(p, os.path.join(run_dir, f"{cid}__terminal.png"))
        except Exception:  # noqa: BLE001
            pass
    finally:
        try:
            s.key("ctrl+q")
            time.sleep(1.0)
        except Exception:  # noqa: BLE001
            pass
        log_text = ""
        try:
            log_text = s.hexe_log()
        except Exception:  # noqa: BLE001
            pass
        s.stop()
        kill_strays(scratch)
        notes["events"] = s.events
        notes["config_toml"] = getattr(s, "config_text", "")
        notes["argv"] = getattr(s, "argv", [])
        notes["elapsed_s"] = round(time.time() - t_start, 1)
        notes["result"] = res
        notes["hexe_log_tail"] = [ln for ln in log_text.splitlines()
                                  if any(k in ln.lower() for k in ("render", "chromium", "graphic", "probe",
                                                                   "cell", "protocol", "kitty", "sixel"))][-40:]
        write_notes(os.path.join(run_dir, f"{cid}__notes.txt"), notes)
    return res


def kill_strays(scratch):
    """Stop any process whose command line still names this case's scratch dir."""
    me = os.getpid()
    for pid in os.listdir("/proc"):
        if not pid.isdigit() or int(pid) == me:
            continue
        try:
            with open(f"/proc/{pid}/cmdline", "rb") as fh:
                cmd = fh.read().decode(errors="replace")
        except OSError:
            continue
        if scratch in cmd:
            try:
                os.kill(int(pid), 9)
            except OSError:
                pass


def write_notes(path, notes):
    c = notes["case"]
    lines = [f"case: {notes['id']}",
             f"terminal: {c['terminal']} ({TERM_VERSIONS.get(c['terminal'].split('-')[0], '?')})",
             f"tmux: {c.get('tmux', 'none')}  font: {c.get('font')} pt  screen: {c.get('screen')}  "
             f"window: {c.get('win', c.get('screen'))}",
             f"content: {c['content']}  layout: {c.get('layout', 'default')}",
             f"settings: {json.dumps(c.get('settings', {}))}",
             f"hexe binary: {c.get('hexe_bin') or R.HEXE}",
             f"tty size (cols, rows): {notes.get('tty_size')}  real cell px (window/cells): "
             f"{notes.get('cell_px_real_est')}",
             f"curl: photo={notes.get('curl_photo', '-')} page={notes.get('curl_page')}",
             f"render wait: {notes.get('render_wait_s')} s, first picture at {notes.get('first_marker_s')} s "
             f"after render.toggle",
             f"truth viewport (CSS px, from the marker): {notes.get('truth_viewport')}",
             "", "--- config.toml ---", notes.get("config_toml", ""),
             "", "--- terminal argv ---", " ".join(notes.get("argv", [])),
             "", "--- keys/events ---", *notes.get("events", []),
             "", "--- geometry (screen px) ---",
             "base: " + json.dumps(notes.get("geometry_base")),
             "final: " + json.dumps(notes.get("geometry_final")),
             "", "--- result / metrics ---", json.dumps(notes.get("result"), indent=1),
             f"layout extra: {json.dumps(notes.get('layout_extra'))}",
             f"elapsed: {notes.get('elapsed_s')} s"]
    if notes.get("tmux_capture"):
        lines += ["", "--- tmux capture-pane (text) ---", notes["tmux_capture"]]
    if notes.get("hexe_log_tail"):
        lines += ["", "--- hexe log (render-related lines) ---", *notes["hexe_log_tail"]]
    if notes.get("traceback"):
        lines += ["", "--- traceback ---", notes["traceback"]]
    with open(path, "w") as fh:
        fh.write("\n".join(str(x) for x in lines) + "\n")


def reanalyze(case, run_dir, server_port, scratch_root):
    """Recompute crop, truth and metrics from the case's last saved screenshot."""
    cid = case["id"]
    scratch = os.path.join(scratch_root, cid)
    final = next((os.path.join(scratch, f) for f in ("after.png", "base.png")
                  if os.path.exists(os.path.join(scratch, f))), None)
    res = {"id": cid, "ok": False, "reanalyzed": True}
    if not final:
        res["error"] = "no saved screenshot"
        return res
    geo = A.geometry(Image.open(final))
    res["geometry"] = geo
    if not geo:
        res["error"] = "no rendered page found (aspect marker missing)"
        return res
    A.crop(final, geo["pane"], os.path.join(run_dir, f"{cid}__pane.png"))
    wcss = int(round(geo["W_css_est"]))
    vis_h = int(round((geo["pane"][3] - geo["pane"][1] + 1) / geo["sy"]))
    url = f"http://127.0.0.1:{server_port}/{case['content']}.html"
    t1 = os.path.join(run_dir, f"{cid}__truth-dpr1.png")
    t2 = os.path.join(run_dir, f"{cid}__truth-dpr2.png")
    A.truth(url, wcss, vis_h, t1, 1, scratch)
    A.truth(url, wcss, vis_h, t2, 2, scratch)
    res["metrics"] = A.metrics(os.path.join(run_dir, f"{cid}__pane.png"), t1, t2, scratch)
    res["ok"] = True
    res["truth_viewport"] = [wcss, vis_h]
    with open(os.path.join(run_dir, f"{cid}__notes.txt"), "a") as fh:
        fh.write("\n--- re-analysis (tighter page-edge scan) ---\n" + json.dumps(res, indent=1) + "\n")
    return res


def main():
    if sys.argv[1] == "list":
        for c in json.load(open(sys.argv[2])):
            print(c["id"])
        return
    run_dir, matrix = os.path.abspath(sys.argv[2]), sys.argv[3]
    args = sys.argv[4:]
    jobs = int(args[args.index("--jobs") + 1]) if "--jobs" in args else 2
    only = set(args[args.index("--only") + 1].split(",")) if "--only" in args else None
    # absolute: WezTerm starts its shell in $HOME, so a relative scratch path breaks there
    scratch_root = os.path.abspath(args[args.index("--scratch") + 1] if "--scratch" in args
                    else os.path.join(R.REPO, ".ra-scratch", "cases"))
    os.makedirs(run_dir, exist_ok=True)
    os.makedirs(scratch_root, exist_ok=True)
    cases = [c for c in json.load(open(matrix)) if not only or c["id"] in only]
    TERM_VERSIONS.update(R.tool_versions())
    srv, port = R.start_server(os.path.join(scratch_root, "pages-served"))
    resf = os.path.join(run_dir, "results.json")
    results = json.load(open(resf)) if os.path.exists(resf) else {}
    try:
        with cf.ThreadPoolExecutor(max_workers=jobs) as ex:
            fn = reanalyze if sys.argv[1] == "reanalyze" else run_case
            futs = {ex.submit(fn, c, run_dir, port, scratch_root): c["id"] for c in cases}
            for f in cf.as_completed(futs):
                r = f.result()
                with LOCK:
                    if r.get("reanalyzed") and r["id"] in results:
                        r = {**results[r["id"]], **r}
                    results[r["id"]] = r
                    json.dump(results, open(resf, "w"), indent=1)
                R.log("done", r["id"], "ok" if r.get("ok") else r.get("error"),
                      json.dumps(r.get("metrics", {})))
    finally:
        R.stop(srv)
        R.stop_all()
    with open(os.path.join(run_dir, "versions.json"), "w") as fh:
        json.dump(TERM_VERSIONS, fh, indent=1)


if __name__ == "__main__":
    main()

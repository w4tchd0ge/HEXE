"""Run the pty_drive panic scenarios with HOME/TMPDIR under target/qa."""
import os, subprocess, sys
R = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", "target", "qa")); os.makedirs(R + "/h", exist_ok=True)
env = dict(os.environ, HOME=R + "/h", XDG_CONFIG_HOME=R + "/h/c", XDG_DATA_HOME=R + "/h/d", TMPDIR=R)
for sc in ["panic", "taskpanic"]:
    p = subprocess.run([sys.executable, "-I", os.path.dirname(__file__) + "/pty_drive.py", sc], env=env, capture_output=True, text=True, timeout=60)
    print(sc, "->", (p.stdout + p.stderr).strip()[-300:])

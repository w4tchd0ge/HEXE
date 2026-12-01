"""QA-262 race: edit keymap.toml outside hexe, then immediately bind a key in the open editor."""
import subprocess, sys, time
kp = sys.argv[1]; delay = float(sys.argv[2])
with open(kp, "ab") as f:
    f.write(b"# OUTSIDE EDIT 2\r\n[ritual]\r\n\"ritual.pause\" = \"f6\"\r\n")
time.sleep(delay)
for k in ("Enter", "F2", "Enter"):
    subprocess.run(["tmux", "send-keys", "-t", "j2", k]); time.sleep(0.05)
time.sleep(2)
print(open(kp, "rb").read().decode())
print(subprocess.run(["tmux", "capture-pane", "-p", "-t", "j2"], capture_output=True, text=True).stdout.splitlines()[-1])

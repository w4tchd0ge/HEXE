#!/usr/bin/env python3
"""M9b QA: print the screen of tmux session qa with the highlighted (selected-bg) rows marked '>>'."""
import subprocess,sys,re
o=subprocess.run(["tmux","capture-pane","-e","-p","-t","qa"],capture_output=True,text=True).stdout
w=int(sys.argv[1]) if len(sys.argv)>1 else 130
for l in o.splitlines():
    sel="48;2;51;65;90m" in l
    t=re.sub(r"\x1b\[[0-9;]*m","",l).rstrip()
    if t.strip("┃│ ")=="" : continue
    print((">>" if sel else "  ")+t[:w])

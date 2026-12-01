import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s4lib.py")).read())
# reopen the project left by s4h (no fresh())
s = mk(36, 120, extra_cfg="")
try:
    tools(s); sh(s, "reopened", (1, 30))
    click_text(s, "qa: secret header", ymin=3, t=.5)
    s.send(b"r", .8); sh(s, "r on stored secret job", (1, 36))
    rclick_text(s, "qa: secret header", ymin=3, t=.6); sh(s, "menu", (1, 36))
finally:
    s.send(ESC, .3); quit_(s); kill(s)

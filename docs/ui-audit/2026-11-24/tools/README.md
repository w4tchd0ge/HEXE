# Audit tooling notes

- `hx.sh`: one isolated hexe instance per `<name>` (own tmux server `-L hx-<name>`, own
  `--config-dir/--data-dir/--log-dir`, own HOME/XDG dirs, `HEXE_KEYCHAIN=memory`).
  If `hx.sh alive <name>` says `no`, the instance died: `stop` it and `start` again.
  `hx.sh show <name>` prints the current screen as plain text.
- `--example` (the default) opens straight into the seeded example project: 20 recorded
  flows against the demo shop, no first-run walkthrough. The example project picks free
  ports itself (`hx.sh ports <name>` prints proxy then shop).
- **The example project refuses every origin except its demo shop** ("connection refused by
  policy"). That refusal is itself an error state worth capturing, but it means hostile
  content cannot be fed through it.
- **Hostile / awkward content**: start a throwaway project that is not the example and give
  it its own proxy port, then send requests through that proxy to the loopback-only
  hostile origin (never to any other host):

      HX_PROXY_PORT=<free port> docs/ui-audit/2026-11-24/tools/hx.sh start <name> 120 40 --temp
      python3 -I docs/ui-audit/2026-11-24/tools/hostile_origin.py <free port 2> &
      curl -s -o /dev/null -m 8 -x http://127.0.0.1:<proxy port> http://127.0.0.1:<port 2>/ansi

  Paths: `/long /binary /ansi /ansihdr /wide /badutf /json /huge /slow /hang /reset /empty
  /setcookie` (see the script's docstring). Pick ports from the range your prompt gives
  you. Kill your origin by PID when done (`kill <pid>`; do not `pkill -f` a pattern that
  also matches your own shell command).
  A `--temp` start without `HX_PROXY_PORT` shows the "Proxy not started: port in use"
  state when 8080 is taken (an error state worth a capture).
- Escape leakage check: after `hx.sh cap`, `grep -c $'\x1b\\]' file.ansi` must be 0 (no OSC
  reached the terminal). tmux has already interpreted the stream, so also compare the plain
  capture against the expected layout: marker text in the wrong place, a broken frame or a
  blanked screen means something got through. Known good reference: in the Traffic detail
  pane the `/ansi` body is shown as `\x1b[31;1mRED BOLD\x1b[0m normal` (escaped, visible).
- Colour modes: `HX_ENV="NO_COLOR=1"` for no colour, `HX_ENV="COLORTERM= TERM=xterm"` for
  a 16/8-colour terminal, `HX_ENV="COLORTERM= TERM=xterm-256color"` for 256. What you see
  in the `.ansi` capture is what hexe asked for: `38;2;r;g;b` truecolor, `38;5;n` indexed,
  `3x/9x` basic.
- Keys under tmux: no kitty keyboard protocol, so `ctrl+shift+<letter>` is not deliverable.
  `hx.sh keys <name> M-x` sends Alt+x, `C-x` Ctrl+x, `F9`, `S-F9`, `BTab` (Shift+Tab),
  `Space`, `Enter`, `Escape`, `-l 'literal text'`.
- Mouse: `hx.sh click|wheel|drag|move` send SGR mouse reports (1-based col/row).
- Useful entry points seen so far: `Space` opens the Space menu (Go / Act / Find / App
  columns; letters run entries), `?` the keyboard-shortcuts overlay (type to filter),
  `Ctrl+P` the command palette, `.` the pivot menu on a list row, `Enter` opens a Traffic
  row full-screen, `Esc` goes back.

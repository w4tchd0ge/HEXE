---
name: drive-the-tui
description: Run the real `hexe` binary in tmux or a pty and drive it by keyboard and mouse (SGR sequences), capture the screen, try to break it, and file reproducible issues in docs/qa/ISSUES.md. Use for the real-app run every finished item needs, for play testing, for reproducing a reported UI bug, or when briefing an agent to do any of these.
---

# Drive the real HEXE TUI

Snapshot tests prove what the code draws; a real run proves a person can use
it: the terminal delivers the keys, the mouse lands where the hit map says,
nothing stalls, and the terminal comes back after quit or a crash. Every
finished item gets one such run over what it changed (CLAUDE.md "Definition of
done"). Its output is large: when you only need the verdict, give this skill to
a general agent and keep its ≤300-word report.

## Set up an isolated run

- Build: `hexe-slot cargo build -p hexe-tui` (or plain `cargo build` where
  `hexe-slot` is absent) → `target/debug/hexe`.
- Use your own tmux server (`tmux -L <name> …`), never the default socket: the
  developer has live sessions there. Kill only that server when you finish, and
  stop every process you started (origins, loops); other agents share the box.
- Give the app a throwaway home so you never touch the developer's config or
  projects: `HOME=$D` plus `--config-dir $D/cfg --data-dir $D/data --log-dir
  $D/log --project $D/proj`. A `cfg/config.toml` with
  `[startup] walkthrough_seen = true` skips first start; leave it out when the
  first start is what you test.
- Unset `DISPLAY`/`WAYLAND_DISPLAY` for the run: the forwarded display is the
  user's live desktop.

```sh
D=$CLAUDE_JOB_DIR/tmp/run; mkdir -p "$D/cfg"
printf '[startup]\nwalkthrough_seen = true\n[proxy]\nlisten = "127.0.0.1:%d"\n' $((20000+RANDOM%20000)) > "$D/cfg/config.toml"
tmux -L qa -f /dev/null new-session -d -s q -x 120 -y 40 \
  "env -u DISPLAY HOME=$D $PWD/target/debug/hexe --config-dir $D/cfg --data-dir $D/data --log-dir $D/log --project $D/proj"
tmux -L qa capture-pane -p -t q          # read the screen (-e keeps colours)
```

Look at the screen after every action; a keypress that did nothing is a finding,
not a retry.

## Keys and mouse

- Keys: `tmux -L qa send-keys -t q C-r`, `Enter`, `Escape`, `F9`; literal text
  with `send-keys -l 'GET /'`.
- Mouse: SGR sequences with 1-based cells, sent literally:
  - left press / release: `$'\e[<0;X;YM'` / `$'\e[<0;X;Ym'`; double click = two
    pairs quickly
  - right button `2`, middle `1`
  - drag: press, then `$'\e[<32;X;YM'` per step, then release (splitters,
    selections)
  - hover (motion, no button): `$'\e[<35;X;YM'`
  - wheel up / down: `$'\e[<64;X;YM'` / `$'\e[<65;X;YM'`
- Resize: `tmux -L qa resize-window -t q -x 80 -y 24`; also 60×16, 20×8 and
  200×60.
- Scripted runs: `scripts/qa/pty_drive.py` forks `hexe` on a pty and has the
  helpers; `scripts/qa/b7lib.py` has SGR `clk`/`wheel` and a per-run `Env`;
  `scripts/qa/README.md` lists the rest.

## Traffic and targets

Only loopback targets: `scripts/qa/b7_origin.py PORT` (`/echo`, `/slow`,
`/huge`, `/resp`), `python3 -m http.server`, or the tutorial's demo shop. Send
through the proxy with `curl --noproxy '' -x http://127.0.0.1:<port> …`
(`--cacert` with the exported CA for HTTPS). The `--noproxy ''` matters: the dev
shell exports `no_proxy=127.0.0.1,localhost,::1`, so without it curl goes
straight to a loopback target and Traffic stays empty. Never point HEXE at an
external host.

## What to check

- The changed feature by its default key **and** by mouse (click, right-click
  menu, wheel, drag), and from the palette.
- Any new tutorial step, tour or tip, played by key and by mouse.
- Focus: exactly one visible cue; `Esc` leaves every mode and overlay.
- Sizes: 80×24 and 200×60 read well; below 60×16 the "too small" state.

Abuse, picking what fits the change: malformed and binary requests, 50 MB
bodies, invalid UTF-8, UTF-16, gzip/br, bidi and zero-width text, very long
URLs and values, multi-line paste, rapid key mashing and wheel floods, resize
while a dialog or edit is open, missing external tools or editor, non-zero
exits, `kill -9` of a child tool, quit and reopen, corrupt config or project
files. After any crash the terminal must be usable again (`stty -a` sane, no
mouse garbage).

## Filing issues

Append to `docs/qa/ISSUES.md`, numbered after the highest `QA-<n>` there (a
lane may have an agreed range):

```
### QA-<n>: <title>   [open|fixed|wontfix]  severity: blocker|major|minor
Item: <checklist id>   Build: <git short hash>   Env: <terminal, size, OS>
Steps: 1. … 2. …
Expected: …
Actual: …
```

Reproduce before filing and say if it is flaky. When re-testing a fix, update
the status line. Anything that should stay fixed also gets a Rust regression
test (`crates/hexe-tui/src/testkit/`, or the pty harness in
`crates/hexe-tui/tests/support/pty.rs`).

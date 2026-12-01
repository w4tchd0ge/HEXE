# QA scripts

Exploratory harnesses the qa-tester uses to drive the real `hexe` binary in
a pseudo-terminal, by keyboard and mouse, the way a user would. They print
`PASS`/`FAIL` lines (or raw observations) for a human to read. They are
**not** part of `cargo test` or CI: whatever they find that should stay
fixed gets a Rust regression test (unit tests use
`crates/hexe-tui/src/testkit/`, end-to-end checks use the pty harness in
`crates/hexe-tui/tests/support/pty.rs`).

Requirements: Linux, Python 3 (standard library only), a built binary.

```sh
cargo build -p hexe-tui                 # target/debug/hexe
HEXE_BIN=$PWD/target/debug/hexe python3 scripts/qa/a4.py
```

Every script finds the binary through `HEXE_BIN` (default
`target/debug/hexe` relative to the repo). Set `V=1` to print details for
passing checks too. Only loopback addresses are used; no external network.

## Isolation

`a4.py`, `b7.py` and `b3d.py` give each run a temp directory with its own
`--log-dir`, `--config-dir` (and `--data-dir` for the B7/B3 harnesses), and
free loopback ports. `pty_drive.py` and `a7.py` scenarios that take no
`--config-dir` use your real config directory; prefer the other harnesses,
or point `HOME`/`XDG_CONFIG_HOME` at a scratch directory first.

## The scripts

| Script | What it drives | Usage |
|---|---|---|
| `pty_drive.py` | The base library and the A2/A3 scenarios: forks `hexe` on a pty (`TERM=xterm-256color`), sizes the window, drains output, strips escapes (`txt`), lists mode switches (`modes`), checks the line discipline (`termios_ok`). Scenarios: `basic` (clicks, wheel, focus, paste, resizes down to 1x1), `q`/`ctrlq`/`ctrlc`/`term`/`int` (quit paths), `panic`/`taskpanic` (panic hook), `paste` (5 MiB bracketed paste), `rapid` (20k events), `sigearly SIG DELAY` (signal during setup), `a3`, `clicks`, `quitbtn`, `rapidquit`, `tiny`, `fuzz`. | `pty_drive.py SCENARIO [args]` |
| `a4.py` | A4 app shell: key routing, mouse, palette, quit dialog, toasts, minimum size, config hot reload, input stress, idle CPU. Imports `pty_drive.py` as a library. | `a4.py [keys mouse palette dialog toasts size cfg stress idle]` |
| `a7.py` | A7 CLI and logging: flag parsing (`--help`, `--version`, unknown, missing and repeated flags), log files after a normal quit, `--debug`, `HEXE_LOG` (trace, invalid filter), crash and signal scenarios. Runs every scenario and prints observations. | `a7.py` |
| `b7lib.py` | Shared helpers for the B7/B3 harnesses (not run directly): `check()` result lines, free ports, SGR mouse sequences (`clk`, `wheel`), per-run `Env` (temp dirs, config with a loopback listener, local origins), CPU sampling. | exec'd by `b7.py`, `b3d.py` |
| `b7_origin.py` | Local HTTP(S) origin on `127.0.0.1` for the proxy harnesses: `/echo`, `/slow`, `/huge`, `/resp`; optional TLS cert/key; `ORIGIN_LOG=file` records requests. | `b7_origin.py PORT [cert key]` |
| `b7.py` | B7 Proxy history + W1 live proxy: traffic through the proxy (HTTP and HTTPS), selection, sort, filter, follow mode, row actions, persistence across restarts, intercept, hostile input, resize, idle CPU. | `b7.py [live https select sort filter follow actions persist intercept abuse resize idle]` |
| `b3d.py` | B3 intercept pane and D1–D5/E4 Recast: park/edit/forward/drop, send to Recast, sends against the local origin, external editor round trip, abuse cases. | `b3d.py [icp recast abuse]` |
| `k5.py` | K5-K7 Oracle: consent, copy/insert, tab, status bar, problem states, hostile content, persistence, resizes; `K5_LIVE` opt-in live section. Uses `k5lib.py` and the standalone mock `k5_mock.py` (interactsh protocol, loopback). | `k5.py [consent copy tab status problems hostile persist resize live]` |
| `a6e.py` | A6 themes/terminal probes and E1-E3 tokens, clipboard, context menus: mute/answering terminal, OSC 11, colour depth by SGR codes, theme.toml reload/errors/1 MiB, SIGTERM; menus on every surface by key and mouse, resize while open, OSC 52 capture and decode, oversize/internal/hostile copies, binary cut, double-click tokens. | `a6e.py [probe color theme menus mouse tokens tokens2 clip editor convert surfaces oracle resize]` |
| `b3d_editor.sh` | Fake `$EDITOR` for `b3d.py`: edits the file it is given; `QA_ED_MODE=append\|fail\|killself` picks the behaviour. | used via `[editors]` config |
| `s7lib.py` | S7 SMB actions (NetExec `nxc smb`) helpers on top of `s6lib.py`: a fake `nxc` shaped for the real `nxc.rs` parser (`SMB <host> <port> <name> <msg>` lines), switchable via sibling files next to the binary (`nonzero`, `hang`, `huge`, `binary`, `malformed`, `ansi`) for abuse scenarios; not run directly. | exec'd by `s7a.py`–`s7j.py` |
| `s7a.py`–`s7j.py` | S7 end to end: all seven built-in `smb.nxc.*` actions by keyboard and mouse (confirm dialogs, scope override, don't-ask-again), password/NTLM-hash credential delivery via a 0600 file (never argv, scrubbed raw/b64/hex/percent-encoded forms), Jobs panel Output/Results, Create finding (row/button/Alt+F), missing-tool and no-keychain disabled rows, hung-job cancel (process actually reaped) and quit-while-running, huge/binary/malformed/ANSI-heavy output. | `s7a.py` … `s7j.py` (no args) |

The `https` section of `b7.py` needs a self-signed test pair at
`/tmp/b7/c.pem` and `/tmp/b7/k.pem` (the TLS origin only starts when they
exist); run the other sections without it.

## From script to regression test

Once a scenario finds a bug, encode it in Rust:

- state/rendering/input bugs: `testkit::App` (`.keys("ctrl+t j enter")`,
  `.click(x, y)`, `.screen()`, `.styled()`), next to the code;
- terminal lifecycle, signals, exit codes, anything needing a real tty:
  `crates/hexe-tui/tests/support/pty.rs` (`Spawn::hexe().env(..).spawn()`,
  `wait_for_text`, `signal("TERM")`, `assert_restored`).

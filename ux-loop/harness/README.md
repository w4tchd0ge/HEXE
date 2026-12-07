# ux-loop input harness

Drive the real `hexe` release binary in a pseudo-terminal, by keyboard and
mouse, and read its screen back as text. Every command prints the screen
after the app has settled.

## Route: pty end to end

The harness runs the **real binary** (`target/release/hexe --example`) on a
real pseudo-terminal. Keys and mouse events are written to the pty as the
exact bytes a terminal emulator would send, and the app's output is fed
through a small terminal emulator (`vt.py`) to rebuild the screen. Nothing is
simulated inside the app, so what you see is what a user sees in a terminal:
the text grid, plus an attribute digest of colours, bold, underline, reverse
video and so on (see "Colours and attributes"). There is no in-process
fallback; none was needed.

**Colours and attributes are now shown; a cue that is only colour is still
visible to most users — report it as colour-only, not as absent.**

Each session is one background daemon (`harness _daemon`, started by
`harness start`) that owns the pty, the emulator and the app process. Every
other `harness` call is a short client that talks to it over the unix socket
`run/<session>.sock`.

The emulator is our own (standard library only) because `pip`/`pyte` are not
installed on this machine. It handles the alternate screen, cursor movement,
erase/insert/delete, scroll regions, autowrap, wide (CJK/fullwidth) characters
and combining marks, and tracks every cell's colours and SGR attributes
(bold, dim, italic, underline incl. curly/double, blink, reverse, hidden,
strike; 16-colour, 256-colour and truecolor fg/bg). It answers the
app's terminal queries **like xterm**: primary device attributes
(`CSI ? 62 ; 22 c`, no Sixel), secondary DA, cursor position, and background/
foreground colour (black background, white foreground). It does **not** answer
the kitty keyboard query (`CSI ? u`) unless the session is started with
`--kitty` (see below), and it does not answer window/cell-size reports
(`CSI 14 t` / `16 t`), like a default xterm.

Requirements: Linux, Python 3 (standard library only), a built release binary:

```sh
CARGO_BUILD_JOBS=8 CARGO_INCREMENTAL=0 cargo build --release -p hexe-tui
```

The binary defaults to `<repo>/target/release/hexe`; override with
`--bin PATH` on `start` or the env `HEXE_BIN`.

## Commands

```
harness [--session NAME] COMMAND ...
```

| Command | What it does |
|---|---|
| `start [--cols 120] [--rows 40] [--first-run] [--no-example] [--kitty] [--bin PATH] [-- EXTRA_ARGS]` | Spawns `hexe --example` at that size with fresh temp config/log/data/home dirs, waits until the screen is stable, prints it. `--first-run` skips the onboarding pre-seed. `--no-example` launches without `--example` (see the onboarding section). `--kitty` makes the emulated terminal support the kitty keyboard protocol. Arguments after `--` are passed to hexe. |
| `key KEYSPEC... [--idle MS] [--timeout S] [--gap MS]` | Sends keys in order (`--gap`, default 30 ms, between them), waits for the screen to settle, prints it. |
| `click COL ROW [left\|right\|middle] [--mods ctrl+shift+alt] [--double]` | One click: press, release ~10 ms later. `--double` = `dclick`. Two `click`s on the same cell are spaced at least 600 ms apart (press to press), so two separate clicks are never read as a double-click; a `note:` says when the harness waited. |
| `dclick COL ROW [left\|right\|middle] [--mods ...]` | A real double-click: two press/release pairs, presses 60 ms apart (well inside the usual 400 ms double-click time), like a terminal reports a quick user. |
| `drag C1 R1 C2 R2 [button] [--mods ...]` | Press at C1,R1, motion events along the line (at most 12), release at C2,R2. |
| `scroll COL ROW up\|down\|left\|right [--count N]` | Wheel event(s) at that cell. |
| `move COL ROW` | Hover: a motion event with no button pressed. |
| `resize COLS ROWS` | Changes the pty size (SIGWINCH), prints the screen. |
| `wait SECONDS` | Sleeps, then prints the screen. |
| `waitfor TEXT [--timeout S]` | Waits (default 10 s) until TEXT appears anywhere on screen; the note line says found / NOT FOUND. |
| `screen [--cell COL ROW]` | Prints the current screen; sends nothing. With `--cell`, prints only that cell's character, fg, bg and attributes, and the run of same-styled cells around it. |
| `text` | The screen as plain lines (no ruler, no status lines), for grepping. |
| `log` | This session's action log. |
| `replay LOGFILE [--verbose]` | Runs every command of a log file in this session (lines starting `#` are skipped). Usually replay into a new session name, since the log begins with `start`. |
| `list` | Sessions with a socket in `run/`. |
| `stop` | Ends the app (SIGTERM, then SIGKILL after 4 s), removes the temp dirs, ends the daemon. |

Common options on input commands: `--idle MS` (how long the screen must stay
unchanged to count as settled; default 250) and `--timeout S` (give up
waiting after this; default 5). If the screen keeps changing until the
timeout, the status line says `STILL CHANGING (timeout)`.

### Sessions

`--session NAME` (must come first) or the env `HARNESS_SESSION`; default
`default`. Sessions are fully independent (own daemon, pty, app, temp dirs),
so several testers can run at once:

```sh
harness --session kb start --cols 120 --rows 40
HARNESS_SESSION=mouse harness start --cols 80 --rows 24
```

### Screen output

```
   |0         1         2   ...      (a third ruler line with the hundreds digit is added above when the screen is wider than 100)
   |0123456789012345678901  ...
   +------------------------...
 0 | first row
 1 | second row
...
   +------------------------...
session kb · size 120x40 · cursor col 5 row 3 (hidden) · process alive (pid 1234)
screen settled · alt screen on · mouse modes 1000,1002,1003,1006 · kitty keyboard off
note: ...
```

- Columns and rows are **0-based**; use them directly in `click`/`drag`/
  `scroll`/`move`. On the wire they are sent 1-based, as SGR mouse requires.
- A wide character takes two columns; it is printed once, so text after it on
  that row appears one character to the left of its true column in a
  proportional viewer. Count the wide character as two columns.
- `process EXITED (exit code N)` means the app has quit or crashed; the last
  screen stays readable until `stop`.
- `note:` lines report warnings, e.g. a modifier the terminal cannot express,
  or a hover the app did not ask to receive.
- After the notes comes the **attribute digest** (next section), unless
  `--attrs off`.

### Colours and attributes

Colours and attributes are now shown; a cue that is only colour is still
visible to most users — report it as colour-only, not as absent.

Every command that prints a screen (`start`, `key`, `click`, `dclick`, `drag`,
`scroll`, `move`, `resize`, `wait`, `waitfor`, `screen`) takes
`--attrs digest|full|off` (default `digest`; env `HARNESS_ATTRS` sets the
default). The plain grid above is unchanged in every mode; `text` never has
attributes.

**`digest`** (default) describes what a sighted user sees, compactly:

```
attributes (digest): base fg=#dadada bg=#1c1c1c · area = cells with their own background (its usual text style in parentheses) · runs: …
area bg=#444444 (bold fg=#dadada): r11 c33-60 "▸ Second item          …"
area bg=#262626 (fg=#dadada): r8-10 c32-87, r12-23 c32-87, r39 c0-119 "status text …"
r10-16,19-21 (same on each) c35 bold+underline fg=#ff875f "A","B","C","D","E","F","G","x","y","z"
r2-21 (same on each) c6-11 bold
r8 c33-39 bold fg=#ff875f "Title"; c40-87 fg=#ff875f "━━━━━━━━━━━━━━━━━━━━━━━…"
r12 c69 bold+underline fg=#ff875f "u"
r20 c11-24 reverse "selected row"
```

- `base` = the most common style on screen (normal text on the normal
  background). Rows not mentioned are entirely base.
- `area bg=X (style):` = cells drawn on their own background colour (a
  highlighted row, a popup, a status bar, a chip), as rectangles
  `rA-B cX-Y`; one-row rectangles quote their text. The style in parentheses
  is that area's usual text style. At most 6 rectangles per colour
  (`+N smaller`).
- Run lines `rN cX-Y <style> "text"` = text styled unlike its area. Attributes
  (`bold`, `dim`, `italic`, `underline`, `underline(curly)`, `blink`,
  `reverse`, `hidden`, `strike`) are listed **absolutely** (everything the
  run has); `fg=`/`bg=` only when it differs from its area. Blank cells are
  listed only if the style is visible on a blank (reverse, underline,
  strike).
- `rA-B,C (same on each)` = the same columns have the same style on all those
  rows (a muted column, a border, a column of shortcut letters); short
  varying texts are listed in row order.
- Consecutive rows with identical run lists share one `rA-B` line.
- Per row, more than 8 runs keep only those with attributes and add
  `+N fg-colour runs cX-Y` (e.g. syntax-highlighted text); the digest is
  capped at 45 lines (`… N more lines elided`).
- Colours: the 16 ANSI colours by name (`red`, `bright-blue`, …), 256-colour
  and truecolor as `#rrggbb`, the terminal's own colour as `default`. Note
  that `reverse` swaps fg and bg on screen.

**`full`** lists every run on every row that is not the terminal default,
with its absolute style (`fg=… bg=…` always), no elision. Long.

**`screen --cell COL ROW`** prints one cell:

```
cell c0 r0: ' ' U+0020
  fg: #1c1c1c (palette 234)
  bg: #ff875f (palette 209)
  attributes: bold
  same style: c0-8 on row 0 "Title"
```

A screen counts as changed (not settled) when only colours or attributes
change, too.

### Action log and replay

Every command that changes something (`start`, `key`, `click`, `dclick`, `drag`,
`scroll`, `move`, `resize`, `wait`, `waitfor`, `focus`, `stop`) is appended to
`run/<session>.log`, one command per line, exactly as you could type it after
`harness --session X`. A new `start` adds a `# session … started` comment
line. Replay a run with:

```sh
harness --session again replay run/kb.log --verbose
```

## Keyspecs

A keyspec is `[modifier+]...key`. Modifiers: `ctrl`, `alt` (or `meta`),
`shift`. Keys:

- a single character: `a`, `A` (same as `shift+a`), `7`, `?`, `.`, `/`, `+`
- `enter` (`return`), `esc` (`escape`), `tab`, `backtab`, `backspace`,
  `space`, `up`, `down`, `left`, `right`, `home`, `end`, `pgup` (`pageup`),
  `pgdn` (`pagedown`), `insert`, `delete` (`del`)
- `f1` … `f20` (legacy); `f1` … `f35` with `--kitty`
- names for awkward characters: `plus`, `minus`, `comma`, `period`, `slash`,
  `backslash`, `semicolon`, `lt`, `gt`
- `text:SOME TEXT` types the text as-is (quote it in the shell:
  `'text:hello world'`)
- `paste:SOME TEXT` sends a bracketed paste (if the app enabled bracketed
  paste; otherwise it is typed)

Examples: `harness key ctrl+g`, `harness key esc`, `harness key shift+f5`,
`harness key ctrl+shift+p`, `harness key 'text:hello world' enter`.

### How keys are encoded

By default the emulated terminal is a plain **xterm** (legacy encodings), as
`TERM=xterm-256color` promises:

- printable characters as UTF-8; `enter` `\r`, `tab` `\t`, `shift+tab`
  `CSI Z`, `backspace` `0x7f`, `esc` `0x1b`
- `ctrl+letter` as the control byte (`ctrl+g` = `0x07`), `ctrl+space` `0x00`
- `alt+X` as `ESC` followed by X
- arrows/home/end `CSI A`…, or `SS3 A`… when the app turned on application
  cursor mode; with modifiers `CSI 1 ; m A`
- `f1`–`f4` `SS3 P`…`S`; `f5`–`f12` `CSI 15~`…`24~`; modified
  `CSI n ; m ~` / `CSI 1 ; m P`; `f13`–`f20` `CSI 25~`…`34~`
- `m` = 1 + shift(1) + alt(2) + ctrl(4)

hexe asks the terminal whether it supports the kitty keyboard protocol
(`CSI ? u`) and only switches it on if the terminal says yes. A plain xterm
does not answer, so by default **the kitty protocol is off** and keys go in
legacy form. The status line shows `kitty keyboard off`.

With `start --kitty`, the emulated terminal answers the query, hexe then
pushes its flags (31: disambiguate, event types, alternate keys, all keys as
escapes, associated text; shown as `kitty keyboard flags 31`) and every key
is sent as kitty sends it (`CSI code[:shifted] ; mods [; text] u`, US
layout). Only key presses are sent, never releases or modifier-only keys.

## Onboarding pre-seed

By default `start` writes this `config.toml` into the session's fresh config
dir, so every run opens straight at the same main view:

```toml
[startup]
walkthrough_seen = true   # authorized-use statement acknowledged
terminal_seen = true      # "Your terminal" first-start step answered
[tutorial]
mode = "off"              # the tutorial question answered: no tutorial
[ui]
theme = "dark"            # the "Your colours" card is only offered while theme/accent are unset
```

These are the exact keys the app itself writes when a user completes those
steps. Tutorial progress lives in `tutorial.toml` in the data dir, which is a
fresh temp dir per session (nothing is pre-seeded there). With `--first-run`
nothing is written: the config dir starts empty, like a first start.

**Important:** the app never shows the first-run onboarding in an example
project (`--example`), whatever the config says. So `start --first-run` alone
looks the same as a seeded start. To see the real first start, use
`start --first-run --no-example`: the app then opens on its project chooser
(in the session's empty temp data dir), and the onboarding follows once a
project is opened. `--no-example` without `--first-run` is the same chooser
with onboarding already answered.

Each session also gets its own `HOME` and `XDG_*` dirs inside its temp dir,
so a run never reads or changes your own hexe config, data or logs. The env
passed to the app is minimal (`PATH`, `HOME`, `USER`, `LANG=C.UTF-8`,
`TERM=xterm-256color`, `XDG_*`); add variables with
`HARNESS_HEXE_ENV='NAME=value NAME2=value'` at `start`.

## Known limitations

- **Keys a legacy xterm cannot express** (a `note:` line says so when you
  send one): `ctrl+shift+letter` arrives as `ctrl+letter`; `shift+enter`,
  `ctrl+enter`, `ctrl+tab`, `shift+space`, `shift+backspace` arrive as the
  unmodified key; modifiers on `esc` are lost; `ctrl+` on most digits and
  punctuation has no byte (sent without ctrl), and `ctrl+i` is `tab`,
  `ctrl+m` is `enter`, `ctrl+[` is `esc`, `ctrl+h` is `ctrl+backspace`;
  modifiers on `f13`–`f20` are dropped; `f21`+ cannot be sent at all.
  Start with `--kitty` to send any of these distinctly.
- `--kitty` emulates a kitty-protocol terminal; it is not what a plain xterm
  user experiences. Key releases and modifier-only presses are never sent.
- Colours and attributes appear only in the digest under the grid, not in
  the grid itself; read both. The emulator reports what the app asked for;
  how a given terminal theme renders a colour (or whether it shows blink,
  dim or curly underline) can differ. The underline colour (`SGR 58`) is
  not shown.
- Mouse timing: one `click` holds the button ~10 ms; `dclick` presses 60 ms
  apart; separate `click`s on one cell are kept ≥600 ms apart. Clicks on
  different cells are sent without waiting.
- Graphics (kitty/Sixel/iTerm2 images) are not rendered; the emulator
  ignores them and reports no Sixel support.
- Clipboard writes (OSC 52) are ignored; nothing reaches your clipboard.
- "Settled" means the text did not change for `--idle` ms; an animation or
  a clock can keep it from settling (you get `STILL CHANGING (timeout)`),
  and a slow background job can change the screen after it settled. Use
  `waitfor` or `wait` for those.
- Mouse events are sent even when the app has not enabled mouse reporting
  (a real terminal would not send them); the `note:` line warns.
- Session names: letters, digits, `-` and `_`.

# Documentation screenshots

Every screenshot in the documentation is **generated**. Nobody takes one by
hand and nobody edits an SVG: a scene in a TOML file says how to reach a
screen, `hexe docs-shots` drives the real app there and writes the picture.
When the UI changes, the pictures are regenerated; when a scene no longer
works (a text it waits for is gone), the command fails and names the scene and
the step, so CI catches the drift.

| | |
|---|---|
| Scenes | `docs/site/shots/<section>.toml`, one file per docs section (`start`, `interface`, `config`, `proxy`, `requests`, `analysis`, `tools`) |
| Output | `docs/site/assets/shots/<shot>.svg` (committed) |
| Regenerate everything | `make docs-screenshots` |
| Code | `crates/hexe-tui/src/docs_shots/` |

## Running

```sh
make docs-screenshots                       # build hexe, render every scene
make docs-screenshots HEXE_BIN=/path/hexe   # use a binary you already built
make docs-screenshots ONLY="recast help"    # only these scenes
```

or the command itself (hidden: it is not in `hexe --help`):

```sh
hexe docs-shots --scenes <FILE> --out <DIR> [--only <NAME>]... [--text]
```

| Flag | Meaning |
|---|---|
| `--scenes <FILE>` | The scene file (required). |
| `--out <DIR>` | Where the SVGs go; created if missing (required). |
| `--only <NAME>` | Run only the scene with this `name`. Repeatable. An unknown name is an error that lists the names. |
| `--text` | Also write each shot's screen as plain text, `<shot>.txt`, next to the SVG. Use it while writing a scene; do not commit the `.txt` files. |

One line is printed per scene (`ok    <scene> (<files>)` or `FAIL  <scene>`),
then a summary. The exit code is `0` only if every scene ran; a failure prints
`scene <name>: step <n> (<verb>): <why>` on stderr, with the screen as text
when a text was not found, the other scenes still run, and the exit code is
`1`. A scene file that does not parse stops the run before any scene (also
exit code `1`).

To run **one scene** while you write it:

```sh
target/debug/hexe docs-shots --scenes docs/site/shots/proxy.toml \
    --out /tmp/shots --only recast --text
cat /tmp/shots/recast.txt
```

## What a TUI scene runs

The real app, on the bundled **example project** (what `hexe --example`
opens): a demo shop on loopback and a recorded session of 20 requests. Every
key and click goes through the app's own input path (keymap → action → state
→ render), against a real engine. Each scene starts from scratch:

- a fresh example project in a throwaway data directory, deleted afterwards;
- the **default** config, keymap and dark theme in truecolor; your own config
  and data directories are never read (the command runs with `HOME` pointing
  at a temporary directory);
- the lens shell at the scene's size, keys reported as a kitty-protocol
  terminal reports them, the mouse on;
- no first-run walkthrough, no first-start question, and (unless `tips =
  true`) no live tips or first-visit tours: the scene's config holds the single
  line `[tutorial] mode = "off"`;
- the steps begin once the example session is fully recorded (all 20 rows are
  recorded, the newest selected at the top of Traffic) and the scanner's checks are loaded. You
  never wait for that yourself.

Only example-project data can appear in a shot.

## The scene file

A TOML file with one `[[scene]]` table per scene. Unknown keys are errors.

```toml
# Optional: the size of every TUI scene that sets none. Default [120, 36].
size = [120, 36]

[[scene]]
name = "recast"            # required; the final shot is recast.svg
size = [120, 36]           # optional: [columns, rows]
tutorial = false           # optional: start the tutorial (see below)
tips = false               # optional: keep live tips and first-visit tours
steps = [
  { keys = "g j j j j j j j j j j j j j" },
  { keys = "ctrl+r" },
  { wait_for = "Sent to Recast" },
  { keys = "ctrl+g r" },
  { wait_for = "[ Cast ]" },
]
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `name` | string | required | Letters, digits, `.`, `_`, `-`. Names the scene (for `--only`) and its final shot. |
| `size` | `[columns, rows]` | `[120, 36]` (or the file's `size`) | The terminal size: columns 20–400, rows 5–400. |
| `tutorial` | bool | `false` | Start the tutorial as soon as the session is recorded (as *Start the tutorial* does). The first card is on screen when the steps begin. |
| `tips` | bool | `false`; `true` when `tutorial = true` | `true` leaves `[tutorial] mode` at its default, so live tips and first-visit tours appear as for a new user. |
| `steps` | array of steps | `[]` | What to do, in order. |

**Shots.** A scene with no `shot` step takes one shot at the end, named after
the scene. A scene with `shot` steps takes exactly those and none at the end,
so one run gives several stills in sequence (`flow-1`, `flow-2`, …). A shot
name is written once per file: using one twice is an error.

### Steps

A step is an inline table with exactly **one verb** and the modifiers that
verb takes. Inline tables stay on one line (TOML); put one step per line.

| Step | Modifiers | What it does |
|---|---|---|
| `{ keys = "ctrl+g t j j enter" }` | | Presses the chords, in order. Key-script syntax, below. |
| `{ type = "GET /admin" }` | | Types the text character by character (`\n` is Enter, `\t` is Tab). Each character still goes through the keymap, exactly as typing does: use it in a text field. |
| `{ paste = "a=1&b=2" }` | | A bracketed paste of the text. |
| `{ click = "Cast" }` | `nth`, `dx`, `dy`, `count` | A left click on a visible text (see *Targets*). `count = 2` is a double click, `3` a triple click. |
| `{ click = [10, 4] }` | `count` | A left click on the cell at column 10, row 4 (0-based from the top-left corner). |
| `{ right_click = "/admin" }` | `nth`, `dx`, `dy` | A right click (context menu). Takes a cell too. |
| `{ hover = "raw" }` | `nth`, `dx`, `dy` | Moves the pointer there, no button. Takes a cell too. |
| `{ wheel = "Method", by = 5 }` | `by`, `nth`, `dx`, `dy` | Turns the wheel `by` notches with the pointer there: positive scrolls down, negative up. Default `by = 3`. Takes a cell too. |
| `{ drag = "Host:", to = "Firefox" }` | `to` (required), `nth`, `dx`, `dy`, `to_nth`, `to_dx`, `to_dy` | Presses the left button at the first target, moves cell by cell (along the row, then the column) to `to`, releases. Either end may be a cell. Both ends are looked up before the drag starts. |
| `{ resize = [100, 30] }` | | Resizes the terminal to `[columns, rows]`. |
| `{ wait = 300 }` | | Lets 300 ms of real time pass, applying whatever the engine reports meanwhile. At most 120000. Prefer `wait_for`. |
| `{ wait_for = "200 OK" }` | `timeout` | Waits until the screen contains the text. Fails the scene after `timeout` ms (default 10000). |
| `{ wait_gone = "Sending" }` | `timeout` | Waits until the screen no longer contains the text. Same `timeout`. |
| `{ tick = 6000 }` | | Moves the app's clock 6000 ms forward **without waiting**: toasts expire, timers fire. Use it to clear a toast before a shot. |
| `{ shot = "flow-1" }` | | Writes the screen as `flow-1.svg`. |

Modifiers on a step that does not take them, two verbs in one step, and a
step with no verb are errors.

### Key scripts

`keys` is the syntax of `keymap.toml`, chords separated by spaces:

- a chord is zero or more modifiers and a key, joined with `+`:
  `ctrl+g`, `alt+i`, `ctrl+shift+p`, `shift+tab`;
- modifiers: `ctrl`, `alt`, `shift`, `super`;
- keys: a character (`j`, `?`, `/`, `.`), or `enter`, `esc`, `tab`,
  `backtab`, `space`, `backspace`, `delete`, `insert`, `up`, `down`, `left`,
  `right`, `home`, `end`, `pageup` (`pgup`), `pagedown` (`pgdn`), `menu`,
  `f1` … `f12`;
- an uppercase letter is the shifted key: `G` is `shift+g`.

A token the keymap parser rejects is an error when the file is read, with the
token in the message. Keys are delivered as a kitty-protocol terminal reports
them, so chords such as `ctrl+shift+p` and `ctrl+i` are themselves (not
`ctrl+p` or Tab). A space cannot be written inside `keys`: it is the `space`
key, and literal text goes in `type`.

### Targets: a text or a cell

Pointer steps take either a cell, `[column, row]`, or a **text**. A text
target is the first cell of the first place that text appears on screen,
reading row by row from the top; the text must be on one row.

- `nth = 2` picks the second occurrence (default 1).
- `dx = 3`, `dy = 1` move the point 3 cells right and 1 row down from the
  text's first cell (negative: left, up). Use them to click *next to* a label,
  or inside a button whose first cell is its bracket.
- For `drag`, the end point has its own `to_nth`, `to_dx`, `to_dy`.

`nth`, `dx` and `dy` go with a text, not with a cell. A text that is not on
screen fails the step, and the error prints the whole screen, so you see what
was there.

Prefer texts to cells: a text target survives a layout change, a cell does
not. Pick a text that is unique on the screen (`"[ Cast ]"` rather than
`"Cast"`), or count with `nth`.

### Time, toasts and waiting

- After every step the scene applies the engine's answers until it has been
  quiet for 40 ms (at most 1 s). Anything slower (a request sent, an attack
  running, a lens loading) needs a `wait_for` on a text that proves it is
  done.
- Before every shot the scene waits until the engine has been quiet for
  250 ms (at most 5 s), so a shot is never taken mid-update.
- The app's clock is the real clock plus what the scene adds: each pointer
  step adds one second (two clicks are never a double click; a status-line
  button has always settled), and `tick` adds what it says. A toast stays a
  few seconds: `{ tick = 6000 }` before a shot removes it, no `tick` keeps it.
- A dialog that asks before something destructive ignores keys for a moment
  after it opens. If a key right after such a dialog does nothing, put
  `{ tick = 1000 }` before it.

## Command scenes

A scene with `command` or `sh` runs a command and draws what it printed
(stdout and stderr, in the order written) as a terminal, in the same palette,
under a prompt line. It does not start the app or the example project, so
other repositories use it for their own CLI output.

```toml
[[scene]]
name = "hexe-help"
command = ["{hexe}", "--help"]     # argv, run directly
display = "hexe --help"            # what the prompt line shows
env = { HOME = "/home/you" }
cols = 84

[[scene]]
name = "coven-status"
sh = "cargo run -q -p coven -- status | head -20"   # a line for sh -c
cwd = "../../.."                                     # relative to this file
display = "coven status"
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `name` | string | required | The shot is `<name>.svg`. |
| `command` | array of strings | | The program and its arguments, run directly (no shell). Give this or `sh`. |
| `sh` | string | | A command line for `sh -c` (pipes, redirections). |
| `cwd` | path | the scene file's directory | The working directory; a relative path is relative to the scene file. |
| `display` | string | what runs | The command text shown after the prompt. Set it to hide paths and flags the reader does not need. Default: the `command` (arguments quoted where a shell would need it) or the `sh` line. |
| `prompt` | string | `"$ "` | The prompt before the command text. |
| `env` | table of strings | `{}` | Variables set for the command; an empty value removes the variable. The command otherwise runs in the environment `hexe docs-shots` was started in. |
| `cols` | integer | `100` | The width in columns (20–400), one blank column on each side included. Longer lines wrap. |
| `max_rows` | integer | all the output | The most rows drawn (3–400), blank top and bottom rows included. The rest is cut and the last row says `… N more lines`. |
| `exit` | integer | `0` | The exit code the command must end with; any other fails the scene and prints the end of its output. |
| `timeout` | integer (ms) | `60000` | The scene fails if the command runs longer. |

`{hexe}` in `command` or `sh` stands for the running `hexe` binary (the one
executing `docs-shots`) and is shown as `hexe` in the default `display`.

Output handling: SGR colours and attributes are drawn (the 16 ANSI colours in
the theme's own red, green, yellow, blue, magenta and cyan; 256-colour and RGB
as they are; bold, dim, italic, underline, reverse, strike-through). Carriage
returns, backspaces, tabs (every 8 columns) and erase-in-line are applied, so
a progress line shows its final state. Every other escape sequence (cursor
movement, titles, hyperlinks) is dropped. At most 4 MiB of output is read.

Make the output deterministic yourself: pin `HOME` and the like with `env`,
avoid timestamps, cut variable parts with `sh` (`| head`, `| sed`).

## The SVG

Each file is a plain SVG, no script, no external resource:

- a fixed cell grid, 9×19 px per cell (a 120×36 screen is 1080×684), with a
  `viewBox`, so it scales to any width (`<img src="…svg" style="width:100%">`);
- the theme's real colours (the default dark palette);
- text in `'JetBrains Mono','DejaVu Sans Mono','Cascadia Mono',Menlo,Consolas,
  monospace`, every run fitted to its cells (`textLength`), so another
  monospace font does not shift anything;
- borders, rails, bars and block characters are drawn as shapes, not glyphs:
  no gaps between cells in any font;
- the text cursor, where the app shows one, as a thin bar.

## Writing a scene: tips

**See the screen as text.** Run your scene with `--text` and read
`<shot>.txt`: it is exactly what is on screen, so it is where you find the
texts to click and to wait for. A failing `wait_for`, `click`, … prints the
same text with the error.

**Build a scene step by step.** Start with only the first steps, look at the
`.txt`, add the next steps. A scene takes about two seconds to run.

**Rows of the example session.** Traffic lists the newest row first and
opens with it (#20) selected; the `assets` chip hides #3 (`site.css`). `g`
goes to the top row (#20) and each `j` one row down (one id older), so row
`N` from 4 to 20 is `g` and `20 − N` × `j`: `"g j j j j j j j j j j j j j"`
selects row 7. `G` goes to the bottom row (#1); `G k` is #2.

| # | Request | Status | # | Request | Status |
|---|---|---|---|---|---|
| 1 | `GET /` | 200 | 11 | `POST /api/v1/cart` | 201 |
| 2 | `GET /static/app.js` | 200 | 12 | `GET /api/v1/export?fmt=csv&from=…` | 500 |
| 3 | `GET /static/site.css` | 200 | 13 | `GET /admin` | 401 |
| 4 | `POST /login` | 302 | 14 | `GET /search?q=%3Cscript%3E&sort=price` | 200 |
| 5 | `GET /account` | 200 | 15 | `PUT /api/v1/users/42` | 200 |
| 6 | `GET /search?q=hexe&sort=name&page=1` | 200 | 16 | `DELETE /api/v1/users/42` | 200 |
| 7 | `GET /api/v1/users/42` | 200 | 17 | `GET /favicon.ico` | 404 |
| 8 | `GET /api/v1/users/1` | 403 | 18 | `GET /api/v1/orders` | 200 |
| 9 | `GET /api/v1/users/9001` | 404 | 19 | `GET /account` | 200 |
| 10 | `GET /api/v1/orders` | 200 | 20 | `GET /search?q=shoes&sort=name&page=2` | 200 |

**Waiting for the example session.** You do not: steps start after all 20
rows are recorded. If the session cannot be recorded (the demo shop did not
start) the scene fails at `start` and says why.

**Getting around.**

| To reach | Steps |
|---|---|
| A lens | `{ keys = "ctrl+g t" }` Traffic, `h` Held, `m` Map, `f` Findings, `s` Signals (Oracle), `j` Jobs, `a` Apprentice |
| A tool | `{ keys = "ctrl+g r" }` Recast, `i` Ritual, `u` Transmuter, `c` Scry, `e` Settings, `x` Extensions |
| The navigation menu itself | `{ keys = "ctrl+g" }` |
| The Space menu | `{ keys = "space" }` in a list (`alt+;` anywhere) |
| The command palette | `{ keys = "ctrl+shift+p" }`, then `{ type = "words of the action" }`, then `{ keys = "enter" }`: reaches every action, also those without a key (`Go to Scanner`, `Send response to Scry`) |
| The help overlay | `{ keys = "?" }` |
| An exchange full width | `{ keys = "enter" }` on a Traffic row; `esc` goes back |
| Recast with a request | `{ keys = "ctrl+r" }` on a row sends it, `{ keys = "ctrl+g r" }` goes there, `{ keys = "ctrl+space" }` casts |
| Ritual with a request | `{ keys = "alt+i" }` on a row, `{ keys = "ctrl+g i" }`, `{ keys = "ctrl+shift+u" }` marks every parameter |
| Insertion points | `{ keys = "f9" }` in an open request; `tab` next point, `enter` the checks menu |
| Intercept on / off | `{ keys = "ctrl+t" }` |
| The tutorial | `tutorial = true` on the scene; `{ keys = "enter" }` is *Next* on a card |

In a menu use `down` / `up` and `enter` (letters there are shortcuts of the
rows).

**After every action, wait for its proof.** `ctrl+r` → `{ wait_for = "Sent
to Recast" }`; a cast → `{ wait_for = "attempts 1" }`; an attack → `{ wait_for
= "finished", timeout = 30000 }`. A shot taken without the wait may show the
screen before the answer.

**Keep shots clean.** Add `{ tick = 6000 }` before the shot to drop a toast
you do not want. Do not move the pointer over the screen just before a shot
unless you want the hover highlight.

## What changes between runs

The pictures are the same from run to run except for what the app really
shows differently each time:

- **the time of day** of the recorded requests (`#7 · proxy · 01:22:10 UTC`
  in an exchange's title, `Seen` and import dates in Map) and anything else
  stamped "now"; times are shown in UTC;
- **today's date**, which the New project box offers as the name;
- **durations** measured in milliseconds (`Response · 418 B · 1 ms`, the
  `Time` column of Ritual results);
- the **folder name of the temporary project** (a timestamp and a random
  suffix), which the help overlay shows in its header;
- the **ports**, only if they are taken: the demo shop wants `127.0.0.1:9000`
  and the proxy `127.0.0.1:8080`, and each takes the next free port if another
  program holds it. Free the ports before regenerating, or the pictures show
  other numbers.

Avoid these in a shot where you can (pick a screen that does not show a
clock), and expect a diff in those places when you regenerate.

## Adding a screenshot to the docs

1. Add a `[[scene]]` to the scene file of your section (or a `shot` step to a flow).
2. Run it alone with `--text` until the `.txt` shows what you want.
3. `make docs-screenshots`, look at the SVG in a browser.
4. Commit the scene and the SVG together; reference the SVG from the page as
   `assets/shots/<shot>.svg`.

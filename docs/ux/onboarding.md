# First-run walkthrough (J3)

A four-step overlay that gets a new user from "installed" to "my browser's
HTTPS goes through hexe", without hexe touching anything outside itself.
Code: `crates/hexe-tui/src/onboarding.rs` (state, content, input) and
`crates/hexe-tui/src/ui/onboarding.rs` (drawing).

## 1. When it shows

> **[FIRSTRUN, user decision 2026-12-22] The order since 0.4.2.** (1) the
> authorized-use statement, (2) **Your setup** (`first-run.md`: one card with
> the terminal, the colours, eye candy and the scanner's passive, active and
> intrusive checks), (3) the tutorial question, (4) the certificate and proxy
> steps as below. **Your terminal (§6) and Your colours (§7) no longer open by
> themselves**: they are the first two rows of Your setup, open from there
> (and come back to it), and are reopened later with `terminal.choose` and
> `theme.choose` exactly as §6.4 and §7 say. Accepting Your setup writes
> `[startup] terminal_seen` too (the detected terminal is taken as it
> stands). The cards themselves are unchanged; what §6.3 and §7 say about
> "the first start" (`first_start`, `[ Skip ]`, `Terminal │ first start`)
> describes a state the chain no longer reaches and the code keeps for
> tests. The note below is the order before 0.4.2.

> **[Q9, Q6-spec, 2026-11-18; Your colours 2026-11-28] Order at first start.**
> (1) the authorized-use statement (this walkthrough's step 1), (2) **Your
> terminal** (§6: HEXE shows the environment it detected, the user can pick
> another), (3) **Your colours** (§7: palette and accent, previewed live), (4)
> the tutorial question (`tour.md` §3), (5) the certificate and proxy steps
> (steps 2 to 4 below) for *Live tips only* and *No tutorial*; for *Full tutorial* the
> tutorial's last card offers them (`[ Set up my own browser ]`, after
> `[ Open HEXE's browser ]`: playtest B4). Everything else in
> this file is as built; the walkthrough overlay is suspended after step 1 and
> resumed at step 2 where §6 and the question allow.

- **At start, once.** After the project is chosen: the startup prompt
  (`projects.md` §11) runs first, then the app opens with the walkthrough
  over it. It shows while `[startup] walkthrough_seen` is `false`.
- **Not for `--temp` runs** (decision): `--temp` is the throwaway start,
  often scripted or a quick look; a modal there gets in the way. Picking
  *Temporary project* in the startup prompt *does* show it (that is the
  first row a new user presses `Enter` on).
- **Not without a config directory**: "seen" could not be remembered, and
  the walkthrough would come back at every start.
- **Reopen** any time: the palette's *First-run walkthrough: trust the CA,
  set up the proxy* (`app.walkthrough`, no default key), or the help
  overlay's *Getting started* row (a click). A reopen starts at step 1,
  already acknowledged.

"Seen" means **acknowledged**: the write happens when the statement is
acknowledged (step 1), not when the overlay closes, so a crash or quit in
step 2 does not bring the statement back. Closing before acknowledging
(`Esc`) toasts `Walkthrough closed · it shows again next start`. The
write is `[startup] walkthrough_seen = true` through the J5 writer (the
one config write queue: comments kept, atomic, off the UI thread). If the
acknowledgement comes before the engine is up, the write waits for it. A
failed write toasts `Walkthrough not remembered · <reason>`.

## 2. Layout (80×24)

Body rows only (tab bar and status bar stay), at most 84×26, centred;
below 60×16 it takes the whole screen. Step strip on the first row, the
body under it (scrolls when it does not fit: `↓ n more` in the bottom
border), the buttons on the last row: `[ ◂ Back ]` left; `[ Copy … ]`
and the primary button right.

```
┏ First-run walkthrough · 2 of 4 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ 1 Authorized use  ›  2 Trust the CA  ›  3 Proxy settings  ›  4 Check         ┃
┃                                                                              ┃
┃ CA file     /home/me/.local/state/hexe/ca/hexe-ca-cert.pem                   ┃
┃ System-wide: every user and tool on this machine trusts it. Remove it after  ┃
┃ testing.                                                                     ┃
┃                                                                              ┃
┃ [Firefox] [Chrome (Linux)] [Debian/Ubuntu] [Fedora/Arch] [macOS] [Windows]   ┃
┃                                                                              ┃
┃ The system store serves curl, wget, Python and most command-line tools;      ┃
┃ Firefox and Chrome on Linux do not read it.                                  ┃
┃   $ sudo cp /home/me/.local/state/hexe/ca/hexe-ca-cert.pem                   ┃
┃     /usr/local/share/ca-certificates/hexe-ca.crt                             ┃
┃   $ sudo update-ca-certificates                                              ┃
┃ Undo: sudo rm /usr/local/share/ca-certificates/hexe-ca.crt, then sudo        ┃
┃ update-ca-certificates --fresh                                               ┃
┃                                                                              ┃
┃ [ ◂ Back ]                                     [ Copy commands ]  [ Next ▸ ] ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ Tab platform · c copy · Enter next · Esc close ┛
```

Platform chips are drawn as buttons (`[Firefox]`, the shown one filled
like a selected dialog button). The bottom border names the step's keys:
step 1 `Enter I understand · Esc: ask again next start`, step 2 `Tab
platform · c copy · Enter next · Esc close`, step 4 `Enter done · Esc
close`.

Every step and platform fits 80×24 without scrolling (tested).

## 3. Steps

1. **Authorized use.** What hexe does, the permission statement (own or
   written permission; you are responsible), and that hexe never changes
   a trust store or proxy setting. Primary `[ I understand ]` (`Enter`).
   Steps 2–4 are dimmed and unreachable until then. On a reopen the step
   ends `✓ You acknowledged this statement`.
2. **Trust the CA.** The CA file (absolute path, never cut), the tab's
   caution (who trusts it, and *remove it after testing*: Firefox, only
   a profile kept for testing; Chrome on Linux, the NSS database is
   shared by every Chrome profile; Debian/Fedora, system-wide; macOS and
   Windows, user-wide), then platform tabs: Firefox (its
   own store: the Settings path, and NSS `certutil` into a profile),
   Chrome (Linux) (`~/.pki/nssdb`), Debian/Ubuntu (`update-ca-certificates`),
   Fedora/Arch (`trust anchor --store`), macOS (`security
   add-trusted-cert` into the login keychain), Windows (PowerShell
   `Import-Certificate` into `CurrentUser\Root`, `certutil -user` in
   cmd). Every tab has an undo line: `certutil -D -n 'hexe CA'` for the
   NSS ones, `Remove-Item` by the file's thumbprint (`Get-PfxCertificate`,
   path quoted with `ps_quote`) on Windows. Commands are drawn
   exactly (wrapped, never cut; hidden characters as escapes), the path
   quoted for the tab's shell: POSIX/fish runs in single quotes with `'`
   and `\` escaped outside them; PowerShell single quotes (no `$(…)` or
   backtick expansion) with `'` and `‘ ’ ‚ ‛` doubled; the cmd.exe line
   is left out for a path with `%`, `!` or `"`. A CA path with control
   characters is never put on a command line (the tab names `hexe-ca.pem`
   instead), and a path starting with `-` gets `./`. Tabs for another OS name `hexe-ca.pem`, the file
   `http://hexe/cert` downloads there. The first tab is this OS's
   (Firefox on Linux). `[ Copy commands ]` copies the tab's commands, one
   per line. **hexe never runs them.**
3. **Proxy settings.** `HTTP proxy 127.0.0.1 · port 8080` (a wildcard
   listener is shown as loopback, with a note), Firefox's manual proxy
   path, a Chromium command (address shell-quoted, its own profile under
   `$HOME/.cache/hexe-chromium`, never a shared `/tmp` path), and
   `http://hexe/cert` to download the CA through the proxy, or the file
   from step 2. `[ Copy proxy address ]`.
   **HEXE's own browser first (playtest B4, user decision 2026-12-13).**
   Steps 2 and 3 open with one line, `HEXE's own browser needs no setup:
   b opens it. Or set up your own:`, and carry a button
   `[ Open HEXE's browser ]` (left of the step's Copy button). `b` or the
   button closes the walkthrough and runs `browser.launch` (its confirm
   dialog follows, `browser.md`); the walkthrough is reopened from help or
   the palette. When HEXE found no browser it can start, the line is a
   note instead, `HEXE's own browser is not available here (<why>). Set up
   your own browser:`, the button is not drawn and `b` does nothing: the
   manual setup leads. Step 1 never offers it (nothing is offered before
   the statement is acknowledged) and step 4 only checks.
4. **Check.** Passive: three status rows from what the proxy reported
   this session. hexe makes no connection of its own.
   - `Proxy`: `✓ listening on …` / `… starting on …` / `✗ stopped (why) ·
     palette: Restart proxy`.
   - `Browser`: `… Waiting for your browser…` until the first request
     through the proxy (history row from the proxy, or a held request),
     then `✓ first request seen · <host>`.
   - `HTTPS`: `… Waiting for an https:// page`, `✓ decrypted · <host> ·
     the CA is trusted`, or `✗ a client refused hexe's certificate (N
     times) · trust the CA (step 2)` when client TLS handshakes failed
     since the last HTTPS request.
   - While no request was seen: `Nothing yet? Check the browser's proxy
     settings (step 3).`
   Primary `[ Done ]`.

## 4. Input

All through `Action`s (rule 3); the overlay reads the bare `[global]`
keys, like a dialog.

| Key | Does |
|---|---|
| `Enter` | primary button (I understand / Next / Done) |
| `→` / `←` (`Backspace`) | next / previous step (`→` never acknowledges, never closes) |
| `1`–`4` | go to a step (after the acknowledgement) |
| `Tab` / `Shift+Tab` | next / previous platform (step 2) |
| `c`, `Ctrl+C` | Copy |
| `b` | open HEXE's own browser instead (steps 2 and 3, when one can be started; playtest B4) |
| `↑` `↓` `PgUp` `PgDn` `Home` `End`, wheel | scroll the body |
| `Esc` | close |
| `Ctrl+P`, `Ctrl+Q` | palette, quit (close it first) |

Mouse: the step strip (reachable steps), platform chips and the buttons
are buttons (hover lights them); `[ I understand ]` and `[ Done ]` fire on
release. A click outside does nothing (a stray click must not lose the
walkthrough).

## 5. Open questions

1. Detect "CA downloaded" (`http://hexe/cert` served) as a fourth Check
   row: needs an engine event for the landing page.
2. A default key for `app.walkthrough` (none now; the no-ALT remap is
   still settling).

## 6. Your terminal (Q9, specified 2026-11-18; built)

> **As built (Q9).** Code: `terminal/profile.rs` (pure detection over an
> injected environment snapshot, the profiles, precedence),
> `onboarding/terminal.rs` (the step's state), `ui/onboarding/terminal.rs`
> (drawing), `onboarding/terminal_app.rs` (order, writes, help note).
> Differences from the text below: **screen** is a third multiplexer (`STY`,
> or a `TERM` starting `screen` without `TMUX`; `TMUX` is read as well, so
> eight new plain reads in all, still no query); the boxes are exclusive
> (one multiplexer); a ticked box's note (`tmux may hide some keys and
> pictures`) has its own row under the "This sets" line; the profile's
> iTerm2/half-block picture hint and colour depth apply only to `auto`
> values; the keyboard push stays probe-only (the profile never enables or
> suppresses it). **A chosen iTerm2/WezTerm never turns OSC 1337 pictures
> on blind (QA-1702):** they need the terminal's own variable
> (`TERM_PROGRAM=iTerm.app|WezTerm`, `LC_TERMINAL=iTerm2` or `WEZTERM_PANE`;
> `WEZTERM_PANE` is a ninth plain read), never with `TERM=linux` or inside
> tmux/zellij/screen; otherwise pictures stay half blocks (or what the probe
> confirmed) and a toast says so once: `Your terminal did not confirm iTerm2
> pictures · not sending them · {terminal.choose} changes it`. Settings ›
> Display has the `[ Choose your terminal… ]` button row under `Inside`
> (click or `Enter` runs `terminal.choose`). **Not built:** the status line
> still reads `Proxy › Terminal │ first start` and `{nav.cancel} keep auto`
> (its owner file was being edited in parallel; follow-up).

A first-start step where HEXE shows **the environment it thinks the user is in,
preselected**, and the user can choose another. The user's words: "upon 1st
start the user should be able to choose their TUI environment (kitty, etc) but
HEXE should show the one it thinks is the right one." It is the second step of
the first start (§1) and has its own checklist item, **Q9**.

### 6.1 What can be told apart today, and what only the user can say

HEXE already reads `TERM`, `TERM_PROGRAM`, `LC_TERMINAL` and `COLORTERM`
(`render_view/graphics.rs`, `theme/detect.rs`, `app.rs` `macos_terminal`), and
at startup asks the terminal the kitty keyboard question, the background colour
(OSC 11), the kitty graphics query, Sixel in the device attributes and the cell
size (`probe_queries`, `theme.md` §2). Q9 adds a handful of **plain environment
reads** (no new probe, no I/O): `VTE_VERSION`, `KONSOLE_VERSION`, `WT_SESSION`,
`XTERM_VERSION`, `KITTY_WINDOW_ID`, `ZELLIJ`. A variable can be missing (a remote
login forwards `TERM` but usually not `TERM_PROGRAM`), so detection is
**evidence, not proof**, and the row says which evidence it used.

| Environment | Told apart by | Status |
|---|---|---|
| kitty | `TERM=xterm-kitty` or `KITTY_WINDOW_ID`; the kitty keyboard query answers | `TERM` read today; the match and `KITTY_WINDOW_ID` are new |
| WezTerm | `TERM_PROGRAM=WezTerm` | read today (graphics list) |
| Ghostty | `TERM_PROGRAM=ghostty` or `TERM=xterm-ghostty` | strings read today; the match is new |
| Alacritty | `TERM=alacritty` (or `TERM_PROGRAM=Alacritty`) | strings read today; the match is new |
| foot | `TERM=foot` or `foot-extra` | strings read today; the match is new |
| iTerm2 | `TERM_PROGRAM=iTerm.app` or `LC_TERMINAL=iTerm2` | read today (graphics, macOS note) |
| Terminal.app | `TERM_PROGRAM=Apple_Terminal` | read today (macOS note) |
| Windows Terminal | `WT_SESSION` | **new read** (also forwarded into WSL) |
| GNOME Terminal / VTE | `VTE_VERSION` | **new read** (other VTE terminals match too; labelled `GNOME / VTE`) |
| Konsole | `KONSOLE_VERSION`; `HEXE_KEYS=csi-u` for HEXE's own profile | **new read** |
| xterm | `XTERM_VERSION` | **new read** |
| Linux console | `TERM=linux` | read today (plain glyphs) |
| **inside tmux** (a modifier, not an environment) | `TERM` starting `tmux`, or `TERM_PROGRAM=tmux` | detected today (`GraphicsEnv::tmux`) |
| **inside zellij** (a modifier) | `ZELLIJ` set | **new read** |
| Other | nothing above matches | the preselected row when HEXE cannot tell |

**User-chosen only** (HEXE cannot tell them apart, so it never claims them):
terminals that report a borrowed `TERM` (`xterm-256color` is shared by VTE,
Konsole, Windows Terminal and xterm; only their own variables separate them), any
terminal reached over a remote login without forwarded variables (then `TERM` is
all there is), terminals not on this list (rio, Tabby, Warp, the VS Code terminal,
mintty and so on are `Other`; the Render picker already knows some of them for
pixels), and **what the user is actually typing on** (a keyboard that needs `Fn`
for the F-keys, an Option key that is not Meta). Those are the lines of text under
the list, not rows.

### 6.2 What the choice changes, and what it never changes

An environment is a **profile**: defaults for things the app already decides from
detection.

| The profile sets | Where it lands | Examples |
|---|---|---|
| which chords count as deliverable, so which one a hint or placeholder shows **first** | the labeler (`keybindings.md` §3, the live-key rule `tour.md` §6.3) | a terminal without the kitty keyboard protocol sends `ctrl+shift+letter` as `ctrl+letter`: the fallback chord is shown first |
| the kitty keyboard protocol expectation | the startup push (still gated by the probe, below) | kitty, WezTerm, Ghostty, foot, recent Alacritty, iTerm2 (when enabled) expect it; Terminal.app, GNOME/VTE, Konsole before 26.08, xterm, Linux console do not |
| the graphics protocol suggested for Render | `[render] protocol = "auto"` | kitty: kitty; WezTerm and iTerm2: iTerm2; foot, a Sixel-built xterm, and Konsole or Windows Terminal where the probe confirms: Sixel; everything else: half blocks |
| the glyph set | `[ui] glyphs = "auto"` | Linux console: plain; the rest: Unicode |
| the colour depth | `[ui] color = "auto"` | kitty, WezTerm, Ghostty, Alacritty, foot, iTerm2, Windows Terminal, GNOME, Konsole: truecolor; xterm and Terminal.app: 256; Linux console: 16 |
| the Option-as-Meta note | help (`help.rs`) | Terminal.app, iTerm2 and any macOS terminal |
| **known multiplexer grabs** (the modifier) | the labeler and one note | **zellij**: its default unlocked mode takes `Ctrl+G` (lock), `Ctrl+P`, `Ctrl+T`, `Ctrl+N`, `Ctrl+H`, `Ctrl+S`, `Ctrl+O` and `Ctrl+Q` before HEXE sees them (verify the list against the zellij version at build); HEXE shows the next deliverable chord of an action first and the note `zellij takes some Ctrl keys · lock it or use the palette`. **tmux**: its prefix; keys only reach HEXE with its `extended-keys` set; pictures need `allow-passthrough`, which HEXE never turns on itself |

**What it never changes:** the keymap itself (`keymap.toml` keeps every binding;
the profile only reorders which chord is *shown first* and warns), the bytes of
anything HEXE sends, scope, the proxy, or any setting outside the `[ui]` and
`[render]` defaults. It makes **no** network request and starts nothing.

**Precedence (decided, Q9): an explicit setting beats the profile, the profile
beats auto-detection, and a definite probe answer still decides what is unsafe to
guess.**

1. An explicit key (`[ui] color`, `[ui] glyphs`, `[render] protocol`, a chord in
   `keymap.toml`) always wins over the profile: the user already said it.
2. `[ui] terminal = "<id>"` (an explicit choice) wins over detection: the user
   knows better than a guess, and it is the only way to correct a wrong guess (a
   terminal that lies in `TERM`, a multiplexer on a remote login).
   `terminal = "auto"` follows detection and the probe.
3. **The probe is fact and keeps the last word on the keyboard protocol and on
   pictures.** Pushing the kitty keyboard flags at a terminal that did not answer
   is not safe, so the push stays probe-gated whatever was chosen. When the choice
   and the probe disagree (the user chose *kitty*, the terminal did not answer
   the keyboard query, for instance inside tmux), the choice does not pretend:
   HEXE keeps the fallback chords first and says so once, `Your terminal did not
   confirm the kitty keyboard protocol · showing alternate keys first ·
   {terminal.choose} changes it`.

*Reason:* a stated choice must not be overridden by a guess; but a guess about
what the terminal *can do* must not become something HEXE sends it blind.

**Konsole (KONSOLE, 2026-12-22): the terminal HEXE documents and tests as its
reference, through HEXE's own profile.** Stock Konsole before 26.08 answers no
keyboard query, so its row keeps the fallback chords. In HEXE's profile the key
table sends the kitty-only chords as `CSI … u` and the environment holds
`HEXE_KEYS=csi-u` (a tenth plain read). `TerminalState::csi_u_keys` then counts
those chords as deliverable, without pushing any flags, only when Konsole is the
one terminal the environment points at and no multiplexer is in effect: the
variable is inherited by a terminal opened from that window. The labeler puts
the chords Konsole's default shortcuts take last, marked `(konsole)`
(`terminal::profile::konsole_grabs`), unless `HEXE_LAUNCHED=1`. From 26.08 the
probe answers and nothing here is needed for the keys.

*Hook wanted in the step (not built; the step is being reworked):* on the
Konsole row, when `csi_u_keys()` is false and the probe said no, one line and a
button that runs `hexe konsole install`'s `apply` with a confirm that lists the
files, or names the command `hexe launch --term konsole`.

### 6.3 The step

A dialog over the app (the dialog component of the first question, `shell.md` §8;
the default button is `[ Use this ]`, which is harmless), shown **after the
startup probe has ended** (at most its 1 s cap), so the preselection already holds
the probe's answers; if an answer arrives late while the cursor has not moved, the
preselection updates.

```
┏ Your terminal ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ HEXE thinks this is kitty. Is that right? This only picks which keys and     ┃
┃ pictures to show first. Esc keeps auto.                                      ┃
┃▸ kitty            (detected · KITTY_WINDOW_ID)                               ┃
┃  WezTerm                                                                     ┃
┃  Ghostty                                                                     ┃
┃  Alacritty                                                                   ┃
┃  foot                                                                        ┃
┃  iTerm2                                                                      ┃
┃  Terminal.app                                                                ┃
┃  Windows Terminal                                                            ┃
┃  GNOME Terminal / VTE                                                        ┃
┃  Konsole                                                                     ┃
┃  xterm                                                                       ┃
┃  Linux console                                                               ┃
┃  Other                                                                       ┃
┃                                                                              ┃
┃ Also inside:  [x] tmux   [ ] zellij   [ ] screen                             ┃
┃ This sets: modified keys work · pictures: kitty · colour: truecolor          ┃
┃ tmux may hide some keys and pictures                                         ┃
┃ [ Use this ]  [ Skip ]                                                       ┃
┗ ↓ choose · Enter use · Esc skip (auto) ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

(Every key name above is the live keymap's: the border is `{nav.down} choose ·
{nav.confirm} use · {nav.cancel} skip (auto)`, the intro's last sentence
`{nav.cancel} keeps auto.`, left out when nothing is bound.)

- **Intro** (muted), whole sentences only: `HEXE thinks this is <name>. Is that
  right? This only picks which keys and pictures to show first. {esc} keeps
  auto.` When nothing matches: `HEXE could not tell which terminal this is. Pick
  yours, or choose Other if it isn't listed.` A reopen with `[ui] terminal` set:
  `Set to <name> (your choice). HEXE detected <name>.` plus the "only picks"
  sentence; the `{esc}` sentence is first-start only.
- **Rows.** One per environment of §6.1 (13) in that order; the **detected row
  is selected first and marked** in `text_muted`, honestly: `(detected ·
  <evidence>)` only for the terminal's own variable (`KITTY_WINDOW_ID`,
  `WT_SESSION`, `TERM_PROGRAM`, `LC_TERMINAL`, `VTE_VERSION`, …); a `TERM`-only
  match reads `(guess · TERM=…)`; `Other` reads `(best guess)` or `(best guess ·
  TERM_PROGRAM=…)`. Evidence is escaped (a hostile value draws no control
  character), capped at 64 characters per value and cut to the row.
- **The modifier line** (`Also inside:`) has three exclusive boxes, tmux, zellij
  and screen, pre-ticked from detection; each is a real checkbox (`[x]`/`[ ]`,
  `shell.md` §8.1) reachable by click or by `{focus.next}` then `{nav.confirm}`.
  A ticked box's note has its own muted row under "This sets": `tmux may hide
  some keys and pictures`, `zellij takes some Ctrl keys`, `screen may hide some
  keys and pictures`.
- **"This sets"** is one live line under the list for the highlighted row, built
  from §6.2 (keys · pictures · colour). It names capabilities, never a chord of
  its own, and takes the longest of three wordings that fits whole: `modified
  keys work · pictures: kitty · colour: truecolor`, `modified keys · kitty
  pictures · truecolor`, `keys · pictures · colour`. No line of the step is cut
  inside a word at any width from 60 to 200.
- **Keys** (placeholders; no chord is chosen here): `{nav.up}` / `{nav.down}`
  move, `{nav.confirm}` or `[ Use this ]` writes the choice, `{nav.cancel}` or
  `[ Skip ]` keeps `auto` (first start). Reopened with `terminal.choose`, the
  second button is `[ Use auto ]` and `{nav.cancel}` closes changing nothing
  (border `{nav.cancel} close`). **Mouse:** a click selects a row, a double
  click uses it, a click on a box ticks it, buttons fire on release, the wheel
  scrolls.
- **`{nav.cancel}`/skip keeps `auto`** and writes `[startup] terminal_seen = true`
  so the step does not return (detection runs at every start anyway, so nothing is
  lost); it writes **no** `[ui] terminal`. `[ Use this ]` on a row the user
  changed to writes `[ui] terminal = "<id>"` and `[ui] multiplexer =
  "<none|tmux|zellij>"`; accepting the detected row as it stands writes only
  `terminal_seen`, so it keeps following detection and a later change of terminal
  is picked up. Writes go through the J5 writer (comments kept, atomic, off the UI
  thread); a failed write toasts `Terminal choice not remembered · <reason>` and
  the step returns at the next start.
- **Sizes.** 80×24: the dialog above (80 × 22 with its frame, edge to edge
  like the walkthrough, so no pane border shows beside it; the rest of the
  screen is dimmed). At **60×16** it is 60 × 14 and the list scrolls inside it:
  a window of five rows around the cursor with `↑ n above · ↓ n more` in the
  bottom border (the key hints drop from the front to make room); the intro
  keeps its first two sentences on two muted lines, and the `Also inside` line,
  the "This sets" line, the note and the buttons stay. Below 60×16 the shared
  too-small state. At 200×60 the same 80-column dialog, centred.
- **Colour.** `surface` ground, thick `border_focus` frame, bold accent title;
  `(detected …)` `text_muted`; `▸` and the selection band as every list; boxes as
  §8.1. In 16 colours and `none`, `▸` and bold carry the cursor and `[x]` the
  tick: no state is colour-only (`shell.md` L6).
- **Status line:** `Terminal │ first start` and the live hints (`{nav.confirm}
  use · {nav.cancel} skip (auto)`); reopened, `Terminal` without `first start`.
  (As built the title follows how the step was opened, but the line still
  carries the tool prefix and `keep auto`; see the as-built note.)
- **Not shown** for `--temp` runs and a missing config directory (the rule of
  §1), and not when `[ui] terminal` is already set.

### 6.4 Config, Settings, reopening

- **`[ui] terminal = "auto" | "kitty" | "wezterm" | "ghostty" | "alacritty" |
  "foot" | "iterm2" | "terminal-app" | "windows-terminal" | "gnome" | "konsole" |
  "xterm" | "linux-console" | "other"`** (default `"auto"`) and **`[ui]
  multiplexer = "auto" | "none" | "tmux" | "zellij"`** (default `"auto"`).
  Validated (an unknown value warns and means `auto`), hot-reloaded (the labeler,
  glyphs, colour and the Render default re-resolve at once), documented in
  `docs/CONFIG.md`, and editable in **Settings › Display** as two enum rows
  `Terminal` and `Inside` whose help text names what the profile sets (§6.2).
  `[startup] terminal_seen` is the one-time memory, like `walkthrough_seen`.
- **Reopen** any time: the action `terminal.choose` (palette `Choose your
  terminal`, a Settings › Display row `Choose your terminal…`, help's *Getting
  started* row). It opens the same dialog with the current value selected and the
  detected row still marked; `[ Use this ]` writes `[ui] terminal`. **No default
  key is chosen** (user decision 2026-11-18, `keybindings.md` §3.11).
- Help's *Terminal* note shows what was detected, what the profile set and what
  was overridden, so "why does it show the fallback chord first" has an answer on
  screen.

### 6.5 Decisions [Q9]

1. **An explicit choice beats the profile default and detection; the probe keeps
   the keyboard-protocol push and picture capability** (§6.2).
2. **Skip keeps `auto`** and does not return; accepting the detected row writes
   nothing but the "seen" mark.
3. **Only what the code can evidence is claimed as detected;** the rest is user
   chosen (§6.1). Six plain environment reads, no new probe.
4. **tmux and zellij are boxes (a modifier)**, because they sit inside any
   terminal.
5. **Order:** authorized-use statement → Your terminal → tutorial question →
   certificate/proxy steps (the tutorial can then show the right keys).

### 6.6 Review checklist (Q9 answers)

1. Obvious what it is and what next? One question, the guess preselected and
   labelled, a line saying what it changes.
2. Keyboard = mouse? Rows, boxes and buttons are clickable; keys by placeholder.
3. Hidden? `terminal.choose`, Settings › Display and help reach it again.
4. Consistent? The dialog, checkbox, status-line and token vocabulary of the shell.
5. 80×24 / 60×16 / 200×60 / below minimum? §6.3.

## 7. Your colours (user decision 2026-11-28; built)

The first start asks for the user's colours once, right after Your terminal:
a palette and an accent ("primary colour", `theme.md` §6.7), previewed live
on the whole app behind the card. Code: `onboarding/colours.rs` (state,
input), `onboarding/colours_app.rs` (preview, write), `ui/onboarding/colours.rs`
(drawing).

**When.** Once, in the first-start chain (after the authorized-use statement
and Your terminal, before the tutorial question), when there is a config
directory to remember the answer in, no tutorial preview layer is active,
and the user has not set `[ui] theme`, `[ui] accent` or `theme.toml`'s
`inherits` yet. So never for `--temp` (no walkthrough), never in the example
project (it starts with the walkthrough seen). Nothing records that it was
shown: the chain itself happens once (the acknowledgement is what
`walkthrough_seen` remembers). Later: `theme.choose` (palette *Choose your
colours*, help's Getting started row, Settings › Display's `[ Choose your
colours… ]` under the `Accent` row); no default chord (`keybindings.md`
§3.11).

**The card** (the "Your terminal" widget and style, ≤ 80×22, fits 80×24 and
60×16; title `Your colours`; status line `Colours │ first start`):

```text
┏ Your colours ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ Pick a palette and an accent; the screen behind shows each choice. Nothing   ┃
┃ is saved until Use this. Settings › Display changes them later.              ┃
┃                                                                              ┃
┃ Palette                                                                      ┃
┃▸ Match my terminal   (detected: dark) follows your terminal's background     ┃
┃  Graphite            the dark workbench                                      ┃
┃  Graphite light      the same on a light background                          ┃
┃  Nightshade          violet-cast dark                                        ┃
┃  High contrast       white on black, strongest contrast                      ┃
┃  High contrast light black on white, strongest contrast                      ┃
┃                                                                              ┃
┃ Accent                                                                       ┃
┃ █ Default  █ Ember  █ Plum  █ Berry  █ Indigo  █ Teal  █ Moss  Custom…       ┃
┃                                                                              ┃
┃ [ Use this ]  [ Skip ]                                                       ┃
┗ ↑↓ palette · ←→ accent · Tab part · Enter use · Esc skip ━━━━━━━━━━━━━━━━━━━━┛
```

- **Palette rows**: `Match my terminal` (`auto`, marked `(detected: dark|light)`
  from the background probe, else `COLORFGBG`, else dark) and the five built-in
  palettes, each with a muted phrase. Preselected: Match my terminal.
- **Accent swatches**: `Default · Ember · Plum · Berry · Indigo · Teal · Moss ·
  Custom…`, each a block in its colour *for the previewed palette* plus its
  name; in 16 colours and `none` the block is left out and the name carries it.
  `Custom…` opens a hex field (`#rrggbb`, `rrggbb`, `#rgb`) with live
  validation: `type a colour, like #7d2a9a`, `! not a colour · #rrggbb`,
  `adjusted to #… for this palette` or `used as it is in this palette`.
- **One note line** (muted, or `warn` with `!`): `Your terminal shows 16 colours
  · palettes and accents differ only a little here`; `Colour is off (NO_COLOR) ·
  these apply when colour is on` (`[ui] color` when that is why); `! Close to
  <status> here · status colours may be harder to tell apart` (allowed).
- **Live preview.** Every change re-themes the whole app in the same frame
  (`[ui] theme` / `[ui] accent` applied in memory only); the screen behind is
  **not dimmed**, it is the preview. A config reload while the card is open
  keeps the preview. `Esc` / `[ Skip ]` (a reopen: `[ Cancel ]`) puts back the
  theme active when the card opened and writes nothing. `[ Use this ]` writes
  `[ui] theme` and `[ui] accent` through the J5 writer (atomic, comments kept,
  off the UI thread; held until the engine is up), toast `Colours set ·
  Settings › Display changes them`; a failed write toasts `Colours not
  remembered · <reason>`. A custom field with no colour refuses `Use` and says
  `! type a colour first`.
- **Keys** (live keymap, no literal chord in the copy): `↑`/`↓` (`nav.up` /
  `nav.down`) palette rows, `←`/`→` swatches, `Tab` parts and buttons, `Enter`
  use, `Esc` skip. The hex field reads `[text_input]`, so every printable key
  types there (`Enter` and `Tab` still use and move on). **Mouse**: a click on
  a row or swatch selects and previews, a double click on a row uses, the
  buttons fire on release, a click outside does nothing; hover per house rules.
- **Sizes.** 80×24: everything; 60×16: the swatches wrap to two lines and the
  intro, blanks and headings give way (in that order) before anything else;
  below 60×16 the too-small screen stands in, the card kept behind it.

### Tutorial checklist (Your colours)
- Main tutorial:  none (a first-start card before the tutorial question; nothing in it is a skill the mission teaches)
- First visit:    none
- Live tip:       none
- Practice:       none
- Last card/help: `theme.choose` — reopen "Your colours" (help's Getting started row)
- Data and test:  not needed (a first-start card, not a tutorial step); tests: presets and custom accents meet contrast in every palette, precedence, live preview and Esc restore, Use writes both keys and Skip writes nothing (temp config dir), first-start order, not shown without a config dir / for `--temp` / once set, snapshots at 80×24, 120×40, 60×16 in colour, 16 colours and `none`

## Tutorial checklist

(Your setup has its own, in `first-run.md`.)

- Main tutorial:  none (the step comes before the tutorial question; the tutorial reads every key from the live keymap, which this step informs)
- First visit:    none
- Live tip:       the choice contradicts a definite probe answer → `Your terminal did not confirm <what> · showing alternate keys first · {terminal.choose} changes it`
- Practice:       none
- Last card/help: `terminal.choose` — reopen the "Your terminal" step (also help's Terminal note)
- Data and test:  not needed (a first-start dialog, not a tutorial step); tests: profile per environment, precedence (explicit key beats profile beats auto), probe-disagreement note, hostile `TERM` escaping, snapshots at 80×24 and 60×16 in colour, 16 colours and `none`

## J3 UX review

UX SIGN-OFF [J3]
- Clear first-run flow; 4 steps fit 80x24 without scrolling; wording is honest
  (hexe never runs the commands) and the authorized-use tone is plain.
- Skipping for --temp is right (palette, Help and the Temporary-project row still reach it).
Should-fix (non-blocking):
1. Step 2 caution "trust only in a testing browser profile" is only true for
   Firefox; make it per tab (system-wide for Debian/Fedora/macOS/Windows,
   shared nssdb for Chrome Linux) and mention removing it after testing.
2. Step 2 footer should hint "Tab platform - c copy"; give the platform chips a
   clearer button look.
3. Step 3: note that the CA file from step 2 can be used instead of
   http://hexe/cert.
4. Step 4: add 80x24 snapshots for "first request seen" and "cert rejected";
   add a "nothing yet?" hint to the waiting state.
5. Step 1 footer: "Esc: ask again next start" instead of "Esc later".

Fixed (all five should-fixes, plus undo lines for the Firefox, Chrome
(NSS) and Windows tabs from QA's open cosmetic): fixed in `c452532c`.

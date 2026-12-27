# Your setup: the first-start card [FIRSTRUN]

Status: **built for 0.4.2** (layout B, user decision 2026-12-22: "B is much
more readable imo. Do B"). The user's ask (2026-12-22): "create a new 1st
start dialog which would let the user turn off eyecandy and adjust scanner
checks before. Like passive scanner checks would be on by default and so
on".

In one line: one card, **Your setup**, shown once after the authorized-use
statement. Six rows on the left, what the focused row means on the right,
one line that always says what is on and off. Every row has a default and
`{nav.confirm}` takes it all. It **replaces** the two cards that opened by
themselves before (Your terminal, Your colours), so the first start is one
card shorter.

Code: `crates/hexe-tui/src/setup.rs` (state, input, tree),
`setup_app.rs` (facts, preview, write), `ui/setup.rs` (drawing);
the gate `hexe_core::scanner::ClassPolicy` (`scanner/gate.rs`).
Pictures of the built card: `/home/user/hexe-builds/screenshots/first-run-final/`.
The design round's drawings of both layouts:
`/home/user/hexe-builds/screenshots/first-run/`.

## 1. What existed before 0.4.2

Written against `release/0.4.1` @ `8f0aaf77f`; files and lines are from
that tree.

### 1.1 The first start, in order

| # | What the user saw | Code | Remembered as |
|---|---|---|---|
| 0 | **Start sign and project picker** (the startup prompt), before the app runs | `main.rs:280` → `startup::run`; sign `startup/sign/`; spec `projects.md` §11, §12 | `start-sign.state` in the data dir; the picker's choice is the project |
| 1 | **Authorized use** (walkthrough step 1), over the app | `app.rs:9688` `start_walkthrough(start.walkthrough)`; flag set at `main.rs:355` (not for `--temp`, the example project, no config dir, a broken `config.toml`) | `[startup] walkthrough_seen = true`, written on acknowledge |
| 2 | **Your terminal** | `onboarding/terminal_app.rs` `walkthrough_acknowledged`; due when `!terminal_seen` and `[ui] terminal` is auto | `[startup] terminal_seen`; `[ui] terminal`, `[ui] multiplexer` only if changed |
| 3 | **Your colours** (live preview on the whole app) | `onboarding/colours_app.rs` `after_terminal_step`; due when theme, accent and `inherits` are unset | `[ui] theme`, `[ui] accent` on `[ Use this ]`; nothing on skip |
| 4 | **The tutorial question** | `tutorial/app_live.rs` `question_after_statement` | `[tutorial] mode`; "asked, not answered" in the machine-local progress file |
| 5 | **Certificate and proxy steps** (walkthrough 2–4), or the tutorial | `onboarding.rs`; `tour.md` §3.2 | nothing more |
| later | **First-visit tours** (one card per lens, never modal) and live tips | `tour.md` §11, §12 | per-lens "seen" in the progress file |

So a new user answered **four** modal cards before the app was theirs.
"First start" is not one flag: it is `walkthrough_seen == false` at start,
plus a transient `tutorial.first_start` set at the acknowledgement that the
chain reads once.

### 1.2 How settings are written

Every card writes through the one config write queue (J5):
`config::edit::SettingsEdit` → `EngineHandle::save_settings`. It is atomic,
keeps comments, runs off the UI thread, and is held until the engine is up.
`config::edit::raw_value` tells whether a key **is in the file**: that is
what "show what is already set, don't overwrite it silently" needs.

### 1.3 Eye candy

`[ui] eyecandy` (default `true` since 0.4.1, applies at once),
`[ui] reduced_motion` and the variables `NO_MOTION`, `HEXE_NO_MOTION`,
`REDUCED_MOTION` keep it off; no colour draws none, 16 colours one bold
step. The start sign did **not** read `[ui] eyecandy` (it does now, D3).

### 1.4 The scanner before this item

| Thing | Existed? | Note |
|---|---|---|
| Passive checks on/off | yes, `[scanner] passive`, applied at once | they read proxied traffic that is in scope, by themselves, and send nothing; turning them on sweeps the history again |
| Intrusive checks on/off | yes, but read at start only | `[scanner] intrusive_checks` |
| Active checks on/off | **no** | active checks were always offered and never ran by themselves |
| Check classes | yes | `ScanClass::{Active, Intrusive}` per probe check, `kind = "passive"` for the rest: the only real tiers |
| Scan profiles | as bundles to run, not as modes | 9 manifests; no "active" or "intrusive" profile, no "enabled profile" setting, no profile picker |
| Per-check switch for the user | **no** | only `[check] disabled` inside a check's own file and a profile's `disabled` list |
| Budgets | per check and per profile only | no global budget |
| A list of all checks with class, severity, name | partly | native passive checks gave ids only |

New in this item: `[scanner] active_checks`, intrusive applied at once, the
catalogue (`EngineHandle::scanner_catalog`), `[startup] setup_seen`. Still
not there: per-check switches, a global budget, profile modes (§11).

## 2. Design thinking

1. **Purpose.** The user holds nothing yet. They want to know two things
   before they start: "will this thing flash at me" and "will it send
   anything I did not ask for". The card answers both and lets them change
   the answer. Next step: the tutorial question, one `{nav.confirm}` away.
2. **Density.** A decision surface on the left (six rows, one value each),
   and on the right room for the one thing the user is looking at: a
   sentence, a preview, or a list they can scroll.
3. **States.** §6.
4. **The one distinctive thing.** **One line that is always there** says
   what is on, what is off and that nothing is sent by itself, with the
   live counts. `{nav.confirm}` can come before anyone has moved to a
   scanner row, so what it accepts is never hidden in a pane.
5. **Tutorial.** §9.

## 3. Where it goes [FIRSTRUN D1]

**After** the start sign and the picker, **after** the authorized-use
statement, **in place of** Your terminal and Your colours.

- Not before the sign: the sign runs before a project is open and before
  the statement, and nothing is offered before the statement. The sign
  honours reduced motion, no colour and now `[ui] eyecandy = false` (D3),
  and any key skips it.
- Not a fifth card: Your terminal and Your colours are the card's first
  two rows. Each shows what HEXE picked; Space on the row opens the
  existing card (as `terminal.choose` / `theme.choose` open it), and
  closing it comes back here with the row updated. `{nav.confirm}` on Your
  setup accepts the detected terminal (it writes `terminal_seen`) and
  leaves the colours alone.

| | Before | Since 0.4.2 |
|---|---|---|
| Modal cards before the app | statement, terminal, colours, question | statement, **Your setup**, question |
| Fastest way through | 4 × `Enter` | 3 × `Enter` |

- **Not shown** for `--temp`, the example project, without a config
  directory, or with a broken `config.toml` (the walkthrough's rule).
- **Later:** `setup.open` (palette *Your setup: look and scanner*, no
  default chord), Settings › Startup `[ Your setup… ]`, help's *Getting
  started* row. `terminal.choose` and `theme.choose` stay.
- **Existing users: never a modal [D4].** They have `walkthrough_seen =
  true` and no `[startup] setup_seen`. They get one toast at the first
  start of a version with the card, `New · Your setup: look and scanner ·
  palette` (Info, once; "shown" is kept in the machine-local progress file,
  so no config file is touched), and the three entries above. Nothing of
  theirs changes: a missing `[scanner] active_checks` means on for a setup
  that had no such key (§7.1), as before.
  No toast under `[tutorial] mode = "off"` (that mode removes what appears
  by itself). A user who reopens the walkthrough and acknowledges the
  statement again is not shown the card either.

## 4. The card

Title `Your setup`. Status line `Setup │ first start` plus the live hints.
All key names come from the live keymap; the pictures show the defaults.

120×40 (a scanner row focused: the sentence first, then the list):

```text
▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄
 intercept off │ held 0                      0.0 Mb/s ▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁                                   findings 0 
▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀
 Traffic ▾ proxy ▾   /    2xx 3xx 4xx 5xx scope ● assets │                                                              
                                                         │─ Request ────────────────────────────────────────────────────
                                                         │                                                              
                                                         │                                                              
                                                         │                                                              
      ┏ Your setup ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓      
      ┃ HEXE works as it stands. Change what you like; Enter takes it all as shown. Nothing on this card sends a ┃      
      ┃ request, and Settings changes all of it later.                                                           ┃      
      ┃                                                                                                          ┃      
      ┃ Look                            │─ Active checks · 41 · off ──────────────────────────────────────────── ┃      
      ┃  Terminal   Other               │ Send test requests to the target. One runs only when you start it on a ┃      
      ┃  Colours    auto (dark)         │ request; out of scope, HEXE asks first.                                ┃      
      ┃  Eye candy  [x] on              │ Off: HEXE offers none and starts none, for you or for the Apprentice.  ┃      
      ┃                                 │                                                                        ┃      
      ┃ Scanner                         │ / filter the 41 checks                                                 ┃      
      ┃  Passive    [x] on           34 │  HIGH Blind injection (out-of-band)              blind-injection-oast  ┃      
      ┃▸ Active     [ ] off          41 │  HIGH Input delays the response (time-based)               time-delay  ┃      
      ┃  Intrusive  [ ] off          14 │  HIGH Path traversal (template)                        path-traversal  ┃      
  Get ┃                                 │  HIGH Response follows a condition in the input  boolean-differential  ┃──────
      ┃                                 │  HIGH Time-based blind injection (template)                time-blind  ┃      
      ┃                                 │  HIGH XML parser resolves external referenc…  xml-external-resolution  ┃      
      ┃                                 │  MED  Database error text after an unbalanced del…  error-dialect-sql  ┃      
      ┃                                 │  MED  Forbidden page reachable with an attr…  forbidden-bypass-header  ┃      
      ┃                                 │  MED  Forbidden page reachable with an equiva…  forbidden-bypass-path  ┃      
      ┃                                 │  MED  Forbidden page reachable with another…  forbidden-bypass-method  ┃      
      ┃                                 │  MED  Host header injection (reflected)                host-injection  ┃      
      ┃                                 │ 1–11 of 41                                                             ┃      
      ┃                                                                                                          ┃      
      ┃ 34 passive checks on · 41 active off · 14 intrusive off. HEXE's scanner sends nothing.                   ┃      
      ┃ [ Use these ]                                                                                            ┃      
      ┗ ↑↓ move · Space change · Tab checks · Enter use these · Esc keep defaults ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛      
                                                         │                                                              
                                                         │                                                              
                                                         │                                                              
                                                         │                                                              
                                                         │                                                              
 Setup │ first start │ Intercept off                                                Enter use these · Esc keep defaults
```

100×30, as it opens:

```text
 intercept off │ held 0            0.0 Mb/s ▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁                         findings 0 
▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀
 T┏ Your setup ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓  
  ┃ HEXE works as it stands. Change what you like; Enter takes it all as shown. Nothing on this  ┃──
  ┃ card sends a request, and Settings changes all of it later.                                  ┃  
  ┃                                                                                              ┃  
  ┃ Look                            │─ Terminal ──────────────────────────────────────────────── ┃  
  ┃▸ Terminal   Other               │ HEXE detected Other. It only picks which keys and pictures ┃  
  ┃  Colours    auto (dark)         │ HEXE shows first.                                          ┃  
  ┃  Eye candy  [x] on              │ Space opens the list of terminals; it comes back here.     ┃  
  ┃                                 │                                                            ┃  
  ┃ Scanner                         │                                                            ┃  
  ┃  Passive    [x] on           34 │                                                            ┃  
  ┃  Active     [ ] off          41 │                                                            ┃  
  ┃  Intrusive  [ ] off          14 │                                                            ┃  
  ┃                                 │                                                            ┃  
  ┃                                 │                                                            ┃──
  ┃                                 │                                                            ┃  
  ┃                                 │                                                            ┃  
  ┃                                 │                                                            ┃  
  ┃                                 │                                                            ┃  
  ┃                                 │                                                            ┃  
  ┃                                 │                                                            ┃  
  ┃                                 │                                                            ┃  
  ┃                                                                                              ┃  
  ┃ 34 passive checks on · 41 active off · 14 intrusive off. HEXE's scanner sends nothing.       ┃  
  ┃ [ Use these ]                                                                                ┃  
  ┗ ↑↓ move · Space change · Tab buttons · Enter use these · Esc keep defaults ━━━━━━━━━━━━━━━━━━┛  
                                                        │                                           
 Setup │ first start │ Intercept off                            Enter use these · Esc keep defaults
```

80×24, as it opens and with *Active* focused:

```text
 intercept off │ held 0        0.0 Mb/s ⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤         findings 0 
┏ Your setup ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ HEXE works as it stands. Change what you like; Enter takes it all as shown.  ┃
┃ Nothing on this card sends a request, and Settings changes all of it later.  ┃
┃                                                                              ┃
┃ Look                       │─ Terminal ───────────────────────────────────── ┃
┃▸ Terminal   Other          │ HEXE detected Other. It only picks which keys   ┃
┃  Colours    auto (dark)    │ and pictures HEXE shows first.                  ┃
┃  Eye candy  [x] on         │ Space opens the list of terminals; it comes     ┃
┃                            │ back here.                                      ┃
┃ Scanner                    │                                                 ┃
┃  Passive    [x] on      34 │                                                 ┃
┃  Active     [ ] off     41 │                                                 ┃
┃  Intrusive  [ ] off     14 │                                                 ┃
┃                            │                                                 ┃
┃                            │                                                 ┃
┃                            │                                                 ┃
┃                            │                                                 ┃
┃                                                                              ┃
┃ 34 passive checks on · 41 active off · 14 intrusive off. HEXE's scanner      ┃
┃ sends nothing.                                                               ┃
┃ [ Use these ]                                                                ┃
┗ ↑↓ move · Space change · Tab buttons · Enter use these · Esc keep defaults ━━┛
 Setup │ first start │ Intercept off        Enter use these · Esc keep defaults
```

```text
 intercept off │ held 0        0.0 Mb/s ⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤         findings 0 
┏ Your setup ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ HEXE works as it stands. Change what you like; Enter takes it all as shown.  ┃
┃ Nothing on this card sends a request, and Settings changes all of it later.  ┃
┃                                                                              ┃
┃ Look                       │─ Active checks · 41 · off ───────────────────── ┃
┃  Terminal   Other          │ Send test requests to the target. One runs only ┃
┃  Colours    auto (dark)    │ when you start it on a request; out of scope,   ┃
┃  Eye candy  [x] on         │ HEXE asks first.                                ┃
┃                            │ Off: HEXE offers none and starts none, for you  ┃
┃ Scanner                    │ or for the Apprentice.                          ┃
┃  Passive    [x] on      34 │                                                 ┃
┃▸ Active     [ ] off     41 │ / filter the 41 checks                          ┃
┃  Intrusive  [ ] off     14 │  HIGH Blind injection (out-of-band)             ┃
┃                            │  HIGH Input delays the response (time-based)    ┃
┃                            │  HIGH Path traversal (template)                 ┃
┃                            │  HIGH Response follows a condition in the inp…  ┃
┃                            │ 1–4 of 41                                       ┃
┃                                                                              ┃
┃ 34 passive checks on · 41 active off · 14 intrusive off. HEXE's scanner      ┃
┃ sends nothing.                                                               ┃
┃ [ Use these ]                                                                ┃
┗ ↑↓ move · Space change · Tab checks · Enter use these · Esc keep defaults ━━━┛
 Setup │ first start │ Intercept off        Enter use these · Esc keep defaults
```

### 4.1 The text of every line

| Line | Text | Token |
|---|---|---|
| Intro | `HEXE works as it stands. Change what you like; {nav.confirm} takes it all as shown.` then, when two lines fit, `Nothing on this card sends a request, and Settings changes all of it later.` | `text_muted` |
| Headings | `Look`, `Scanner` | bold `text` |
| Row | `▸ <name>  <value>  <count>`: `Terminal`, `Colours`, `Eye candy`, `Passive`, `Active`, `Intrusive` | cue accent while the rows have focus, muted when not |
| Value | a look row: the terminal (`kitty · tmux`), the palette (`Match my terminal (dark)`); a switch: `[x] on` / `[ ] off` | box `key`, `off` muted, a greyed row `text_disabled` |
| Count | the live number of loaded checks of the row's class; `…` until the engine has them | `text_muted` |
| Pane rule | `─ <long name>[ · <count>][ · on\|off] ───` | title bold `text`, rule `border` |
| Summary | `<p> passive checks on\|off · <a> active on\|off · <i> intrusive on\|off.` then `HEXE's scanner sends nothing.` (active off) or `Nothing is sent until you start a check.` (active on). Shorter forms when it must fit one row: `Passive on · active off · intrusive off. …`, then without the sentence | `text` |
| Buttons | `[ Use these ]` (default); reopened: `[ Cancel ]`; under 76 cells: `[ About this row ]` / `[ Back to the rows ]` | |
| Border | `{nav.up}{nav.down} move · Space change · {focus.next} checks · {nav.confirm} use these · {nav.cancel} keep defaults` (reopened: `close`; in the list or the filter: `back`); hints drop from the front when they do not fit | `text_muted` |

What the right pane says, the sentence first:

| Row | Text |
|---|---|
| Terminal | `HEXE detected <name>.` (or `Set to <name> in config.toml.`) `It only picks which keys and pictures HEXE shows first.` · `Space opens the list of terminals; it comes back here.` |
| Colours | `<palette>, <accent>.` · `Space opens Your colours: every palette and accent, previewed on the whole screen. It comes back here.` |
| Eye candy | `Short fades and sweeps when something new arrives: a row, a finding, a toast. None lasts half a second. Off also keeps the start sign still.` then the preview (§4.2) |
| Passive | `Run by themselves on proxied traffic that is in scope. They read what your browser already sent and received. They send nothing.` then the checks |
| Active | `Send test requests to the target. One runs only when you start it on a request; out of scope, HEXE asks first.` and, while off, `Off: HEXE offers none and starts none, for you or for the Apprentice.` then the checks |
| Intrusive | `Active checks that can leave a mark: they repeat one-time actions, write data or can lock an account. Only with the owner's consent.` (in `warn` while on) and, while active is off, `Needs active checks on.` then the checks |

A value that is in `config.toml` adds ` It is set in config.toml.` to the
row's sentence. The card never says "you start every check yourself":
passive checks run by themselves; what holds is that they **send** nothing.

### 4.2 The eye-candy preview

Three sample Traffic rows under `Preview · a new row arrives like the first
one`. Arriving on the row, ticking the box and a click on the first sample
row play the real new-row fade on it (the effect engine's `NewRow` on that
row's cells; no second effect was written). The box is previewed live: eye
candy follows it at once, for the whole app, before anything is saved. Off:
`Preview · a new row just appears`, and nothing moves.

Held off (the box is drawn off and greyed, Space does nothing, no preview):

| Why | The pane says |
|---|---|
| `[ui] reduced_motion = true` | `! Off here: reduced motion is set ([ui] reduced_motion).` |
| an environment variable | `! Off here: reduced motion is set (NO_MOTION).` (the variable found) |
| no colour | `! Off here: colour is off (NO_COLOR).` or `… ([ui] color).` |
| 16 colours (not held off) | `This terminal shows 16 colours: an effect is one short bold step.` |

### 4.3 The checks of a scanner row

`{nav.search} filter the <n> checks`, then a window of the class's checks:
severity badge (4 cells), name, and from 56 cells the id right-aligned.
Worst severity first, then by name. The last row says where the window
stands (`1–12 of 41`) and, with the list focused, what the selected check
is: `at most 6 requests a run · built in` / `sends nothing · built in` /
`… · from a check file`. No match: `No check matches "<text>"`. Read-only:
a row's box switches its whole class (D6).

### 4.4 Toasts

`✓ Setup saved · Settings changes it` · `Safe defaults kept · palette: Your
setup` (first start, `{nav.cancel}`) · `! Setup not remembered · <reason>` ·
`New · Your setup: look and scanner · palette` (existing users, once).

At a first start the tutorial question follows the card and draws its own
status line; the closing toast is held until the question is answered, so
the sentence that says where the card is found again can be read. The toast
for existing users waits for a later start while another start toast shows,
and is remembered in the tutorial's progress file (no config file is
touched).

## 5. The layout decision

Two layouts were drawn: **A**, a list card with every sentence visible at
once and the checks on a second page, and **B**, two panes. The design note
picked A (every sentence in front of the user before `Enter`); the user
picked **B** for readability. What B needed to answer A's objection is
built in:

1. the summary line (§2.4) carries the state of all three scanner switches
   and the "nothing is sent" sentence on every screen of the card;
2. the right pane leads with the row's sentence, never with the list;
3. **80×24 keeps both panes** with a narrower list (27 cells; the pane has
   47): at that size ids give way to names. **Under 76 cells one pane shows
   at a time**: the rows, or what the focused row means (`{focus.next}`,
   `→`, or `[ About this row ]`), because two panes of 28 cells would cut
   every sentence to three words.

60×16, rows and then the pane:

```text
 intercept off │ held 0   0.0 Mb/s               findings 0 
┏ Your setup ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ Look                                                     ┃
┃▸ Terminal   Other                                        ┃
┃  Colours    auto (dark)                                  ┃
┃  Eye candy  [x] on                                       ┃
┃                                                          ┃
┃ Scanner                                                  ┃
┃  Passive    [x] on                                    34 ┃
┃  Active     [ ] off                                   41 ┃
┃  Intrusive  [ ] off                                   14 ┃
┃                                                          ┃
┃ Passive on · active off · intrusive off                  ┃
┃ [ Use these ]  [ About this row ]                        ┃
┗ Tab buttons · Enter use these · Esc keep defaults ━━━━━━━┛
 Setup │ first start │ Intercept off      Esc keep defaults
```

```text
 intercept off │ held 0   0.0 Mb/s               findings 0 
┏ Your setup ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ ─ Active checks · 41 · off ───────────────────────────── ┃
┃  Send test requests to the target. One runs only when    ┃
┃  you start it on a request; out of scope, HEXE asks      ┃
┃  first.                                                  ┃
┃  Off: HEXE offers none and starts none, for you or for   ┃
┃  the Apprentice.                                         ┃
┃                                                          ┃
┃  / filter the 41 checks                                  ┃
┃ ▸ HIGH Blind injection (out-of-band)                     ┃
┃  1–1 of 41 · at most 20 requests a run · built in        ┃
┃ Passive on · active off · intrusive off                  ┃
┃ [ Use these ]  [ Back to the rows ]                      ┃
┗ Space change · Tab checks · Enter use these · Esc back ━━┛
 Setup │ first start │ Intercept off      Esc keep defaults
```

## 6. States

| State | What shows |
|---|---|
| First start, nothing set | as drawn; focus on the first row, `[ Use these ]` the default; eye candy and passive on, active and intrusive off |
| A key is already in `config.toml` | the row shows the file's value; its sentence ends `It is set in config.toml.`; an untouched row is not written |
| Eye candy held off | greyed box, the reason in `warn`, no preview (§4.2) |
| Active off | the intrusive row is greyed, `Needs active checks on.`; a tick made on this card and hidden that way is not written, a value that was in effect when the card opened stays |
| Intrusive on | its sentence turns `warn`; no extra dialog (nothing is sent) |
| The engine has not loaded the checks yet | counts read `…`, the pane says `loading the checks…`, the summary names no number; the card looks again on every engine notice |
| List focused, filtered, no match | §4.3 |
| Reopened later | no `first start` in the status line; `[ Cancel ]`; `{nav.cancel}` closes and changes nothing; the values are what is in effect (active on unless the file says off) |
| No config directory (reopened by hand) | the card works for this session; beside the button: `no config directory · this session only` |
| Write failed | toast `! Setup not remembered · <reason>`; the choices hold for the session, the card returns at the next start |
| `config.toml` changes while open | the sources and the look rows update; the card keeps previewing its own eye-candy box |
| Your terminal or Your colours opened from a row | the card waits under it and comes back, the row updated; the palette or quit from there closes the card as its own `{nav.cancel}` would |
| Under 76 cells | one pane at a time (§5) |
| Under 60×16 | the shared too-small state, the card kept behind it |
| 16 colours, no colour | `▸` and reverse carry the cursor, `[x]` the tick, `!` the warning; nothing is colour-only |

## 7. Config, and the gate

| Row | Key | Written when | Applies |
|---|---|---|---|
| Terminal | `[ui] terminal`, `[ui] multiplexer` (in its card); `[startup] terminal_seen = true` | the card is used or closed at a first start | at once |
| Colours | `[ui] theme`, `[ui] accent` | `[ Use this ]` in its card | at once |
| Eye candy | `[ui] eyecandy` | the box differs from the file's value | at once, the start sign from the next start |
| Passive | `[scanner] passive` | differs | at once (a switch to on sweeps the history) |
| Active | `[scanner] active_checks` (new) | differs, or `false` while the key is absent (a missing key means on) | at once |
| Intrusive | `[scanner] intrusive_checks` | differs | at once (was: next start) |
| Answered | `[startup] setup_seen = true` (new) | the card is used or closed at a first start | — |

Rules:

- **`[ Use these ]` writes only what changes**, as one queued edit. A key
  that is in the file and that the user did not touch is never rewritten
  (tested byte for byte). When `config.toml` changes while the card is open,
  the rows the user did not touch follow it; a touched row keeps the user's
  value (PROJECT-1).
- **`{nav.cancel}` at a first start keeps the safe defaults**: the card as
  it opened is applied, whatever was ticked meanwhile, the same keys are
  written, and the card does not come back. The toast says where it is.
- **What HEXE does not know is off** (§7.1). A missing `active_checks`
  means on only for a setup that had no such key; nobody's HEXE changes on
  update. The card always writes the key, on or off.
- **The example project ignores `active_checks`** (and keeps intrusive
  off): the tutorial scans the demo shop on this machine.
- Turning a row on **sends nothing**. Scope, the out-of-scope question and
  each intrusive check's own confirmation are untouched.

### 7.1 When the answer is not known (review, 2026-12-22)

The rule: if HEXE does not know what the user chose, active checks are
off. Only a value the user, or the setup they already had, clearly gave
turns them on. `Config::active_checks_basis` names what the state rests on:

| What HEXE finds | Active checks | Why |
|---|---|---|
| the key in `config.toml` | its value | the user's word |
| no key; `walkthrough_seen` or `setup_seen` is set, the file loads | on | a setup from before the key (D4): unchanged |
| no key, neither flag (a new user; a first start cut short) | **off** until the card is answered | nobody was asked |
| `config.toml` does not load | **off** for the session, until the file names the key or the card is answered | defaults are not an answer; the start dialog and the toast say so |
| the card's answer could not be saved | the answer, until HEXE quits | a toast says `Setup not saved · it holds until you quit · <reason>`; a reload does not undo it; a new value in the file wins |
| no config directory | on (the default) | nothing could be asked or remembered there |

- `[startup] walkthrough_seen` is written **with the card's answer**, in the
  same edit, not when the statement is acknowledged: HEXE killed on the
  card (or the statement closed with `{nav.cancel}`) leaves a file that
  still reads "nobody was asked", so the statement and the card come again
  and active checks stay off meanwhile.
- The engine is started with the same answer (`start_engine_config`), and
  every config load applies it (`AppState::scan_classes`).
- `{nav.confirm}` and `[ Use these ]` do nothing for the first 400 ms after
  the card opened (as the consent dialog's grant buttons): a held `Enter`
  from the statement does not answer a card nobody read.
- `{nav.cancel}` says `Safe defaults kept · …` only when that is true; with
  active checks on in the file it says `Kept as it was · palette: Your
  setup`.
- An `intrusive_checks = true` that is in effect while active checks are
  off is shown as it is: `[x] waits`, greyed, `Ticked, and waiting: it comes
  on when active checks do.` A tick made on the card goes when active is
  turned off there.
- Known gap: Settings › Scanner shows the file's value (or the default)
  for "Active checks", not the state in effect, while one of the "off"
  rows above applies (QA-FIRSTRUN-3).

### 7.2 One gate in the engine [D2]

`hexe_core::scanner::ClassPolicy` holds the two switches (shared, live).
`ScanRunner::with_policy` attaches it, and the runner refuses a probe check
whose class is off **before anything is sent** and asks again **before
every request** (the per-request gate that also checks scope), so turning
the switch off stops a running check at its next send: `ScanError::ActiveOff`,
`ScanError::IntrusiveOff`; intrusive needs active. The TUI engine keeps the
policy with its check registry (`CheckSlot`), so whoever can look a check
up holds the switch, and all three places that build a runner carry it:

| Entry point | Off means |
|---|---|
| Insertion dropdown, checks menu (`scanner_checks`) | no check listed; one greyed row `Active checks are off · Your setup turns them on`, which opens the card |
| Quick Cast (`scanner_checks_any`) | the same row |
| Out-of-band checks held for an Oracle (`scanner_checks_need_oracle`) | none listed |
| A remembered check, a rerun, Rerun with changes (`scan_quick` → `run_scan`) | the task is `Rejected`: `Active checks are off · Your setup or Settings › Scanner turns them on`; the Scanner's rerun rows are greyed with the same reason |
| A profile run (`Profile::run`) | every member is refused by the runner |
| The Apprentice's `run_check` and `scan`, and their pre-flights (the MCP tools) | `Unavailable`: `active checks are off in this HEXE … nothing was sent, and only the operator can turn them on`, before the operator is asked anything |
| Passive checks | not its business: they send nothing |

## 8. Keyboard, mouse, tree

### 8.1 Keys (no new default chord)

| Key | Does |
|---|---|
| `{nav.up}` / `{nav.down}` (also `{nav.page_up}`, `{nav.page_down}`) | move between the rows, or in the list while it has focus |
| Space | change the focused row: tick a box, or open Your terminal / Your colours (the form's Space, as every checkbox; in the filter it is a character) |
| `{focus.next}` / `{focus.prev}` | rows → checks (a scanner row) → buttons |
| `→` / `←` | into the checks and back |
| `{nav.search}` | type in the filter; `{nav.confirm}` there goes to the list |
| `{nav.confirm}` | `[ Use these ]`, whichever row has focus |
| `{nav.cancel}` | innermost first: clear the filter, leave it, leave the list, then close (first start: keep the safe defaults) |

Action ids: `setup.open` (palette, bindable, no default), and the card's
own controls `setup.change`, `setup.use`, `setup.cancel`, `setup.row`,
`setup.toggle`, `setup.filter`, `setup.check`, `setup.preview`,
`setup.flip` (clicks and Space; not bindable). `keybindings.md` §3.11.

### 8.2 Mouse

- A click on a row focuses it; a click on its value (the box, the terminal,
  the palette) changes it; a double click anywhere on the row changes it.
- A click on a check selects it, on the filter line types there, on the
  first sample row plays the preview. The wheel scrolls the checks without
  moving the focus (the rows when there is no list).
- A click outside the card does nothing. Buttons fire on release. Hover
  per house rules (rows, values, checks, buttons are hover targets).

### 8.3 Tree schema (rule 10)

App-level overlays are not exported yet (as the port dialog and the
startup prompt); `setup::tree` builds this and a snapshot test holds it
(`setup_tree_*`). The drawing records existing hit targets only (`Label`,
`Button`, `ReleaseButton`, `Overlay`).

```text
Dialog "Your setup" [modal]                                      #setup
├─ Group "Look"                                                  …/look
│  ├─ Button "Terminal" value «kitty in tmux» desc «detected»    …/look/terminal
│  ├─ Button "Colours"  value «<palette>, <accent>»              …/look/colours
│  └─ Field(Bool) "Eye candy" value on|off                       …/look/eyecandy
│       DISABLED + desc = the reason, when held off
├─ Group "Scanner"                                               …/scanner
│  ├─ Field(Bool) "Passive checks"   value, desc «<n> checks»    …/scanner/passive
│  ├─ Field(Bool) "Active checks"                                …/scanner/active
│  └─ Field(Bool) "Intrusive checks" DISABLED while active is off …/scanner/intrusive
├─ Region "About this row"            (a scanner row only)       …/pane
│  ├─ SearchBox "Filter" {setup.filter}                          …/pane/filter
│  └─ List "<class> checks" desc «<n> checks»                    …/pane/checks
│     └─ ListItem «<check name>» value «<id>» desc severity ×n   …/pane/checks/check:<id>
├─ Status «<the summary line>»                                   …/summary
└─ Toolbar "Buttons"                                             …/buttons
   ├─ Button "Use these" {setup.use} (Primary)
   └─ Button "Cancel" {setup.cancel}             (reopened only)
```

- Every row carries `{setup.change}` (Primary); the focused one is
  `FOCUSED`, the shown one `SELECTED`.
- **Ids** come from domain ids: the row's id, the check's id.
- **Untrusted text:** the name and id of a check that is not built in (a
  file in `<config>/checks/` or the project, possibly pasted from a share
  string) are `Origin::Target`, and drawn escaped.
- **Agents:** every action here is `AgentExposure::Never`: the card
  changes what HEXE may send.
- The preview's animation is not in the tree.

## 9. Tutorial checklist

- Main tutorial:  none (the card comes before the tutorial question; the Scan chapter runs in the example project, which ignores `active_checks`, so it works whatever the card said)
- First visit:    none
- Live tip:       none (the checks menu's greyed row `Active checks are off · Your setup turns them on` says it at the place it matters, every time, and opens the card)
- Practice:       none
- Last card/help: `setup.open` — reopen "Your setup" (help's Getting started row, beside the walkthrough and "Choose your colours")
- Data and test:  not needed (a first-start card, not a tutorial step); the first start of the tutorial tests goes through the card, and `the_example_project_keeps_active_checks_on` holds the Scan chapter's premise

## 10. Tests

| Where | What |
|---|---|
| `hexe-core` `scanner/runner_tests.rs` `the_class_policy_refuses_before_any_send` | the gate: refused with zero requests, live switches, intrusive needs active |
| `engine/firstrun_gate_tests.rs` | off offers no check in any list and counts what it holds back; a quick scan and a rerun are refused with zero requests and run again once on; the example project; the catalogue's counts |
| `engine/apprentice_firstrun_tests.rs` | `run_check`, `scan` and both pre-flights refused while off, zero probes; on, the same check runs |
| `setup_tests.rs` | the state: `Enter` and `Esc` at a first start and on a reopen, Space, intrusive needs active, held-off eye candy, the list and its filter, the Tab ring, the summary's forms, the tree snapshots and that nothing is offered to agents |
| `ui/setup_tests.rs` | the first-start order; snapshots at 80×24, 100×30, 120×40, 60×16 and every state, in colour, 16 colours and none; the sentences (passive checks "run by themselves"); mouse; Your terminal and Your colours from their rows and back; held-off reasons; the live preview; no word cut from 60 to 200 cells; the existing user's one toast; palette, help, Settings |
| `setup_app_tests.rs` (real engine) | `Enter` writes exactly the two flags and `active_checks = false`, comments kept, and the gate is off at once; `Esc` writes the same; a value in the file is shown and not rewritten; the menus' row |
| `startup/tests.rs` | eye candy off keeps the sign still |
| captures | `setup__first-start`, `setup__active-checks`, `setup__eye-candy` |

## 11. Not in this item

- Per-check switches (`[scanner] disabled_checks`, boxes on the list) [D6].
- A global request budget; profiles as something to pick.
- A row for the left panel's toad (`[ui] toad`, its own lane): the rows
  are a table in `setup.rs` (`Row::ALL`), one more is a small step.
- Folding the tutorial question into the card.
- The card's tree in the export, with the other app-level overlays.

## 12. Decisions (user, 2026-12-22)

| # | Decision |
|---|---|
| Layout | **B**, two panes |
| D1 | Your setup replaces the cards Your terminal and Your colours; both stay reachable from their rows, the palette and Settings |
| D2 | `[scanner] active_checks` is a real switch, enforced at one gate in the engine; a new user gets `false`, a missing key means on; intrusive needs active |
| D3 | `eyecandy = false` also keeps the start sign still |
| D4 | existing users get one toast, never a modal |
| D5 | the name is "Your setup" |
| D6 | per-check switches come later |
| Esc | at a first start the safe defaults apply and the card is not shown again; the toast says where it is |

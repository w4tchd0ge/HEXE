# Hexglass: shortcuts and the HEXE menu (BX3), scope and intercept from the browser (BX4), send to HEXE (BX5)

Owner: ux-engineer. Design: `docs/design/hexglass.md` rev. 3 (§7 is binding, §13 confirmed).
Mirrors `docs/ux/shell.md` L20 (`shell.go_menu`). Lens shell only (rule 11). Keys are never
hard-coded in copy: `{action.id}` placeholders; the user decides the default keymap
(`keybindings.md` §3.11). The four Chrome shortcuts and the menu letters below are the
design's own choices (user-confirmed §13.2), not new TUI chords.

**Scope of BX3.** Live: the menu shell, `Alt+G`, the left column (`hexe.go` to traffic, held, map,
findings, signals, jobs, apprentice), Settings, the toast, the context menu `Show host in
Traffic`, the keymap contexts, help and palette. Every row whose backend lands later is drawn,
disabled, with `not yet · BXn` (§1.5). Nothing is a silent no-op.

**Scope of BX4** (§5; design D9, D14, capability 1). Live: the Intercept row, `Alt+T` and the
toolbar held badge (HEXE's one switch through the `Ctrl+T` path); Add to scope with the D9
parent-domain choice, `Alt+A` and the context menu's `Add host to scope`, always asked in HEXE
through Target's confirm and undo; the header's scope word (`scope.check`); the pushes
`event.intercept`, `event.scope_changed`, `event.scope_decision`; the R3-1 gate that drops and
counts what a page sends.

**Scope of BX5** (§8; design capability 2, §5 protocol). Live: the Recast `r` and Ritual `i`
rows and `Alt+R` open the page's own request (its **exact wire bytes** from HEXE's history,
found with `history.find`) in a preloaded tab; the Traffic row selects that row; the context
menu's `Send to Recast` / `Send to Ritual` send a link (a GET template) or the form of the
clicked field (built as the browser would encode it) or the page; `Show in Traffic` selects
the page's row. **Nothing is ever sent** (rule 9); the tab says where it came from.

## 1. The popup = the HEXE menu

### 1.1 Layout (real size)

One page, `menu.html`, monospace 13px, width `78ch` (about 620 px, under Chrome's 800 px cap),
height by content (about 250 px, under the 600 px cap). Opened as a tab it stacks to one column
below 60ch. Colours are HEXE's tokens (§1.6); the card has a rounded `border` frame, and `accent`
borders while it is the only thing focused (always).

```
┌ HEXE · acme · shop.example · out of scope · Intercept on (all of HEXE) · 2 held ┐
│ Lenses                       │ This page                                        │
│ ▸ Traffic  this page      t  │   Recast             this page                r  │
│   Held     2              h  │   Ritual             this page                i  │
│   Map      this host      m  │   Intercept          on · off forwards 2      n  │
│   Findings 3              f  │   Add to scope       asks in HEXE             d  │
│   Signals  1              s  │   Capture state…     not yet · BX6            p  │
│   Jobs     0              j  │   Watch canaries     not yet · BX7            w  │
│   Apprentice 2            a  │   Settings                                    e  │
├──────────────────────────────┴──────────────────────────────────────────────────┤
│ Alt+G menu · Alt+T intercept · Alt+R Recast · Alt+A scope        letter · Esc   │
└─────────────────────────────────────────────────────────────────────────────────┘
```

- **Header.** `HEXE · <project>` then the active tab's host, then the page's scope word, then
  HEXE's intercept state and held count (both are in `status` since BX1: `Intercept on (all of
  HEXE)` / `Intercept off`, `N held` only when N > 0). The scope word (BX4, §5.4) is `in scope`,
  `out of scope`, `excluded` or `refused`, from `scope.check` on the tab's URL; while that
  answer is unknown (connecting, not a web page, no answer) the header has none rather than a
  guess. Project and host are untrusted-looking text: `textContent`, cut in the middle with `…`
  past 28 cells.
- **Rows** are `<button role="menuitem">` in two `role="menu"` columns. Left = HEXE's Lenses
  column with the same letters as `[go_menu]`; right = "This page" (§7.2 of the design).
  Each row: name, then a muted detail (count or context), the letter right-aligned.
- **The letter** is drawn inside the name (first case-insensitive occurrence) in `accent`,
  bold **and underlined** (not colour alone). A letter not in the name (a rebound one) is drawn
  as a leading key cell `[x]` like `shell.md` L19. Right column letters sit at the right edge
  for all rows, so the two columns scan the same way.
- **Counts** (`status.menu.counts`, pushed on change while the menu is open, at most 1/s): Held
  = pending, Findings, Signals = unseen, Jobs = running, Apprentice = handoffs waiting. A zero is
  `text_disabled`; unknown is `–`, never blank. Traffic and Map show `this host` while the tab
  is an http(s) page, nothing otherwise (the row still opens the lens, unfiltered). BX5: once
  HEXE found the page's history row (§8.1), Traffic reads `this page`, and Recast and Ritual read
  `this page`, or `1 of N` when N identical requests fall in the window (the closest is used).
- **Footer.** Left: the live keys (§3.4). Right: `letter · Esc`. Footer line 2 (only when
  needed, `aria-live`): the result text (§1.4).

### 1.2 States

| State | Header | Rows |
|---|---|---|
| connecting (until the first `status` answer) | `○ connecting…` | drawn dimmed, letters visible, no per-row reason; a letter says `connecting… try again` in the footer |
| not connected | `○ not connected · HEXE is not running` + muted `LAUNCH_HINT` line (BX2 wording) | every row disabled, reason `not connected` |
| connected | as §1.1 | enabled unless a reason applies (§1.5) |
| bridge answers `no_project` | `○ HEXE has no project open` | disabled, reason `no project` |

`●`/`○` plus the words carry the state without colour (`ok` / `warn` only add to it).
The BX2 `Ping HEXE` button goes: "connected" is now shown only after the first `status` answer,
which is the same round trip. The BX2 test that clicks Ping is rewritten to wait for `connected`.

### 1.3 Keyboard

Mirrors the navigation menu (`[go_menu]`: up/down/home/end/tab move, left/right jump columns,
enter runs, esc closes).

- A **letter** (no ctrl/alt/meta held, so browser chords still work) runs that row, wherever
  focus is. Case-insensitive.
- `Esc` closes the popup. `Up`/`Down` move within a column, `Left`/`Right` jump columns (same
  row index, clamped), `Home`/`End` first/last row, `Tab`/`Shift+Tab` step through all rows in
  reading order (left column then right), wrapping. `Enter`/`Space` run the focused row.
- The first enabled row has focus on open; focus is a `2px accent` outline **and** a `▸`
  marker, so it survives forced-colours and 16-colour themes.
- A disabled row is `aria-disabled` but stays focusable and clickable: running it puts its
  reason in the footer (`Recast: not yet · BX5`) and does nothing else.
- Keys are read only by the popup (never a page `keydown` listener).

### 1.4 Mouse, and what happens after a row runs

Every row is clickable; hover = the `selection` background; click = the same function as its
letter (one handler). Right-click does nothing special. Rows are at least 24 px tall.

A runnable row sends its verb (§1.7) and shows `…` on the row. On `ok` the footer line reads
`Opened in HEXE` (plus `· Map` when HEXE names the place) for 600 ms, then `window.close()`.
On an error the popup **stays open** and the footer says why, in `warn`, with the glyph `!`:

| Reply | Footer |
|---|---|
| `busy` | `! HEXE is busy · close its dialog first` (§2.3) |
| `no_project` | `! open a project in HEXE first` |
| `denied` (BX4: the host is excluded) | `! excluded in HEXE · remove the rule there` |
| `rate_limited` / `internal` / other | `! HEXE said no · <code>` |
| no answer in 3 s | `! HEXE did not answer` |

### 1.5 Disabled reasons (exact words, in priority order)

`not connected` · `no project` · `HEXE's page` (tab is `http://hexe/`; page rows only) · `not a web
page` (chrome://, about:, file:, extension pages; page rows only) · **`not yet · BXn`** (the
capability is not in `status.capabilities`; the phase comes from one table in `menu_model.js`,
deleted row by row as phases land: BX5 for Recast and Ritual, BX6 Capture, BX7 Watch; a row
whose phase left the table but whose verb an older HEXE lacks reads `not yet · later`) · for Add
to scope (BX4, from `scope.check`): `already in scope` · `excluded · remove the rule in HEXE` ·
`refused · <why>` when the refusal is not about scope (`HEXE's own port`, `the browser's own
traffic`, `link-local address`; a page refused **as out of scope** stays enabled: adding it is
the fix) · for Recast and Ritual (BX5, §8.2): `refused · not recorded` (the listener refused the
page: there is no row) · `out of scope` (excluded, or out of a non-empty scope) · `not recorded
· reload the page` (HEXE has no row in the window: a cached or restored page made no request) ·
`out of scope` (Capture, BX6) · `no canaries` (Watch, BX7). **Intercept is HEXE-wide, not a page row** (BX4): it works on `http://hexe/` and
on non-web pages too. Lens rows and Settings are never disabled by the page.

### 1.6 Look

`status.menu.theme` carries the active theme's `bg`, `surface`, `text`, `text_muted`,
`text_disabled`, `accent`, `border`, `ok`, `warn`, `selection` as `#rrggbb` (same source as the
`http://hexe/` pages: 16-colour and `none` themes send HEXE's built-in dark or light set).
`menu.js` accepts only `^#[0-9a-f]{6}$`, else keeps the CSS default, and sets custom properties
(no HTML, no `style` string). HEXE checks contrast before sending: `text`/`text_muted` on
`surface` at least 4.5:1, `text_disabled` at least 3:1, else it sends the built-in set.
`@media (forced-colors: active)` drops the custom colours and keeps outline, underline, `▸`.
Monospace, no external resource, no animation (so nothing for reduced-motion to cut).

### 1.7 Rows to HEXE `Action`s

The popup sends verbs; the bridge handler turns each into an `AppRequest` and the app resolves
it to an existing `Action` (rule 3), never a key. Ids `glass.row.*` are the keymap names of the
letters; they are not runnable in the TUI (§3.3).

| Row (letter) | Verb (`hexe.go` `to`, `context`) | HEXE Action | BX |
|---|---|---|---|
| Traffic `t` | `traffic`, `{host}` | `GoLens(Traffic)` + host filter | 3 |
| Held `h` | `held` | `GoLens(Held)` | 3 |
| Map `m` | `map`, `{host}` | `GoLens(Map)` + focus host entity | 3 |
| Findings `f` | `findings` | `findings.show` | 3 |
| Signals `s` | `signals` | `GoLens(Signals)` | 3 |
| Jobs `j` | `jobs` | `GoLens(Jobs)` | 3 |
| Apprentice `a` | `apprentice` | `apprentice.show` | 3 |
| Settings `e` | `settings` | `settings.show` | 3 |
| Traffic `t`, page row found (BX5) | `traffic.show {history_id}` | `GoLens(Traffic)` + select the row (`AppRequest::ShowInTraffic`) | 5 |
| Recast `r` / Ritual `i` | `recast.open` / `ritual.open` `{history_id, provenance}` | `recast.switch_to` + preloaded tab (`AppRequest::SendFromBrowser`) / Ritual the same | 5 |
| Intercept `n` | `intercept.set {on: !now}` | `ToggleIntercept` (the `Ctrl+T` path, §5.1) | 4 |
| Add to scope `d` | the D9 choice, then `scope.add_host {host, subdomains}` | `AppRequest::IncludeHostFromBrowser` (Target's confirm + undo, §5.3) | 4 |
| Capture `p` / Watch `w` | `capture.state` / canary watch | later | 6 / 7 |

### 1.8 The toolbar badge (BX4, D14)

The extension's toolbar button carries HEXE's intercept state, from `status.intercept` and every
`event.intercept {on, pending}` push:

| HEXE | Badge | Button title |
|---|---|---|
| intercept off, nothing held | (none) | `HEXE · Intercept off` |
| intercept on, nothing held | `on` | `HEXE · Intercept on` |
| N held (1–99) | `N` | `HEXE · Intercept on · N held` |
| more than 99 held | `99+` | `… · N held` |
| not connected | (none) | `HEXE` |

The badge background is the theme's `warn` token when HEXE sent a valid one (else Chrome's
default). A short flash (`…`, `!`, `?`, 2 s) covers it and then the count returns. The badge never
comes from a page.

## 2. The TUI side of `hexe.go` (gap G7)

### 2.1 What the user sees

`hexe.go {to, context?}` becomes one new request, `AppRequest::GoLens { lens, context }`, handled
like `shell.go_menu` rows (go to the lens, keep its tabs, cursor and view), plus the context:

| `to` | Context | In HEXE |
|---|---|---|
| traffic | `{host}` | Traffic, **adds** a host filter chip `host: shop.example` to the user's filters (it never clears them: dropping a view the user built is worse than an empty list; an empty result already says `{history.filter.clear}`). Removing the chip is the chip's own action. BX5 replaces the host filter by selecting the page's row |
| held | none | Held (its own empty state when nothing is held) |
| map | `{host}` | Map, the tree expands to that host entity and selects it (the `graph.pivot` target). A host not in the graph opens Map unmoved and the toast says `not mapped yet`. **A jump never creates an entity** |
| findings, jobs, apprentice | none | that lens |
| signals | none (BX7 adds sightings) | Signals |
| settings | none | Settings |

### 2.2 The toast

`From the browser · <Place>[ › <what>]`, e.g. `From the browser · Map › shop.example`, `From
the browser · Map › shop.example not mapped yet`, `From the browser · Held`. Normal info toast
(`text`), 44-cell budget: the host is cut in the middle with `…`, the fixed words never. It never
takes focus and rings no bell. HEXE cannot raise its terminal window, so the popup's
`Opened in HEXE` and this toast are the two ends of one cue. The handler also logs each jump.

### 2.3 When HEXE cannot take the jump

**Rule: if `Esc` would first close something else, HEXE refuses with `busy` and moves nothing.**
That covers every dialog and modal overlay (confirm, scope gate, palette, help, menus, insertion
reveal, a lens's own modal) and an open line prompt. Reply `error busy`, counted in the browser's
Jobs item like other refusals; the popup says `! HEXE is busy · close its dialog first`.
Why not queue: the user is looking at the browser, so a jump applied later, when they answer
HEXE's dialog, moves the screen under them with no cause. Why not toast only: a toast under a
modal is hidden and the jump would half-happen. Refusing is visible at the one place the user
is looking. Non-modal surfaces (the tutorial card, a tip, the rail, an open Apprentice window)
do not block; the tutorial step is not completed by a browser jump. No project open: `no_project`.

## 3. Keymap (gap G8)

### 3.1 Contexts

Checked 2026-12-13: no `Context::Browser*`, no legacy alias and no table named `browser` or
`browser_menu` in `keymap.default.toml` or `legacy.rs`; `BrowserCmd` is an action, not a context.
Names are kept. They are **remote contexts**: the TUI dispatcher never resolves them (they are
not in any context's inherit chain, so they cannot shadow `[global]` and `[global]` cannot shadow
them); `config.toml`'s `[browser]` table is another file. Both appear in the help overlay.

```toml
[browser]            # Chrome shortcuts, written into the manifest
"glass.menu"      = "alt+g"
"glass.intercept" = "alt+t"
"glass.recast"    = "alt+r"
"glass.scope"     = "alt+a"

[browser_menu]       # the menu letters (the left column mirrors [go_menu])
"glass.row.traffic" = "t"   "glass.row.held" = "h"   "glass.row.map" = "m"
"glass.row.findings" = "f"  "glass.row.signals" = "s" "glass.row.jobs" = "j"
"glass.row.apprentice" = "a"
"glass.row.recast" = "r"    "glass.row.ritual" = "i"  "glass.row.intercept" = "n"
"glass.row.scope" = "d"     "glass.row.capture" = "p" "glass.row.watch" = "w"
"glass.row.settings" = "e"
```

### 3.2 Lint

- `[browser]`: a chord must be valid for Chrome (ctrl or alt, optional shift, one letter, digit
  or Comma/Period/Home/End/PageUp/PageDown/Space/arrow key); unique within the context; at most
  four (Chrome's limit for suggested keys). An invalid or duplicate entry is dropped with a
  load notice naming it (`[browser] glass.scope "f5" is not a Chrome shortcut (needs ctrl or
  alt) · using alt+a`) and the default restored.
- `[browser_menu]`: one `[a-z0-9]` character, no modifier, not `esc`, not a navigation key;
  unique within the context (a default-table test, like `[go_menu]`'s, plus the loader's
  duplicate notice for a user file). Test: the seven lens rows' defaults equal `[go_menu]`'s.
- The `Alt+*` defaults are checked once against Chromium's Linux shortcuts (BX3 spike; the
  design lists it open): a collision is reported before the default is kept.

### 3.3 Help overlay and palette: "HEXE's browser"

Help gets one section, **HEXE's browser**, built from the live keymap, in two blocks: the four
Chrome shortcuts as `Alt+G  Open the HEXE menu (in HEXE's browser)`, and the menu letters in two
columns as the popup draws them. The section's note: `These keys work in HEXE's browser, not in
this window · everything is also a row of the menu`. The menu letters are the alternates: every
shortcut row is reachable from `Alt+G` and a letter. Palette: one row per `glass.*` id, titled
`HEXE's browser › Menu`, `… › Intercept on/off`, `… › Recast this page`, `… › Add host to
scope`, and `… › Traffic` … `… › Settings`, category `Proxy` (as the other `browser.*`
actions), chord shown with the suffix `(in the browser)`. These rows are **not runnable**: Enter
explains in a toast (`Press {glass.menu} inside HEXE's browser`; with no chord, `Open the menu
from HEXE's browser toolbar`). Not running a TUI action avoids a second meaning for the same
name. Agent exposure: `Never` (they only describe keys).

### 3.4 How a changed key reaches the browser

- **Menu letters** travel in `status.menu.letters`; the popup draws what it receives, so a
  rebound letter shows the **next time the menu opens**, without relaunching.
- **Chrome shortcuts** are written at launch into the manifest's `suggested_key`; for a kept
  profile (Chrome may ignore changed suggestions after first install, **U**) HEXE also seeds the
  profile's stored shortcut entries. A change while the browser runs applies at the next launch,
  and HEXE says so once: toast `Browser shortcut changed · applies the next time HEXE's browser
  opens`.
- **The footer is the truth.** It lists `chrome.commands.getAll()`, never HEXE's wish. A
  command with no key reads `intercept: no key`; when Chrome's key differs from
  `status.menu.keys`, it shows Chrome's and a muted `· keymap says Alt+X, on relaunch`.
- **`Alt+R` (BX5)** sends this page's request to Recast at once, no popup: the worker looks the
  page up (`history.find`), then `recast.open {history_id}`; the badge shows `✓` for 2 s and
  HEXE's toast `Recast #N · from the browser · not sent` is the feedback. When it cannot (not
  connected, not a web page, refused, not found, out of scope, `busy`), the popup opens
  (`action.openPopup`, **U**: Chrome 127+) on Recast with its reason or error in the footer;
  where `openPopup` fails, the badge shows `!` for 2 s. `Alt+G` is `_execute_action`.
- **`Alt+T` (BX4)** flips HEXE's intercept at once (`intercept.set {on: !status.intercept.on}`),
  no popup: the badge (§1.8) and HEXE's toast are the feedback. Not connected, or HEXE answers
  an error (`busy`): the popup opens on Intercept with the reason or `! HEXE is busy · close its
  dialog first`; where it cannot open, the badge shows `!` for 2 s.
- **`Alt+A` (BX4)** opens the popup straight on Add to scope's D9 choice (§5.2). Where
  `openPopup` fails it asks for the exact host (`subdomains: false`) and the badge shows `?` for
  2 s (HEXE now asks); not connected or not a web page: `!`.

## 4. Context menus

Parent `HEXE`, children below, all from the worker (never a page). Items are `enabled:false`
with the reason in the title, not hidden, so the right-click always explains itself.

| Child | Shows on | BX3 |
|---|---|---|
| `Show in Traffic` | page, frame, link | BX5: the page's (frame's) own row when HEXE has it (`traffic.show`), else the host (`hexe.go traffic {host}`); a link: its host |
| `Send to Recast` | page, frame, link, form field (`editable`) | BX5 (§8): a **link** → GET template; a click **in a form field** → that form; else the page's (frame's) own request. Badge `✓` 2 s, `!` when it could not |
| `Send to Ritual` | the same | the same, into Ritual |
| `Add host to scope` | page, link (the link's host) | live since BX4: `scope.add_host {host, subdomains: false}`, the exact host (parents and wildcards are the popup's D9 choice); badge `?` for 2 s while HEXE asks, `!` on an error |

On `http://hexe/` or a non-http(s) page the parent shows one disabled child `HEXE's page` /
`not a web page`. While the bridge is down every child reads `not connected`.

## 5. Intercept and scope from the browser (BX4)

**Rule: the browser asks, HEXE decides.** Both verbs go through the app (rule 3) exactly as the
operator's own keys do; the scope never changes without the operator's answer in HEXE; under
anything `Esc` would close first (§2.3) both answer `busy` and change nothing.

### 5.1 Intercept (D14)

- **Row.** `Intercept` (letter `n`) in "This page", detail = the switch: `off`, `on · all of
  HEXE`, or with held requests `on · off forwards N` (what running it will do). `–` while
  unknown.
- **Run** (row, `n`, click, `Alt+T`): `intercept.set {on: !now}`. HEXE runs
  `Action::ToggleIntercept` through `AppState::apply` (the `Ctrl+T` path: the Proxy tool toggles,
  so an edited held request goes out **with** its edits; turning off forwards every held request
  without a prompt, decision 2026-12-06). Reply `{on, forwarded}` (`forwarded` = held requests
  released; 0 when turning on or when it already was in that state).
- **Popup footer** after the reply, then the popup closes (600 ms): `Intercept on · all of HEXE`,
  `Intercept off · forwarded N`, `Intercept off`.
- **HEXE's toast.** When the Proxy tool said what turning off sent (`Intercept off · 1 held
  request forwarded · {lens.traffic} shows it`, or the edited-messages toasts), that toast
  stands: it names the count and is the "toast `forwarded 1`" of design §12. Otherwise HEXE toasts
  `From the browser · Intercept on` / `From the browser · Intercept off`. The status bar's
  intercept indicator follows the engine as for `Ctrl+T`.
- **Held**: menu `h` (BX3's `hexe.go held`).

### 5.2 Add to scope: the parent-domain choice (D9)

Running Add to scope (row, `d`, click, `Alt+A`) on `https://a.shop.example.co.uk/` replaces the
two columns with the choice (no public-suffix list: every parent down to two labels, each as
`exact` and with its subdomains, the page's own host first):

```
┌ HEXE · acme · a.shop.example.co.uk · out of scope · Intercept off ───────────────┐
│ Add to scope · HEXE asks you to confirm                                          │
│ ▸ 1  a.shop.example.co.uk   exact                                                │
│   2  a.shop.example.co.uk   and its subdomains                                   │
│   3  shop.example.co.uk     exact                                                │
│   4  shop.example.co.uk     and its subdomains                                   │
│   5  example.co.uk          exact                                                │
│   6  example.co.uk          and its subdomains                                   │
│   7  co.uk                  exact                                                │
│   8  co.uk                  and its subdomains                                   │
├──────────────────────────────────────────────────────────────────────────────────┤
│ Alt+G menu · Alt+T intercept · Alt+R Recast · Alt+A scope        letter · Esc    │
│ digit or Enter picks · Esc back                                                  │
└──────────────────────────────────────────────────────────────────────────────────┘
```

- **Keys**: a digit `1`–`9` picks that row; `Up`/`Down`/`Home`/`End`/`Tab` move; `Enter`/`Space`
  pick the focused row; `Esc`, `Backspace` or `Left` go back to the menu (here `Esc` does not
  close the popup). **Mouse**: click a row. The digit cell is drawn like a letter key cell.
- An IP address, `[v6]` literal or one-label name (`localhost`, `web_app`) has one rule only
  (exact): no choice is shown, the ask goes straight out. `co.uk` is offered: HEXE has no
  suffix list, and the operator reads the dialog (§5.3) before anything changes.
- A pick sends `scope.add_host {host, subdomains}` (`subdomains` = the wildcard row) and shows
  `…` on it. Replies:

| Reply | Popup footer (popup stays open) |
|---|---|
| `pending_operator {host, subdomains}` | `Asked in HEXE · answer there` |
| `ok {host, status: "in"}` | `Already in scope · <host>` |
| `error denied` (excluded) | `! excluded in HEXE · remove the rule there` |
| `error busy` | `! HEXE is busy · close its dialog first` |
| `error bad_body` | `! HEXE said no · bad_body` |

- When the operator answers, `event.scope_decision {host, subdomains, accepted}` arrives; an
  open popup's footer reads `In scope · <host>[ and its subdomains]`, or `Not added · …` in
  `warn`. The header's scope word follows the `event.scope_changed` re-check.

### 5.3 The question in HEXE (G2)

HEXE's browser is not the operator's hand in HEXE, so **every** browser ask is a question, even
with a scope already set (unlike Target's own `Add host to scope`, which asks only for the first
include). `AppRequest::IncludeHostFromBrowser` reaches Target, which opens:

```
┏ Add to scope? ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃                                                        ┃
┃               HEXE's browser asks to add               ┃
┃             shop.example and its subdomains            ┃
┃    Intercept and the scope filters follow it at once   ┃
┃            Tab, Enter adds it · Esc cancels            ┃
┃                                                        ┃
┃             [ Add to scope ]   [ Cancel ]              ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- Line 2 names what goes in (host cleaned for display, 44 cells): `<host>` or `<host> and
  its subdomains`. Only the host is cut, never ` and its subdomains`, and the cut keeps a short
  head and the tail labels (`target…qqqq.attacker.net`), because the tail names the domain that
  owns the host (BX4 security review). Line 3: with an empty scope `Only it will be in scope · tools run there
  unasked` (it fits the dialog whole, QA-2966), else `Intercept and the scope filters follow it at once`.
- It **arrives on its own**, so it takes no `y`/`n` accelerators and has a 1 s input grace
  (`Dialog::grace`, as Ritual's scope gate): a key typed into HEXE in that second cannot answer
  it; `Esc` always cancels. `Cancel` is the default button (BX4 security review: an Enter meant for a
  field in HEXE, typed just after the grace, must not widen scope); `Tab` then `Enter` adds. Mouse: the two buttons.
- **Yes**: `Exact(host)`, plus `*.host` with subdomains (a wildcard alone leaves the apex
  out), through Target's `add_rules` + `commit`: the usual toast `In scope · <host> · {target.scope.undo}
  undoes`, and `target.scope.undo` takes it back (the page then checks `out` again).
  **No** (Cancel, `Esc`, an extra button, the question withdrawn because another dialog could
  not open or the project closed): nothing changes; the decision push says `accepted: false`.
- Not asked: already in scope (with subdomains: the wildcard rule is there too) → `ok
  {status: "in"}`; excluded by a rule → `denied`; a host that cannot be a rule → `bad_body`.
- A `scope.add_host` that arrives after the bridge gave up (2.5 s) is dropped, never shown.

### 5.4 Reading the scope: `scope.check` and the generation

- `scope.check {urls: [≤64]}` → `ok {generation, results: [{url, status, why?}]}` (an object, not
  the design's bare array, so it can grow). `status`: `excluded` (an exclude rule matches),
  `refused` (this browser's listener would refuse it now: HEXE's own port, link-local,
  self-traffic, or out of scope with `[browser] block_out_of_scope`; `why` is the listener's tag:
  `own-port`, `link-local`, `self-traffic`, `out-of-scope`), `in`, `out`. A URL that is not
  absolute http(s), over 8 KiB, or more than 64 URLs: `bad_body` naming `urls`.
- `status.scope_generation` grows by one whenever the scope HEXE holds differs from the one last
  seen (any path: Target, Settings, a file reload); the engine pushes `event.scope_changed
  {generation}` with the next status tick (≤ 1 s). The popup re-checks its page when the URL or
  the generation changes, never more.

### 5.5 What a page cannot do (R3-1)

The worker admits a message only through `background/origin.js`'s `Gate`: the popup's port
(`call` with one of `hexe.go`, `intercept.set`, `scope.add_host`, `scope.check`), a command and
a context-menu click. Any runtime message or port from a content script or page that asks for
anything else, a forged `{type: "intercept.set"}` included, is dropped and counted; the popup's
footer shows a muted `refused N messages from pages` when N > 0. No content script exists yet
(BX6/BX7 add them), so today a page's `postMessage` reaches nothing at all.

## 6. Tree schema (rule 10)

The popup is a browser page, not a TUI surface; its rows map to Actions in §1.7. TUI-side:

```text
Region "HEXE's browser" (help overlay section)           #help:glass   context=global
├─ DescriptionList "Browser shortcuts" → Term «Open the HEXE menu» / Definition «Alt+G»
│     one pair per [browser] id; actions glass.* listed, not runnable (Origin::Trusted)
└─ DescriptionList "Menu letters" → Term «Traffic» / Definition «t» …  one pair per [browser_menu] id
ListItem "HEXE's browser › Intercept on/off" [disabled=«in the browser»] {glass.intercept}  #palette:glass.*
Alert «From the browser · Map › shop.example»            (transient, under #status)
└─ Text «shop.example» Origin::Target                    #toast:host   (page-reported, escaped, cut)
Chip "host: shop.example" Origin::Target {history.filter.clear}   #traffic/filter:host   (Traffic opened with a context)
EntityRef(host) «shop.example» [selected] {graph.pivot}  #entity:host:…  (Map opened with a context)
```

`GoLens` with a context adds no node kind: it sets existing state (a filter chip, a selection).
No new `HitTarget` kind; no render path reads `AppState` directly. Target-controlled text: the
host in the toast and chip (from a tab URL). `hexe.go` is not reachable by the Apprentice (it is
a bridge verb with no `Action` an agent can call); it moves a view and nothing else: no traffic,
no scope change. A tree snapshot beside the cell snapshots: help section, palette rows, toast.

BX4 (from the browser):

```text
Dialog "Add to scope?"                                    #dialog:<id>   modal, under #overlay
├─ Text «HEXE's browser asks to add»
├─ Text «shop.example and its subdomains» Origin::Target  (page-reported host, cleaned, cut)
├─ Text «Intercept and the scope filters follow it at once»
├─ Button "Add to scope" [default] {dialog.confirm}       (swallowed for 1 s: input grace)
└─ Button "Cancel" {dialog.cancel}
Alert «From the browser · Intercept off»                  (transient, under #status)
Alert «In scope · shop.example · {target.scope.undo} undoes»   (after yes)
```

BX4 adds no node kind and no `HitTarget`: the question is the existing confirm `Dialog`, the
toasts existing `Alert`s. Target-controlled text: the host in the dialog. **Agent surface:**
the dialog's buttons answer a scope change, so the Apprentice cannot press them (rule 10:
nothing that changes scope is reachable through the tree's agent surface); `intercept.set` and
`scope.add_host` are bridge verbs with no `Action` an agent can call. No tree code exists for
dialogs yet (Phase ST ports them), so the tree snapshot waits for that port; the cell snapshot
is `glass_scope_ask` (80×24 and 200×60).

BX5 (send to HEXE, §8): Recast is on the tree (ST2), so its preloaded tab adds one node:

```text
TabPanel "#3" #recast-tab:3
├─ Label "From the browser" = «page #12 · GET https://shop.example/cart · wire bytes, not sent»
│     Origin::Target (the request line and the page are page-reported; capped, escaped)   #from
├─ EntityRef "Target" …                                   (as any Recast tab)
└─ …
Alert «Recast #3 · from the browser · not sent»           (transient, under #status)
Alert «From the browser · Traffic › #12»                  (traffic.show)
```

The `Label` has **no action** (it says where the bytes came from; nothing to run), is drawn by
the `label` role renderer (one muted row, value cut in the middle so `not sent` stays), and
records its rect in the layout map; no `HitTarget` kind is added. Ritual has no tree yet: its
Template pane title reads `Template · browser form (POST multipart)` (HEXE's words
and the kind only). **Agent surface:** `recast.open`, `ritual.open`, `traffic.show` and
`history.find` are bridge verbs with no `Action` an agent can call; the new node offers
nothing. Tree snapshot `tree__recast__from-browser`; cell snapshots `glass_send_recast`
(80×24, 200×60) and `glass_send_ritual` (80×24).

## 7. Tests

`node --test`: letter-in-name highlight and the key-cell fallback; row state for each §1.5
reason; theme sanitising; one handler for click and letter; Tab order; footer from a faked
`getAll`. Rust: lint tests (§3.2), `status.menu` shape, `hexe.go` for every `to` incl. `busy`,
the toast text and cut, tree snapshot, 80×24 / 200×60 snapshots of help and palette.
Manual: design §12 BX3, plus `Esc`, the busy case with a dialog open, Tab order, forced colours.

BX4: `node --test` for the Intercept row and detail, the badge, the scope reasons and header
word, the D9 choices (`a.shop.example.co.uk`, IPs, one-label names), the reply and decision
texts, the pushes moving the bridge state, and the `Gate` dropping and counting a forged
`intercept.set`. Rust: `decide_path` equals `decide` for every case of the listener's table;
the handler's `scope.check` (in/out/excluded, refused with why against a live listener, bad
`urls`), the generation, the tick's pushes, `intercept.set` and `scope.add_host` (pending, then
the decision push for yes, no and withdrawn; the immediate answers; D9 body checks; no project);
"every type gets a reply"; the `Pusher` and QA-2963's log line; through the whole app with a
real engine: intercept on, a held request, off forwards it (`forwarded: 1`, the Proxy toast),
`busy` under the palette for both verbs, the question shown (insta 80×24), its grace, yes adds
two rules, asked again is `AlreadyIn`, undo returns `out`, `Esc` declines, excluded is not
asked, a late ask is dropped. Manual: design §12 BX4.

BX5: `node --test` for the page log (main and sub frames, redirects, caps, restore), the
`history.find` body and answers, the send bodies (link and form schemes, provenance), the form
reader (focused field's form, the only form, files without contents, caps, self-contained for
`executeScript`), the Recast/Ritual reasons and details, the context items, and R3-1 (a page
cannot pass a send verb through the `Gate`; the worker's `onMessage` calls nothing;
`executeScript` only on the context-menu path). Rust: the template builder (each encoding,
caps, proptests over hostile fields: never a panic, never a header or line from a field, the
body round-trips); the handler's `history.find` (this browser's rows only, closest first,
window, ≤ 5, refused with `why`, excluded, no browser, bad bodies), `recast.open` /
`ritual.open` (exact wire bytes, link with session, form multipart and GET, every bad body,
`busy`), `traffic.show`, "every type gets a reply", and that history does not grow; through
the whole app: the preloaded tab with its line (insta, tree snapshot), Ritual's title,
Traffic selected, `busy` under a dialog, a late send dropped. Manual: design §12 BX5.

## 8. Send to HEXE (BX5)

**Rule: the browser points, HEXE prepares, the operator sends.** Every path below opens a
preloaded tab or selects a row; none sends traffic or changes the scope (rule 9, the bridge
invariant `sends_to_target() == false`, checked by a test for each new verb).

### 8.1 Which request is "this page's"

- The worker keeps, per tab and frame, the **document request** webRequest saw (`main_frame`,
  `sub_frame`; observe only, no blocking): method, URL, start time (`timeStamp`, ms). A
  redirect's next request replaces it; a closed tab is forgotten; at most 256 are kept and they
  survive the worker sleeping (`storage.session`). The record counts only while its URL
  (fragment aside) is the one the tab or frame shows now: a back/forward-cache restore or a
  `history.pushState` makes no request, so the page then reads `not recorded · reload the
  page` instead of another page's answer (QA-2990).
- `history.find {method, url, started_ms, window_ms: 5000}` → `ok {rows: [{history_id,
  status, started_ms}], total}` (an object, so it can grow; the design's bare list is `rows`).
  HEXE looks only at **this browser's** rows (source `Proxy`, the live managed listener's
  port), with exactly that method and URL (path and query; no fragment), inside the window,
  **closest in time first**, at most 5 (`total` counts all). `window_ms` above 10000 is
  `bad_body`.
- A URL the listener refuses (`scope.check`'s `refused`) is `error not_recorded {why}`: it has
  no row. An excluded URL, or one outside a non-empty scope, is `error out_of_scope` (an empty
  scope holds everything, as Traffic's in-scope filter reads it).
- The popup asks once per URL and scope generation when it opens (like `scope.check`); `Alt+R`
  and the context menu ask when they run.

### 8.2 What the user sees

| Answer | Recast / Ritual row | Traffic row | `Alt+R` |
|---|---|---|---|
| not asked yet | enabled, no detail; running it says `looking for this page in HEXE… try again` | `this host` | — |
| one row | `this page` | `this page` → `traffic.show` | opens Recast, badge `✓` |
| N rows | `1 of N` (the closest) | `this page` | the closest |
| `rows: []` | disabled `not recorded · reload the page` | `this host` → `hexe.go` | popup on Recast: `! not recorded · reload the page` |
| `not_recorded` / `scope.check` refused | disabled **`refused · not recorded`** (Add to scope stays enabled when the refusal is the scope: adding is the fix) | `this host` | popup: `! refused · not recorded` |
| `out_of_scope` | disabled `out of scope` | `this host` | popup: `! out of scope · add the host first` |

After `ok` the footer reads `Opened in HEXE · Recast · not sent` (600 ms, then the popup
closes); `busy` and the other errors as §1.4. In HEXE: Recast (or Ritual) comes to the front
with the new tab focused on its request; toast `Recast #3 · from the browser · not sent`
(`Ritual #2 · from the browser · not sent`); `traffic.show` selects the row in
Traffic and toasts `From the browser · Traffic › #12`. Under anything `Esc` would close first,
all three answer `busy` and nothing opens (§2.3); a send that arrives after the bridge gave up
(2.5 s) is dropped.

### 8.3 Link and form templates

- **Link** (`recast.open {link: {url}}`): `GET <path?query>` built by `recast::template` (L7):
  the newest same-origin **in-scope** row of the history lends its session headers (`Cookie`,
  `Authorization`, `User-Agent` …; body and conditional headers dropped), else a bare GET.
  `http(s)` only (`javascript:`, `mailto:` are not offered: the badge shows `!`).
- **Form** (`recast.open {form: {action, method, enctype, fields}}`): the extension reads the
  form **of the field the user right-clicked** (else the page's only form) with one
  `chrome.scripting.executeScript` in that frame, started by the click; `FormData` gives the
  fields in document order as the browser would submit them (no submitter button). HEXE builds
  (`bridge::template`, WHATWG encoding): **GET** replaces the action's query with the
  urlencoded fields; **POST** `application/x-www-form-urlencoded` (also any unknown enctype),
  **`multipart/form-data`** (boundary `----HexeFormBoundary` + 16 random characters, `"` CR LF
  in names as `%22 %0D %0A`) or `text/plain`; newlines as CRLF; UTF-8. Headers: the session
  template's, plus `Origin` (the page's origin) on POST, `Content-Type` and `Content-Length`.
  **File inputs carry their name and type, never their contents** (the extension does not read
  the user's files); the line says `1 file left out`. Caps: 256 fields, names 1 KiB, values
  64 KiB, 512 KiB built (`too_large` past it); the reader keeps under them.
- Both: the target URL must be in scope (as §8.1); `dialog` forms are refused (`bad_body`).

### 8.4 Provenance in Recast and Ritual

A Recast tab opened from the browser shows one muted row above its panes, from the tree's
`Label` (§6): `From the browser · page #12 · GET https://shop.example/cart · wire bytes, not sent`,
`From the browser · link · GET https://shop.example/next · built, Cookie carried, not sent`,
`From the browser · form (POST multipart) · POST https://shop.example/login · on
https://shop.example/signin · built, 1 file left out, not sent`. The request line and the page
are the page's text: capped (URLs 2 KiB), escaped (hidden characters as `·`), cut in the middle
so `not sent` always shows. It has no action; it stays while the tab lives (an edit does not
make the origin untrue). Ritual's Template pane title names the kind only (§6).

### 8.5 What a page cannot do (R3-1) and permissions

- `traffic.show`, `recast.open`, `ritual.open` leave the worker only from the popup's port, a
  command (`Alt+R`) or a context-menu click; `history.find` too (a read, but it names history
  ids). The worker's `runtime.onMessage` acts on nothing; the `Gate` drops and counts a page's
  forged verb (tested).
- The form is read only after the user's context-menu click, by a one-shot `executeScript` in
  the isolated world (no content script is registered, no page listener exists). A page can
  change what its form holds (it is page data, marked untrusted) but cannot start a read or a
  send.
- **No new permission.** BX2's manifest already has `webRequest` (observe), `scripting`,
  `tabs` and `<all_urls>` (design §6); BX5 uses them and adds nothing (no `activeTab`, no
  `webRequestBlocking`, no `debugger`). Decision in `docs/design/decisions.md`.

## Open questions (answered 2026-12-13: the recommendations are taken)

1. **Traffic row label before BX5**: `this host` (truthful) vs the design's `this page`.
   Recommend `this host`, relabel in BX5.
2. **Alt+T/R/A in BX3**: open the popup with the reason (recommended) vs not declare them
   until their phase. Declaring now lets the keymap, help and lint ship once.
3. **Settings row target**: plain Settings (recommended) vs Settings › Browser.
4. **Signals count wording**: `unseen` (today's meaning) until BX7 adds sightings.

## Tutorial checklist
- Main tutorial:  none · the tutorial must work with no browser, and the menu is drawn by the browser, with no anchor the TUI records
- First visit:    none · the popup is a browser page; its footer lists its own keys
- Live tip:       the first `From the browser` jump → "HEXE's browser moved you here · it sent nothing · {glass.menu} in the browser lists every jump" (once, `tip.dismiss_forever` applies). BX4 adds none: the scope question explains itself (`HEXE's browser asks to add …`), and the intercept change is the same switch `Ctrl+T`'s tutorial step already teaches, named by its toast
- Practice:       none · a practice task would need a running Chromium (not always installable); the existing practice task "open HEXE's browser and add a refused host" stays the browser's only one
- Last card/help: glass.menu — opens the HEXE menu inside HEXE's browser (never a hard-coded key; the row reads its chord from the `[browser]` context and shows `in the browser`)
- Data and test:  the steps are in the tutorial data and the tutorial test passes (the tip's trigger and the last-card row are added in BX3; a headless test fires `AppRequest::GoLens` with a context and expects the tip once). BX4 adds no step, tip, practice task or last-card row (the `glass.menu` row already leads to Intercept and Add to scope), so the tutorial data is unchanged and the tutorial test stays green. BX5 adds none either: Main tutorial `none` (no browser in the tutorial), First visit `none` (the preloaded tab's `From the browser` line and the toast explain it; Recast's own first visit still applies), Live tip `none` (the BX3 `browser-jump` tip already says the browser sends nothing, and the toast says `not sent`), Practice `none` (needs a running Chromium), Last card `none` (the `glass.menu` row leads to Recast and Ritual); the tutorial test stays green

# Hexglass: shortcuts and the HEXE menu (BX3), scope and intercept from the browser (BX4), send to HEXE (BX5), capture state (BX6), canary sightings and Oracle pairing (BX7), logins, Replay as and tags (BX9)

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

**Scope of BX6** (§9; design capability 3, D4, G4). Live: the Capture state… row `p` with its
three choices (keys and digests / also values / save as credential), the context menu's
`Capture state`, `Capture values` and `Save as credential`, the `capture.state` and
`credential.offer` verbs, the browser-observation store, what lands in the Map (cookies,
client storage, never-requested endpoints) and the toasts. **A capture is always the user's
explicit act on an in-scope page; nothing is read or kept on page load.**

**Scope of BX7** (§10; design capabilities 4 and 5, G5, G6). Live: the Watch canaries row `w`
(per site, **off until the user turns it on**, in scope only), the first content scripts (sink
hooks in the page's world, a relay in the isolated world; the list of canaries stays in the
worker), `canary.watchlist`, `canary.sighting`, `event.canary_changed`, the sightings store, the
`browser DOM` view of Signals › canary with the page link, pairing a canary with an Oracle
payload (`canary.toml` `oast`), the self-trigger guard and the one finding draft the user makes
from a paired sighting. **A sighting reports; nothing sends, and no finding is filed on its own.**

**Scope of BX9** (§11; user request 2026-12-30). Live, on in-scope pages: *Replay as…* `y` opens
HEXE's Replay-as view on the page's own request, *Save login as…* `l` keeps the page's session as
a named Replay-as identity, *Tag…* `g` tags the page's exchange; the same three in the context
menu. **Nothing is sent, and no identity or value ever comes back to the browser.**

## 1. The popup = the HEXE menu

### 1.1 Layout (real size)

One page, `menu.html`, monospace 13px, width `78ch` (about 620 px, under Chrome's 800 px cap),
height by content (about 350 px, under the 600 px cap). Opened as a tab it stacks to one column
below 60ch. Colours are HEXE's tokens (§1.6); the card has a rounded `border` frame, and `accent`
borders while it is the only thing focused (always).

```
┌ HEXE · acme · shop.example · out of scope · Intercept on (all of HEXE) · 2 held ┐
│ Lenses                       │ This page                                        │
│ ▸ Traffic  this page      t  │   Recast             this page                r  │
│   Held     2              h  │   Ritual             this page                i  │
│   Map      this host      m  │   Replay as…         this page                y  │
│   Findings 3              f  │   Save login as…     an identity in HEXE      l  │
│   Signals  1              s  │   Tag…               this page                g  │
│   Jobs     0              j  │   Intercept          on · off forwards 2      n  │
│   Apprentice 2            a  │   Add to scope       asks in HEXE             d  │
│                              │   Capture state…     keys and digests         p  │
│                              │   Watch canaries     off                      w  │
│                              │   Settings                                    e  │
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
  BX6: Capture reads `keys and digests` (what its first choice sends); nothing is read from
  the page before the row runs. BX7: Watch reads `off`, `on · this site` or `on · N seen`
  (§10.1); an in-scope site is on by default while HEXE has an active canary (§10), and
  turning it back on watches from the next load.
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
`out of scope` (Capture, BX6: any page that is not `in scope` by `scope.check`, an empty
scope included; adding the host is the fix) · for Replay as and Tag (BX9): the reasons of Recast, and `out of scope` for any page that is not
`in scope`; for Save login `out of scope` only (it needs no recorded request)
· `out of scope`, `no canaries` (Watch, BX7, §10.1; a watched site can always be switched off). **Intercept is HEXE-wide, not a page row** (BX4): it works on `http://hexe/` and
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
| Capture `p` | the §9.2 choice, then `capture.state {origin, page_url, values, cookies, storage, endpoints}` or `credential.offer {origin, from, name, value}` | none for a capture (the engine records; the app toasts and the Map reloads); `AppRequest::CredentialFromBrowser` for a credential (Target › Credentials, the add form prefilled, §9.5) | 6 |
| Replay as `y` | `replay.open {history_id}` | `AppRequest::ReplayAs` with `from` (Send and its question stay in HEXE) | 9 |
| Save login `l` | the §11.2 field, then `identity.save` | none (the engine keeps the identity; the app toasts) | 9 |
| Tag `g` | `tag.known` for the suggestions, the §11.3 field, then `tag.add {history_id, tag}` | none (the store tags the row, every list follows; the app toasts) | 9 |
| Watch `w` | the worker's own switch for the site (§10.1): registers or unregisters the content scripts; `canary.watchlist` on turning on | none (nothing in HEXE changes; sightings arrive as `canary.sighting`) | 7 |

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
| signals | none (BX7: sightings are Signals › canary's `browser DOM` view, §10.6) | Signals |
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
"glass.row.replay" = "y"    "glass.row.login" = "l"   "glass.row.tag" = "g"   # BX9, user decision 2026-12-31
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
name. Agent exposure: `Never` (they only describe keys). BX6 adds no row: `HEXE's browser ›
Capture state…` (`glass.row.capture`) and its letter `p` exist since BX3.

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
| `Capture state` | page, frame | BX6 (§9): keys and digests of the clicked frame's document; badge `✓` 2 s on `recorded`, `!` on an error (out of scope included) |
| `Capture values` | page, frame | BX6: the same with the values (the second explicit choice, D4); badge `✓` / `!` |
| `Save as credential` | page, frame | BX6 (§9.5): the page's best token to HEXE's credential form, which asks; badge `?` 2 s while HEXE asks, `!` when the page has no token or on an error |
| `Replay as…` | page, frame | BX9 (§11): the clicked page's (frame's) own request in HEXE's Replay-as view; badge `✓` / `!` |
| `Save login as…`, `Tag…` | page, frame | BX9: opens the menu on the field, for the clicked frame's document (the field names its host); badge `!` where the menu cannot open |

On `http://hexe/` or a non-http(s) page the parent shows one disabled child `HEXE's page` /
`not a web page`. While the bridge is down every child reads `not connected`. The three capture
children and BX9's three follow the active tab's `scope.check` (asked again when the tab, its URL or the scope
generation changes): anything but `in` disables them as `Capture state · out of scope`. A frame
of another origin is checked by HEXE when the item runs: `out_of_scope`, badge `!`.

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
footer shows a muted `refused N messages from pages` when N > 0. BX7 adds the first content
scripts (§10.3), only on sites the user watches: the relay passes `canary.sighting` and nothing
else; a page that makes it carry another type is dropped and counted.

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

BX6 (capture state, §9). The Map is not on the tree yet (ST5 ports it), so its additions are
specified here for that port and covered today by the Map's cell snapshots; the toasts are
existing `Alert`s and the credential form is Target's existing `Add credential` dialog:

```text
# The card of a port (a service row selected in the Map), sections as drawn:
EntityRef(port) «shop.example:443»
├─ Section "Cookies" N                                     (EntitySectionKind::PortCookies)
│   └─ ListItem «sid» {map.drill}                          Origin::Target (cookie name)
│        Value «from the browser · HttpOnly · Secure · ab12cd34» Origin::Hexe
│        Value «•••• (32)» [masked] {map.reveal_value}     Origin::Target, only after Capture values
├─ Section "Client storage" N  (new, BX6)                 (EntitySectionKind::ClientStorage)
│   └─ ListItem «local · token» [disabled=«captured from HEXE's browser»]   Origin::Target (key)
│        Value «1.2 KiB · JWT · 9f2c11aa»                  Origin::Hexe (size, shape, digest)
│        Value «•••• (812)» [masked] {map.reveal_value}    Origin::Target, only after Capture values
└─ …
# The Map's tree: a path the page named and nobody requested
TreeItem «/api/orders» [unseen] «found by browser»         Origin::Target (path)
Alert «From the browser · captured · shop.example · 3 cookies · 4 keys · 12 endpoints»
Dialog "Add credential" (Target › Credentials)            label, kind Token, hosts prefilled;
                                                          the secret masked; {dialog.confirm} saves
```

No new node kind and no `HitTarget` kind: storage rows are card rows (`Line::Row` with a
`Mask`, the existing reveal), the unseen path is the existing discovered-row machinery with the
source `browser`. Target-controlled text: cookie names, storage keys, paths, values. **Agent
surface:** `capture.state` and `credential.offer` are bridge verbs with no `Action` an agent can
call; an agent reading the world sees cookie and storage **names, sizes, digests and the JWT
flag**, and a value only where the operator chose `Capture values` (masked in the card as
traffic cookie values are); nothing in the tree starts a capture, and the credential dialog's
Save stays out of the agent surface like every dialog that writes a secret. Snapshots:
`glass_capture_card` (the port card with Cookies and Client storage, 80×24 and 200×60),
`glass_capture_unseen` (the never-requested path row); no tree snapshot until ST5 ports the Map.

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

BX6: `node --test` for the capture body builder (cookies with HttpOnly, digests, sizes, the
JWT flag, the values only with the choice, caps, endpoints from resources, forms and links, no
fragments, http(s) only), the page reader (self-contained for `executeScript`, a clobbered
form, a hostile return value reduced to data), the token pick for Save as credential, the
`recorded` and error texts, the Capture row (`out of scope` reason, detail, the three choices)
and the context items, and R3-1 (a page cannot pass `capture.state` or `credential.offer`
through the `Gate`; what the page reader returns can never pick a verb). Rust: the parser of
the untrusted body (unit cases for every field, a proptest: never a panic, caps hold, no value
kept without `values`); the store (scope filtering, digests vs values, per-origin replace,
endpoint union and caps, eviction, persistence across a reopen, a corrupt file set aside); the
graph feed (`Param(Cookie)` under the port's root endpoint with `Provenance` `browser`, the
`ClientStorage` component, endpoints `Discovered` by `browser`, idempotent on a re-sync); the
handler's `capture.state` and `credential.offer` (in scope only, `recorded {…,
dropped_out_of_scope}`, every bad body, no project, `busy` for the credential, "every type
gets a reply"); through the whole app: the toast, the Map card's two sections (insta), the
never-requested path, the prefilled credential form that saves only on confirm, and the world
after a project reopen. Manual: design §12 BX6.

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
  `chrome.scripting.executeScript` in that frame, started by the click; walking the form's controls (never `FormData`, which fires the page's `formdata` event, QA-2992) gives the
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

## 9. Capture state (BX6, G4, D4)

**Rule: the user captures, HEXE records, nothing sends.** A capture reads the page only when
the user picks a capture choice (the popup's `p` row, or a context-menu item), only on an
in-scope page, and records it in HEXE's browser-observation store. There is no content script
and no buffer filled on page load: the page is read by a one-shot `executeScript` started by
that choice (§9.7). Nothing is sent to a target and the scope never changes (`capture.state`
and `credential.offer` are bridge verbs with `sends_to_target() == false`).

### 9.1 What a capture reads (worker, `background/capture.js`)

| Part | How | Kept by default | With `Capture values` |
|---|---|---|---|
| Cookies | `chrome.cookies.getAll({url})` for the captured document's URL (BX2's `cookies` permission: **HttpOnly included**) | name, size, SHA-256 of the value, `HttpOnly`, `Secure` | + the value |
| `localStorage`, `sessionStorage` | read in the page's frame by the one-shot script; hashed in the worker (WebCrypto, so a plain-http page works too) | per key: the key, the value's size, SHA-256, a JWT-shape flag | + the value |
| Endpoints | the page's resource timing (`fetch`, `xmlhttprequest`, `beacon` entries), form actions (through `HTMLFormElement`'s getter: a field named `action` cannot clobber it), links (`a`/`area` `href`) and the document's own URL | the URL (no fragment) and how it was named: `fetch`, `xhr`, `form`, `link`, `page` | the same |

Caps (worker and HEXE alike): 64 cookies (name ≤ 256 B, value ≤ 4 KiB), 128 keys per storage
area (key ≤ 256 B, value ≤ 16 KiB; a longer value is hashed whole and its value left out with
`value_omitted`), 512 endpoints of ≤ 2 KiB, values ≤ 256 KiB in all. Only http(s) URLs leave
the page reader.

Hardening (BX6 review, 2026-12-19):

- **Only the checked document is read.** The worker asks `scope.check` on the frame's URL,
  then reads that frame's document (by `documentId` where the browser has one, else the frame
  id); **what the reader returns must be on the origin that was checked**, else nothing is
  sent and the footer says `! the page changed · open the menu again` (`navigated`).
  The body's `page_url` is the URL actually read, and HEXE checks the scope on it again.
- **Frame budget.** The serialized body stays under 896 KiB (HEXE takes frames of 1 MiB):
  endpoints are dropped from the end first, then values (marked `value_omitted`); the footer
  says how many (` · 40 endpoints left out (size)`, ` · 3 values left out (size)`). A frame over
  1 MiB is never sent: the worker's bridge refuses it at once with `too_large`
  (`! too much to capture · try Keys and digests`) instead of waiting for an answer.
- **Broken strings.** A name, key or URL with a lone UTF-16 surrogate is skipped, a value with
  one has it replaced by U+FFFD (the size and digest are what TextEncoder gives); both are
  counted (` · 2 broken strings fixed or skipped`). HEXE's decoder makes such an escape U+FFFD
  too and, when a frame still does not parse, names its id in the error, so a caller never
  waits for a timeout.
- **DOM clobbering.** The reader calls `Document.prototype`'s `forms` getter and
  `querySelectorAll` on the document, so `<img name="querySelectorAll">` cannot make it throw;
  the whole read is inside one `try` and returns what it got. The JWT flag is three base64url segments, the first starting `eyJ` (a
`Bearer ` prefix is skipped); it says "looks like a JWT", nothing more.

### 9.2 The choices (D4)

The `p` row opens a choice in the popup, the same list as Add to scope's (§5.2: digit, `Enter`,
click, `Esc` back):

```
┌ HEXE · acme · shop.example · in scope · Intercept off ─────────────────────────┐
│ Capture state · this page                                                      │
│ ▸ 1  Keys and digests     cookies, storage keys, endpoints · no values         │
│   2  Also values          cookie and storage values too · kept in HEXE         │
│   3  Save as credential…  a token of this page · asks in HEXE                  │
├────────────────────────────────────────────────────────────────────────────────┤
│ digit or Enter picks · Esc back                                                │
└────────────────────────────────────────────────────────────────────────────────┘
```

- **1 Keys and digests** (focused, the default): `capture.state` with `values: false`.
- **2 Also values**: the second, separate explicit choice; `values: true`. Its detail says the
  values are kept in HEXE (in the project, owner-only file).
- **3 Save as credential…**: §9.5. Nothing is recorded in the store.
- The context menu's three items are the same three choices, each one click.

Storage **keys, sizes, SHA-256 and the JWT flag are captured by default; values are not.** A
value reaches the credential store only through Save as credential, which asks in HEXE (D4).

### 9.3 The wire

```
{ "v": 1, "id": 21, "type": "capture.state",
  "body": { "origin": "https://shop.example", "page_url": "https://shop.example/cart",
            "values": false,
            "cookies": [ {"name": "sid", "size": 32, "sha256": "ab12…", "http_only": true, "secure": true} ],
            "storage": { "local":   [ {"key": "token", "size": 812, "sha256": "9f2c…", "jwt": true} ],
                         "session": [] },
            "endpoints": [ {"url": "https://shop.example/api/orders", "how": "fetch"} ] } }
→ { "v": 1, "re": 21, "type": "recorded",
    "body": { "cookies": 1, "storage_keys": 1, "endpoints": 12, "values": false,
              "dropped_out_of_scope": 2 } }
```

- `origin`: an absolute http(s) origin (no path, query or fragment), else `bad_body origin`.
- `page_url`: **required**, the http(s) URL of the document the browser read, on that origin
  (else `bad_body page_url`). It must be **in scope** (an include rule takes it and no exclude
  does; an empty scope holds nothing here, unlike Send), else `error out_of_scope` and nothing
  is recorded. The scope is checked on the page, not the origin's root, so a path include
  (`https://shop.example/app/`) takes a page under it and a path exclude refuses one, in HEXE
  as well as in the extension.
- `cookies` ≤ 64: `name` 1–256 B (a cookie-name token: no `=`, `;`, space or control), `size`,
  `sha256` (64 lowercase hex), `http_only`, `secure` (booleans, default false); `value` ≤ 4 KiB
  only with `values: true`: a `value` in a capture without it is `bad_body cookies` (the
  default never carries values, so a broken or forged worker cannot sneak one in).
- `storage.local` / `storage.session` ≤ 128 each: `key` 1–256 B, `size`, `sha256`, `jwt`,
  `value` ≤ 16 KiB only with `values: true`, `value_omitted` (boolean).
- `endpoints` ≤ 512: `url` absolute http(s) ≤ 2 KiB, `how` one of `fetch`, `xhr`, `form`,
  `link`, `page`. A URL HEXE cannot file (not http(s), user info, a host name it does not
  take) is skipped, not refused: a page's oddity does not lose the capture. Each is checked against the scope as the origin is: out of scope it is
  counted in `dropped_out_of_scope` and **never stored**.
- Values ≤ 256 KiB in all, else `too_large`. Unknown fields are ignored. The worker keeps the
  whole frame under 1 MiB (§9.1).
- `no_project` without a project. Every error is logged HEXE-side; "every type gets a reply"
  covers both new types. A capture needs no answer from the UI, so it is never `busy`.

### 9.4 What lands where in HEXE (G4)

The **browser-observation store** (`<project>/browser-observations.json`, owner-only, written
atomically off the UI thread) keeps one entry per origin: the latest capture's cookies and
storage (a new capture **replaces** them: what the user captured last is what HEXE shows) and
the union of the endpoints seen on it (≤ 512 per origin), with the capture time, the captured
page's path and whether values were kept. At most 64 origins; the one captured longest ago goes
first. **A reopened file is untrusted**: the caps, the values rule (a value only on a row whose
capture kept values) and the 64-origin cap are applied again and what fails is dropped (counts
logged, never values). **The Map reads it through the current scope**: an origin's cookies and
storage while its captured page is in scope, its endpoints that are in scope; the world and the
Map's extras read it off the UI thread (the UI thread only clones the store's handle). The example
project's temporary directory takes its captures with it (design D13). The world folds the
store in like its other sources (`graph::feed::browser`), on every capture and every rebuild:

- **Cookies** → `Param(Cookie)` under the port's root endpoint `(*, "/")`: the **same natural
  key as traffic**, so a cookie traffic carried and the browser captured is one node. Stamped
  `Provenance {browser}` (no `Seen`: the browser did not send a request) and a
  `BrowserCookie` component (size, digest, `HttpOnly`, `Secure`, the value only after Capture
  values). The port card's **Cookies** section lists it: `sid   in 4 requests · browser ·
  HttpOnly`, or `sid   from the browser · HttpOnly · Secure · ab12cd34` when only the browser
  saw it; a captured value is masked (`•••• (32)`) until `{map.reveal_value}`.
- **Storage** → a `ClientStorage` component on the port entity, drawn as the card's **Client
  storage** section, one row per key: `local    token     1.2 KiB  JWT  9f2c11aa`, the value
  masked when kept. Rows are selectable (for the reveal) and run nothing (`Enter` says
  `captured from HEXE's browser`).
- **Endpoints** → the Map's discovered machinery with the source `browser` (the extras read the
  store beside the asset tables; the world gets `Discovered {source: browser}` endpoints): a
  path the page named that no request reached shows as a **never-requested** row,
  `unseen · browser`, with `Found by  browser` on its card. Endpoints are filed under `GET` (a
  capture records no method), like the tools' discovered URLs.

### 9.5 Save as credential (D4)

The worker reads the page as for Capture values, picks **one** token (the first JWT-shaped
storage value, else a JWT-shaped cookie, else a cookie or key whose name says `token`, `auth`,
`session`, `sid`, `jwt`, `bearer`, `apikey` or `access` with a value of 8 characters or more)
and sends `credential.offer {origin, page_url, from: cookie|local|session, name, value}` (the value 1–2048
characters with no control character: what the form's field holds, so it is never cut; a longer
token is not offered).
None found: nothing is sent; the footer (or badge `!`) says `no token on this page`.

HEXE checks the page (`page_url`, required, on the origin) is in scope, then (unless something `Esc` would close is open: `busy`)
opens **Target › Credentials' Add credential form**, prefilled: Label `<name> · <host>`
(cleaned, cut), Kind `Token`, Hosts `<host>`, the secret (masked, never shown). The form is the
question: **nothing is saved until the operator saves it**; `Esc` drops it and the secret with
it. The reply is `pending_operator {name}` once the form is open; the popup says `Asked in
HEXE · save it there`. The store and the world never hold a value that came this way.

### 9.6 Toasts and popup answers

| Event | Popup footer / badge | HEXE toast |
|---|---|---|
| `recorded` | `Captured · 3 cookies · 4 keys · 12 endpoints` (+ ` · 2 out of scope` when > 0); badge `✓` 2 s; the popup closes after 600 ms | `From the browser · captured · shop.example · 3 cookies · 4 keys · 12 endpoints` (+ ` · 2 out of scope`, + ` · values`) |
| `recorded`, values | `Captured with values · …` | `… · values` |
| `pending_operator` (credential) | `Asked in HEXE · save it there`; badge `?` | the form opens; its save toasts `Credential saved · <label>` as ever |
| no token | `! no token on this page`; badge `!` | — |
| `out_of_scope` | `! out of scope · add the host first`; badge `!` | — |
| `busy` (credential only) | `! HEXE is busy · close its dialog first` | — |
| the page could not be read (a `chrome://` frame, a crashed tab) | `! could not read this page`; badge `!` | — |
| the frame navigated off the checked origin while it was read | `! the page changed · open the menu again`; badge `!` | — |
| the body would be over 1 MiB even without endpoints and values | `! too much to capture · try Keys and digests`; badge `!` | — |
| endpoints, values or broken strings left out | `Captured · … · 40 endpoints left out (size)` (` · 3 values left out (size)`, ` · 2 broken strings fixed or skipped`) | as `recorded` |

The host in the toast is the origin's host, page-reported text: escaped and cut in the middle
like `From the browser · Map › …` (§2.2).

### 9.7 What a page cannot do (R3-1), and permissions

- `capture.state` and `credential.offer` leave the worker only on the popup's port (a
  `capture` message naming the choice) or a context-menu click; both are control verbs in
  `origin.js` and `RequestType::is_control`. A content script or page that sends either (or
  `capture.buffer` dressed as one) is dropped and counted by the `Gate`.
- The page reader is a function the **worker** injects after the user's choice; it returns
  plain data, which the worker reduces to the fields above (strings cut, unknown fields
  dropped) before it builds the body itself. Whatever the page puts in the DOM can change the
  data, never which verb is sent or whether one is.
- `capture.buffer` stays unused; BX7's content scripts (§10.3) relay only `canary.sighting`.
- **No new permission**: `cookies`, `scripting`, `tabs` and `<all_urls>` are BX2's (design §6);
  no `activeTab`, no `webRequestBlocking`, no `debugger`. Decision in
  `docs/design/decisions.md`.

## 10. Watch canaries (BX7, G5, G6)

**Rule: watching is on by default for in-scope sites while HEXE has an active canary**
(design §6 and §13.1, confirmed by the user 2026-12-13 and again 2026-12-19). When a tab's
top frame navigates to a site (origin) that is in scope while the project has at least one
active canary, Hexglass registers its two content scripts for that site's pages. The menu's
**Watch canaries** row (`w`) turns watching **off** for that site; the choice is kept for the
browser session, and the row turns it back on. The scripts go when the user turns watching
off, when the site leaves the scope, when HEXE has no active canary left, and when the browser
closes (the registration does not outlive the browser session). Nothing is watched out of
scope or while there is no active canary.

Two edges: a tab already open on a site when the first canary becomes active is watched from
its next navigation (reload), and the hooks run in the page's own JavaScript world, where the
page can see them (threat model §10.3). The default is one switch, `WATCH_BY_DEFAULT` in
`background/watch.js`, applied in one place (`Watch.noticeVisit`); both values are tested.

A sighting **reports, it never sends**: `canary.watchlist` and `canary.sighting` have
`sends_to_target() == false`; neither changes the scope. **No manifest permission is added**:
registering and injecting the scripts uses BX2's `scripting` and `<all_urls>`.

### 10.1 The row

`Watch canaries  w` in the "This page" column (§1.1). Its detail:

| State | Detail |
|---|---|
| off for this site | `off` |
| on for this site | `on · this site` |
| on, sightings this browser session | `on · 2 seen` |
| on, the site spent its own rate budget, or the worker dropped ids it does not know | `2 seen · 41 dropped` (throttled plus unknown; `on · 41 dropped` before any sighting; counts past 999 read `999+`). The row's tooltip spells it out: `on · 2 seen · 40 throttled · 1 unknown dropped` (QA-3050: the long form was cut at the popup's width) |

Running it toggles watching for the active tab's **site** (its origin, `scheme://host:port`).
Footer after turning on: `Watching shop.example · reload the page to watch it from its start`
(a script registered now runs from the next load: injecting into a page that already ran would
miss what it did at start). After turning off: `Not watching shop.example`. Disabled reasons, in
§1.5's order after the general ones: `out of scope` (this page's `scope.check` is not `in`, an
empty scope included; adding the host is the fix) · `no canaries` (`status.canaries` is 0:
HEXE has no active canary). A site already watched stays switchable **off** whatever the
reason. Letter `w` from `[browser_menu]` `glass.row.watch` (since BX3). No context-menu item
and no Chrome command (design §7.1 allows one with no key; not needed: the row is one key away).

### 10.2 What is watched (the sinks)

A minimal set: the places a page turns a string into markup, code or a URL that runs. The
`where` name is what the sighting says.

| `where` | Hook |
|---|---|
| `innerHTML`, `outerHTML` | the setters on `Element.prototype` (and `ShadowRoot.prototype.innerHTML`), wrapped through their property descriptors |
| `insertAdjacentHTML` | `Element.prototype.insertAdjacentHTML`, the markup argument |
| `createContextualFragment` | `Range.prototype.createContextualFragment` |
| `document.write` | `Document.prototype.write` and `writeln`, every argument |
| `Function` | the `Function` constructor (called or with `new`; `Function.prototype.constructor` points to the wrapper, so `(function(){}).constructor` is wrapped too) |
| `setTimeout`, `setInterval` | only when the first argument is a string |
| `setAttribute` | `setAttribute` / `setAttributeNS` when the name is `on*`, `src`, `href`, `srcdoc`, `action`, `formaction` or `xlink:href`; the snippet starts `name="…` |
| `script.src`, `iframe.src`, `iframe.srcdoc`, `a.href` | those property setters |

A wrapper keeps the original's `name` and `length`, tests its string argument for the public
prefix `cnry_` with an original `String.prototype.indexOf` captured at start, and otherwise
calls the original at once with the same `this` and arguments. It never changes an argument or
a return value; a hook that throws is skipped and the original still runs.

**Left out, and why:** `eval` (a wrapper turns a direct `eval` into an indirect one, which
changes which variables the page's code sees: the hook would change the page), `location`
assignment (a page cannot hook it; `webNavigation` sees the tester's own navigations too: all
noise), `DOMParser.parseFromString` (an inert document: nothing in it runs until it is inserted,
which a hooked sink sees), the rendered text and attributes (a reflection the server sent is
already a traffic hit), library helpers such as jQuery's `.html()` (they end in `innerHTML`).
Follow-ups in the checklist.

### 10.3 Where the scripts run, and what a page can see (threat model)

Three parts, so the list of canaries never reaches a page:

1. **`content/hooks.main.js`, the page's MAIN world**, `document_start`, every frame. The MAIN
   world is needed: a page's own `el.innerHTML = s` runs in its world, and a wrapper in the
   extension's isolated world would never see it. It holds **no secret**: only the public
   `cnry_` prefix. On a match it takes up to 4 **distinct** token-shaped strings (`cnry_` +
   4–40 base62; a token repeated in the string is taken once, so it cannot crowd out the other
   canaries in the same markup), up to 240 characters on each side of each, and the stack (`new Error().stack` without its
   own frame), and fires a DOM event `hexglass:sink` whose detail is one JSON string (≤ 16 KiB).
2. **`content/relay.js`, the isolated world**, the same frames. It takes only a string detail of
   ≤ 16 KiB, at most 20 a second per frame (more are dropped), and hands it to the worker with
   `runtime.sendMessage({type: "canary.sighting", raw})`. It holds no list either and never
   answers the page.
3. **The worker** (`background/watch.js`). The `Gate` (R3-1) admits from a content script only
   `canary.sighting` (and `capture.buffer`, still unused); every other type is dropped and
   counted. The sender's frame must be on a watched site that is in scope (else dropped and
   counted). The worker parses the candidates, **matches them against the watchlist, which only
   the worker holds** (from `canary.watchlist`, refreshed on `event.canary_changed`): a candidate
   is the id it equals, else the longest listed id it starts with (the MAIN world's pattern is
   greedy, so `cnry_AbCdEfGhIjProfile` is one candidate; the traffic matcher, a substring
   search, finds the id in it, and so does the worker). It drops and counts the ids it does
   not know, takes `url` and `frame_url` from Chrome's `sender` (the
   tab's and the frame's URL, not the page's words), cuts the snippet to 512 and the stack to
   2048 characters on character boundaries, makes lone surrogates U+FFFD (BX6), folds repeats
   (same id, `where`, frame and snippet within 30 s), sends at most **5 sightings a second per
   frame origin** (each origin its own budget; what one throttles is counted per origin and
   shown in the Watch row) and 50 a second in all, and keeps each frame far under HEXE's 1 MiB
   (a sighting is at most about 20 KiB).

**The scripts run on every port of a watched host.** A match pattern has no port, so watching
`https://shop.example` also puts the hooks into `https://shop.example:8443` pages, which may be
out of scope. Their reports are dropped (the worker checks the frame's exact origin, scheme,
host and port, against the watched in-scope sites) and the wrappers change no argument or
return value, but the page does run wrapped sinks. Checking the exact origin before the hooks
install is not feasible: at `document_start` the MAIN world has no synchronous way to ask the
worker, and giving it the list of watched origins would tell every page which sites are
watched. Accepted, and said here.

What a page can do:

| A page tries to | Result |
|---|---|
| see that it is watched (wrapped functions, `toString`, timing) | it can; it learns that HEXE's browser watches, nothing secret. The README says so |
| read the list of canaries | it cannot: the list is in the worker and in HEXE only, never in a page or a content script |
| forge a sighting for an id it does not know (fire `hexglass:sink`) | dropped and counted by the worker; HEXE checks again and answers `unknown_id` (counted) |
| forge a sighting for a token it has (the token is in its own DOM) | possible, with a false `where`, snippet or stack: every sighting is **page-reported** and drawn so; its URLs are Chrome's |
| hide sightings (catch the event first, undo a wrapper) | possible on a hostile page. A token that crossed the wire is still a traffic hit; a **DOM-only** flow (from the URL fragment, `postMessage`, `localStorage` / `sessionStorage`, `window.name`) never crosses the wire, so a hostile page can hide it completely. Watching finds what an honest page does, not what a page hides |
| send a control verb through the relay | dropped and counted by the `Gate` (R3-1, tested) |
| flood | 20 a second per frame (relay), 5 a second per origin and 50 in all (worker), 50 a second (bridge), ≤ 128 rows per origin and ≤ 1024 in all kept (HEXE), one write and one toast a second (HEXE) |
| starve or evict another site (loop `el.innerHTML = token + Math.random()` with a canary from its own DOM) | prevented (security review 2026-12-19): the worker's rate budget is **per origin**, so the flood throttles only its own sightings; HEXE keeps at most 128 rows per origin and a flooding origin gives up its **own** oldest row, so another site's rows stay. Only past eight origins with rows does a new row take room from the origin holding the most, never from one holding as few as the newcomer. What each origin had throttled (worker) or evicted (HEXE, `SightingStore::evicted`) is counted. Ten or more flooding watched sites together can still fill the 50-a-second backstop |
| learn whether a token matched | it cannot: nothing goes back to the page |

### 10.4 The wire

```
{ "v": 1, "id": 31, "type": "canary.watchlist", "body": {} }
→ { "v": 1, "re": 31, "type": "ok", "body": { "generation": 4, "ids": ["cnry_7fQ2xZabcd"] } }
{ "v": 1, "id": 32, "type": "canary.sighting",
  "body": { "id": "cnry_7fQ2xZabcd", "url": "https://shop.example/profile",
            "frame_url": "https://shop.example/profile", "where": "innerHTML",
            "snippet": "<div class=\"bio\">cnry_7fQ2xZabcd</div>", "stack": "at render (https://shop.example/app.js:12:5)",
            "when_ms": 1766142192000 } }
→ { "v": 1, "re": 32, "type": "recorded", "body": { "sighting": 7, "new": true, "page": 12 } }
→ { "v": 1, "re": 33, "type": "unknown_id", "body": { "dropped": 3 } }
{ "v": 1, "type": "event.canary_changed", "body": { "generation": 5 } }
```

- `canary.watchlist`: the ids of HEXE's **active** canaries (the Canary tab's; a scan's own
  tracer tokens are not listed), at most 512, and a `generation` that grows whenever that list
  changes. `status` carries `canary_generation` and `canaries` (how many); the 1 s status tick
  pushes `event.canary_changed {generation}` when it moved. `no_project` without a project.
- `canary.sighting`: `id` a `cnry_` token (else `bad_body id`); `url` the page's absolute
  http(s) URL ≤ 2 KiB (else `bad_body url`); `frame_url` the frame's URL ≤ 2 KiB, http(s),
  `about:blank` or `about:srcdoc` (else `bad_body frame_url`); `where` one of §10.2's names
  (else `bad_body where`); `snippet` 1–512 characters; `stack` ≤ 2048 characters; `when_ms` an
  integer in `0..2^53` (the browser's clock). Over a cap is `bad_body` naming the field (the
  worker cuts before sending, so a longer one is a broken or forged worker).
- A well-formed id that is not an active canary: reply **`unknown_id {dropped}`** (not an
  error: the page did nothing wrong that HEXE must log as one), counted, nothing stored.
- The page must be **in scope** (strict, as Capture: an empty scope holds nothing): else
  `out_of_scope`, nothing stored.
- `recorded {sighting, new, page}`: the row's number, whether it is new (a repeat folds into
  its row), and the history row of the page (`page`, §10.5) or `null`.

### 10.5 What HEXE keeps (the sightings store, G5)

Until BX7 every canary hit was a traffic transaction. A sighting has none: **the sightings
store** (`<project>/canary-sightings.json`, owner-only, written atomically off the UI thread;
the example project's temporary folder takes it with it). Per sighting: the canary, `where`,
the page URL, the frame URL, the snippet, the stack, the browser's time, HEXE's time, a count
and the last time (a repeat of the same canary, `where`, page and snippet folds into one row)
and **the page link**: the history row of the page that carried it (the newest `GET` of exactly
that URL HEXE's proxy recorded before the sighting), or none. At most 128 rows per origin (the
frame's `scheme://host:port`; an origin's own oldest goes first) and 1024 in all (when full,
the oldest row of the origin holding the most goes; §10.3), the rows each origin lost, and the
number of unknown ids dropped. The file is written at most once a second (a burst of sightings
is one write of the newest state) and at shutdown. A **reopened file is untrusted**: every cap
is applied again and what fails is dropped (counts logged). Deleting a canary deletes its
sightings. Hits stay wire-only (design §13.3): a sighting **links** to the page's row; it never
becomes a hit.

### 10.6 In Signals › canary

> Since 2026-12-22 canaries and Oracle hits share one view, `docs/ux/signals.md`: a
> sighting is one of its canary's returns (Came back), and pairing is in the menu.
> The table and tree below describe the view before that.

The hit table's source filter (`{canary.hits.source}`, `t`) gains **`browser DOM`** after
`apprentice`. With it the table lists the selected canary's sightings, newest first:

```
 Hits · browser DOM ─────────────────────────────────────────────
  when      where              page                          ×
▸ 10:03:12  innerHTML          shop.example/profile  page    3
  10:02:40  setAttribute       shop.example/search            1
```

`page` shows when the sighting has its page row. The detail pane shows the sighting as text,
headed `page-reported` (escaped like traffic; the page wrote the snippet and the stack):

```
DOM sighting · page-reported
Where    innerHTML
Page     https://shop.example/profile · page #12
Frame    https://shop.example/profile
Seen     2026-12-19 10:03:12 · 3 times
Snippet  …<div class="bio">cnry_7fQ2xZabcd</div>…
Stack    at render (https://shop.example/app.js:12:5)
         at https://shop.example/app.js:40:1
Oracle   paired with c9tq…xb4 · 1 callback from elsewhere · {findings.create_from} drafts a finding
```

- **The page link**: `{canary.hit.show_in_traffic}` (the row menu's `Show page in Traffic`, a
  right-click on the row) selects the page's row in Traffic › all; with no row it toasts
  `page not recorded`. `{canary.hit.open}` (`Enter`, a click) shows the sighting in the detail.
- A new sighting toasts `From the browser · canary seen · innerHTML · shop.example` (the host is
  page-reported: escaped, cut in the middle; a repeat does not toast). A burst is **one toast a
  second** with its count: `From the browser · 12 canary sightings · latest innerHTML ·
  shop.example`.
- The Canary list's `Canaries · N new` title counts unseen sightings too (new since the tab was
  last shown). The popup's Signals count (`status.menu.counts.signals`) stays the Signals home
  tab's count (follow-up in the checklist: a lens-wide unseen count).

### 10.7 Pairing with Oracle (G6)

`canary.toml` gets `oast = "<payload id>"` on a canary (the Oracle payload planted with it,
e.g. `<img src=//<payload>.oast.example>cnry_…`). Action **`canary.pair`** "Pair with Oracle
payload" (`[canary_list]`, no default chord, §3.11 suggests `o`; the row menu too) opens the
one-line field `Oracle payload (id or host · empty unpairs)`, prefilled with the current one;
it takes a payload id or a host or URL that carries one. The canary's row shows `⇄` after its
label while it is paired.

**Correlation.** For a paired canary C ↔ P, HEXE reads P's callbacks (the Oracle store) and C's
sightings. A callback is **self-triggered** when HEXE's proxy recorded a request to P's host
(a host that starts with P's id; any of HEXE's listeners: its browser's or the one the tester's
own browser uses) in the 5 minutes before the callback arrived: the tester's own load fired it,
not the target. The detail's `Oracle` line says which:

| State | `Oracle` line | `{findings.create_from}` on a sighting |
|---|---|---|
| not paired | `not paired · {canary.pair}` | refused: `not paired · pair it with an Oracle payload` |
| paired, no callback | `paired with <P> · no callback yet` | refused: `no Oracle callback yet` |
| only self-triggered callbacks | `paired with <P> · N callbacks · self-triggered (HEXE's own browser loaded it)` | refused: `self-triggered · HEXE's own browser called it` |
| a callback from elsewhere | `paired with <P> · N callbacks from elsewhere · {findings.create_from} drafts a finding` | **one Draft finding** |

**The finding draft is never filed on its own.** It is the user's `{findings.create_from}` on
a sighting (or the row menu's `Create finding from this`), the same act as from any tool
(`docs/ux/findings.md` §7): a **Draft**, severity Info, titled `Canary <label> reached <where>
and called back`, one asset (the page's host, port, scheme, URL), origin `Oracle · <P>`, and
three pieces of evidence: the **Exchange** of the page's history row (else the canary's first
traffic hit; none when HEXE has neither), a **Note** (canary, payload, the sighting's where,
page, frame, snippet and stack in code blocks, each callback from elsewhere with its kind,
source and time, and how many were self-triggered), and an **Attachment** `canary-pairing.json`
(the same, as data). The toast is the usual `Created F-12 · …`.

### 10.8 Tree schema (rule 10)

Signals › canary is on the semantic tree since ST5 lane C part 2 (`tools/canary/tree.rs`,
schema in `docs/ux/oracle.md` §20); BX7's additions are nodes of that tree (ported
2026-12-19):

```text
Region "Hits" «Hits (2) · browser DOM»  ctx canary_hits      #signals/hits
└─ Table "Hit list"  ctx list  count 2
   ├─ Row "Columns": ColumnHeader when · where · page · link (drawn blank) · ×
   └─ Row "sighting 2" [selected]  key sighting-<n>
      Cell "when" «10:03:12» · Cell "where" «innerHTML»
      Cell "page" «shop.example/profile» Origin::Target (page-reported) · Cell "link" «page» · Cell "×" «3»
Region "Hit detail"
└─ Document "Hit detail" «Sighting» [read-only] desc «sighting 2»   (the text is a paint payload)
ListItem "cnry_…" «admin-probe» desc «active · paired»               (drawn `⇄`)
Dialog "Pair with Oracle" [modal] → TextInput «Oracle payload (id or host · empty unpairs)»,
   Button "Pair" {confirm}, Button "Cancel" {cancel}
Alert «From the browser · canary seen · innerHTML · shop.example»   (transient, under #status)
```

The row actions (`{canary.hit.open}`, `{canary.hit.show_in_traffic}`, `{findings.create_from}`)
and `{canary.pair}` are the Canary contexts' actions, as for every other Canary row since the
port (palette, help and the row menu list them); no row carries its own. No new node kind and
no `HitTarget` kind: the table and the detail are the Canary tool's own (rows, the read-only
viewer). Target-controlled text: the `where`, snippet and stack (the page
says them), the URLs (Chrome's, but a page chooses its own URL). **Agent surface:**
`canary.watchlist` and `canary.sighting` are bridge verbs with no `Action` an agent can call;
an agent reading the tree sees sightings as page-reported text; `canary.pair` writes
`canary.toml` (agent `confirm`, like `canary.rename`); `findings.create_from` is what it is
everywhere. Cell snapshots: `canary_sightings` (80×24, 200×60), `canary_pair_field`; tree
snapshot `tree__signals__canary_dom` (`the_dom_view_is_on_the_tree`).

### 10.9 Tests

`node --test`: the hooks over a fake DOM (each sink in §10.2 reports a `cnry_` string and
calls the original once with the same `this` and arguments and returns its value; no report
without the prefix; `name`/`length` kept; `Function` with and without `new`; string vs function
`setTimeout`; `setAttribute` only for the listed names; a hook that throws still calls the
original; the detail is one JSON string ≤ 16 KiB), the relay (string only, size, rate), the
worker's watch logic (Gate: a content script's `intercept.set` / `capture.state` dropped and
counted, `canary.sighting` admitted; frames off a watched in-scope site dropped; candidates
matched against the watchlist, unknown dropped and counted; `url`/`frame_url` from `sender`;
caps on character boundaries and lone surrogates; folding; the 5 a second limit per origin, a
flooding site never throttling another; a greedy candidate matched to the id it starts with;
the default switch both ways; registration patterns and the reconcile with the scope, the
watchlist and the switch), a repeated token taken once in the hooks, the Watch row (detail,
reasons, footer). Rust: the sighting parser (every field, every cap, a proptest:
never a panic, caps hold, never a control verb); the store (record, fold, caps, 1024 rows,
unknown count, persistence across a reopen, a corrupt file set aside, a hand-edited file cut
back, delete with its canary; a flooding origin never evicting another's rows, the per-origin
cap, a full store taking room from the largest origin, a reopened file cut back per origin);
the writer (a burst is one write and one toast with its count, the newest state on disk, a
shutdown right after sightings keeps them); `canary.toml` with `oast` (round trip, a bad id dropped, an old
file still reads); pairing (states, self-trigger window edges, the draft's title, asset,
origin and three pieces of evidence); the handler (`canary.watchlist` ids and generation,
`event.canary_changed` from the tick, `canary.sighting` recorded / folded / `unknown_id`
counted / `out_of_scope` / every bad body / no project, the page link, "every type gets a
reply", no target send); through the whole app: the toast, the `browser DOM` view and its
detail (insta 80×24 and 200×60), `Show page in Traffic`, the pair field, `{findings.create_from}`
refused or drafting one finding. Manual: design §12 BX7.

## 11. Logins, Replay as and tags (BX9)

**Rule: the browser names things, HEXE keeps them, the user sends in HEXE.** Browse as admin,
`Alt+G`, `l`, `admin`, `Enter`; log in as someone else and do it again; on the page that matters
`Alt+G`, `y` and confirm in HEXE (`docs/ux/replay-as.md`). All three rows need a page that is
`in scope` (strict: an empty scope holds nothing), checked by the worker and again by HEXE.

### 11.1 Replay as…

`replay.open {history_id, origin}` with the row `history.find` gave (§8.1). HEXE checks that the row is this
browser's, on that origin and in scope, then opens the Replay-as view on it with `from HEXE's browser` in its title.
**It sends nothing**: ticking, Send and the question are HEXE's. Footer: `Opened in HEXE · Replay as ·
shop.example · not sent`. `busy` under anything `Esc` would close first (§2.3), and while a replay is being sent.

### 11.2 Save login as…

The row opens one field in place of the two columns:

```
┌ HEXE · acme · shop.example · in scope · Intercept off ─────────────────────────┐
│ Save login as · shop.example                                                   │
│ ▸ admin█                                                                       │
│   A name for who you are logged in as                                          │
├────────────────────────────────────────────────────────────────────────────────┤
│ Enter saves · Esc back                                                         │
└────────────────────────────────────────────────────────────────────────────────┘
```

- `Enter` is the explicit act: only then the worker reads the page, through BX6's `runCapture`
  (scope asked first, one document, the origin checked again after the read, §9.1), and only while
  the field's document is still there (§11.4).
- **What makes the login.** Every cookie that page itself sends to its URL (`HttpOnly` too), and
  a token the page keeps in its storage **if a request of this browser to that origin carried it**:
  HEXE looks through the heads of the newest 50 rows (64 KiB each at most, no body) and takes the
  header it stood in (`Authorization`, `X-Auth-Token`), as it was sent, when its value is the token
  alone or after one known scheme (`Bearer`, `Token`, `JWT`, `ApiKey`, `Basic`, `Session`). A page
  writes its own requests, so a value with anything more is not taken, and never a header that
  changes the method, the path, the host or the way of a request (`X-HTTP-Method-Override`,
  `X-Original-URL`, `X-Forwarded-…`, `Proxy-…`). A token no request carried is not guessed into a header; the
  answer counts it. The worker offers only what looks like one (a JWT, or named like a token, also
  inside a JSON value, 16 characters or more), and HEXE never takes a header a browser writes itself
  (`User-Agent`, `Accept…`, `Sec-…`). All cookies, not only those that look like a session: what is left out would
  silently stay the original's.
- **Partitioned cookies** (CHIPS) are asked for with the document's own partition; cookies of other
  partitions are other pages' and are neither saved nor counted. In a cross-site frame only
  `SameSite=None` cookies are the page's own; the others are counted as not saved. Where the browser
  does not tell the partition, those of the tab's site are counted as not saved. Known limit: when
  the browser blocks third-party cookies, an unpartitioned `SameSite=None` cookie set on an earlier
  top-level visit is still saved from a frame that does not get it. **The field says so** when it
  opens on a frame inside another site's page, and only then: `In another site's page · may save a
  cookie not sent here` under its hint. The worker asks the browser for the frame's
  partition (`hasCrossSiteAncestor`); where it is not told, nothing is said.
- **A cookie's path** other than `/` stays with it (`cookie_paths`, `docs/CONFIG.md`): it goes only to
  requests under it, and elsewhere the request's own cookie of that name is still taken out. Of two
  cookies of one name the one with the longer path is kept and the other counted.
- `identity.save {origin, page_url, name, replace, cookies: [{name, value, path?}], tokens: [value]}` →
  `ok {name, cookies, headers, replaced, unused_tokens, skipped}`: counts, never a value or a
  cookie's name. Caps: name 1–32 characters, 64 cookies of 4 KiB, 16 tokens of 4 KiB, 256 KiB in all.
  A cookie an identity cannot carry (a name HTTP does not allow, a `{{variable}}`) is counted in
  `skipped`. Nothing to save: `error bad_body {field: "cookies"}`; the worker already says `! no
  login on this page` (`no_login`).
- The identity is bound to the page's origin, so to its `Host` as well (`replay-as.md` §4).
- **A name that exists asks.** Without `replace`, HEXE answers `error exists` and changes nothing; the
  field says `! admin exists for shop.example · Enter replaces it`. Editing the name takes the question
  back, and the yes counts once, for that name on that origin: the worker and HEXE both check it. Replacing keeps the old identity's `Also remove` names, and where the old one was
  for more origins it stays for those: a new session goes to its own origin only.
- Footer when done: `Saved admin for shop.example · 3 cookies · 1 header` (`Replaced …`; ` · 1 token no request
  carried`; ` · 2 cookies not saved`). It stays 1.5 s, longer than
  other results. HEXE toasts `From the browser · login admin · shop.example`.
- **Nothing comes back.** No verb lists identities. The one thing the browser can learn is that the
  name the user just typed is taken for that origin.

### 11.3 Tag…

The same field, titled `Tag · shop.example`, with up to five names
used before under it (`tag.known {}` → `ok {tags: [≤256]}`, most recent first, asked when the field
opens). As in HEXE's own tag field: typing narrows them, `Down`/`Up` pick, `Tab` completes, a click
or `Enter` takes the picked one, a comma makes two tags. `tag.add {history_id, tag, origin}` → `ok {tags}`
(the exchange's tags now); the rules are the store's (`docs/ux/proxy-history.md` §20), a refusal is
`bad_body tag` and its text stands in the footer. Footer: `Tagged shop.example · pdf generator`. HEXE toasts
`From the browser · #12 tagged pdf generator`.

### 11.4 The field

It replaces the columns as the choices do (§5.2) and works like HEXE's small windows: one line, the
keys on it at once, what it does under it, `Enter` done, `Esc` back to the menu (not out of it).
Letters typed there never run a row, so the footer's
shortcut line gives way to the field's own keys. No motion (§1.6). A push from HEXE redraws the header and
leaves the field and its caret alone.

**One document (the pin).** When the menu learns its page, or a context item is clicked, the worker
notes the tab, the frame, the document (`documentId`), the origin and the Host. The field's title
names that Host (with a port that is not the scheme's own), and so do the question and the result.
Every `login` and `row` message carries the pin; the worker looks at the frame again and answers
`navigated` (`! the page changed · open the menu again`) when any of the five differs: nothing is
read, saved, tagged or opened, on the same site either. HEXE checks the row's origin once more.

### 11.5 What a page cannot do (R3-1)

- `replay.open`, `identity.save`, `tag.add` and `tag.known` leave the worker only from the popup's
  port or a context-menu click; the `Gate` drops and counts them from a page or a content script.
- The page cannot see any of it: the storage is read in the isolated world, the cookies through
  `chrome.cookies`, and nothing is written to the page. Tag names go to the popup only.
- HEXE treats every body as untrusted: types, caps, scope on `page_url`, the row checked to be this
  browser's. `sends_to_target()` stays false for all four.
- No new permission.

### 11.6 Tests

`node --test`: the login body (all cookies, tokens only as candidates, caps, nothing without the
name), `navigated` and `out_of_scope` send nothing, the reasons, the suggestions and completion like
HEXE's, the texts, the context items, the `Gate`; a page that moved while the field was open, a yes
for another name or site, partitioned and cross-site cookies, the note on a cross-site frame. Rust: only heads are read; a planted
header is refused; a cookie's path is kept and obeyed; a row of another origin is refused; every bad body; scope strict and by page;
`exists` changes nothing and `replace` keeps `Also remove`; a token becomes the header it was seen
in, else is counted; **no answer or log holds a value or another identity's name**; a row of
another listener is refused; `busy`; through the app: the view opens and nothing is sent, the tag
shows on the row. Manual: two logins on a loopback shop.

## Open questions (answered 2026-12-13: the recommendations are taken)

1. **Traffic row label before BX5**: `this host` (truthful) vs the design's `this page`.
   Recommend `this host`, relabel in BX5.
2. **Alt+T/R/A in BX3**: open the popup with the reason (recommended) vs not declare them
   until their phase. Declaring now lets the keymap, help and lint ship once.
3. **Settings row target**: plain Settings (recommended) vs Settings › Browser.
4. **Signals count wording**: `unseen` (today's meaning); since BX7 the Canary tab's `N new` counts unseen sightings too (§10.6).

## Tutorial checklist
- Main tutorial:  none · the tutorial must work with no browser, and the menu is drawn by the browser, with no anchor the TUI records
- First visit:    none · the popup is a browser page; its footer lists its own keys
- Live tip:       the first `From the browser` jump → "HEXE's browser moved you here · it sent nothing · {glass.menu} in the browser lists every jump" (once, `tip.dismiss_forever` applies). BX4 adds none: the scope question explains itself (`HEXE's browser asks to add …`), and the intercept change is the same switch `Ctrl+T`'s tutorial step already teaches, named by its toast. BX6 adds none: the capture toast says `From the browser · captured · …`, and the `browser-jump` tip's "it sent nothing" holds for a capture too (it records, it sends nothing)
- Practice:       none · a practice task would need a running Chromium (not always installable); the existing practice task "open HEXE's browser and add a refused host" stays the browser's only one
- Last card/help: glass.menu — opens the HEXE menu inside HEXE's browser (never a hard-coded key; the row reads its chord from the `[browser]` context and shows `in the browser`)
- Data and test:  the steps are in the tutorial data and the tutorial test passes (the tip's trigger and the last-card row are added in BX3; a headless test fires `AppRequest::GoLens` with a context and expects the tip once). BX4 adds no step, tip, practice task or last-card row (the `glass.menu` row already leads to Intercept and Add to scope), so the tutorial data is unchanged and the tutorial test stays green. BX5 adds none either: Main tutorial `none` (no browser in the tutorial), First visit `none` (the preloaded tab's `From the browser` line and the toast explain it; Recast's own first visit still applies), Live tip `none` (the BX3 `browser-jump` tip already says the browser sends nothing, and the toast says `not sent`), Practice `none` (needs a running Chromium), Last card `none` (the `glass.menu` row leads to Recast and Ritual); the tutorial test stays green. BX6 adds none either: Main tutorial `none` (no browser in the tutorial), First visit `none` (the choice in the popup names what each sends; the credential form is Target's own), Live tip `none` (see above), Practice `none` (needs a running Chromium), Last card `none` (the `glass.menu` row leads to Capture); the tutorial data is unchanged and the tutorial test stays green. BX7 adds none either: Main tutorial `none` (no browser in the tutorial, and a sighting needs a page that runs a hooked sink), First visit `none` (Signals › canary's own first visit stands; the `browser DOM` view is one more entry of the `{canary.hits.source}` cycle and titles itself `Hits · browser DOM`), Live tip `none` (the sighting toast says `From the browser · canary seen · …`; the `Oracle` line in the detail says what `{findings.create_from}` will do or why not), Practice `none` (needs a running Chromium and an Oracle backend), Last card `none` (`canary.pair` is in the palette and the row menu; the `glass.menu` row leads to Watch); the tutorial data is unchanged and the tutorial test stays green. BX9 adds none either: Main tutorial `none` (no browser in the tutorial), First visit `none` (each field says what Enter does), Live tip `none` (the toasts name what was kept, and `it sent nothing` still holds), Practice `none` (needs a running Chromium and two logins), Last card `none` (the `glass.menu` row leads to all three); the tutorial data is unchanged and the tutorial test stays green

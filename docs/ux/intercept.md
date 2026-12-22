# Proxy › Intercept spec (B3 UI)

Owner: ux-engineer. Status: **signed off at `3cf3dc4`** (§13). The first
review at `5c7e4f9` (built in `ccb49d0`) requested changes (§12); all
fix-now requests are done. This file records the intercept view as built
and the review decisions. Shared rules live in `shell.md`, `interaction.md`,
`editor.md` and `theme.md`. The sibling view is `proxy-history.md`.

Evidence: the six `intercept_*` snapshots, plus a pty run of the debug
build at 80×24, 200×60 and 60×16 (kitty answered, local origin, curl
through the proxy). Keyboard and mouse were both used.

## 1. What it is

The Intercept tab. Requests (and, if switched on, responses) that the
proxy holds wait in a queue. The user edits, forwards or drops them one at
a time, in any order. Nothing leaves until the user acts, or turns
intercept off, which releases everything.

## 2. Placement (decision 2)

The queue is the **Held** lens (`shell.md`; the crumb `proxy <listener>`,
the count `N pending`), beside Traffic, which shows the history. It is one
place for queue state. A pop-up pane over other tools would steal focus
from whatever the user is typing (a Recast edit, a filter) and would
break the "exactly one focused pane" rule.

- **No auto-switch, no focus steal.** A queued message updates the
  Held count, the
  status bar's `N pending` (every tool), and from other tools a toast
  (§9). A "bring to front on intercept" behaviour can come later as opt-in
  config. It is not in v1.
- **`Alt+Shift+I` / `Alt+Shift+H` stay global** (`proxy.show_intercept`,
  `proxy.show_history`). Both are legacy-deliverable (`ESC I`, `ESC H`),
  layout-independent letters, and free in every context. They are what the
  toast names, so they must work from any tool. The near miss
  `Alt+I` (Send to Ritual) only opens a Ritual tab and never sends,
  so it is harmless. Titles: `Go to Proxy intercept`, `Go to Traffic ›
  proxy` (as built).
- Mouse: the status bar's `N pending` segment is clickable and runs
  `proxy.show_intercept` (§12 #9), so the mouse reaches the queue from
  any tool.

## 3. Layout

```
 [ Forward ] [ Drop ] [ Forward all ]  [ Intercept is on ] [ Responses off ]
┏ ▸ Intercept · request 1 of 2 · edited ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ → POST http://example.com/login · from 127.0.0.1:50001 · 22:13:21         ┃  ← info line
┃  1 POST /login HTTP/1.1                                                   ┃  ← editor (C3)
┗━ Ln 1, Col 1 · 0/75 B ━━━━ ! Content-Length 12 ≠ body 16 · conn… ━ Form ━┛  ← EditorStatus
┌ Pending · 2 ─────────────────────────────────────────────────────────────┐
│ ▸• 1 → POST    http://example.com/login                         22:13:21 │
│    2 → GET     http://example.com/static/app.js                 22:13:23 │
└──────────────────────────────────────────────────────────────────────────┘
```

- Toolbar row, then the message pane (fills the rest), then Pending (as
  tall as its rows, at least 1, at most a third of the body). Reading
  order = Tab order: message, then Pending. The toolbar is not a pane. Its
  buttons are mouse targets, and every one is also a palette action.
- 80×24: the message pane gets 13–15 rows. 60×16: toolbar drops
  `Responses`, then `Forward all` (both stay in the palette). 200×60: the
  editor gets the height, and Pending stays as tall as its rows. All checked.

## 4. Toolbar

| Button | Style | Fires | Action |
|---|---|---|---|
| `Forward` | `accent` bold; `text_disabled` with nothing pending | release | `proxy.forward_item(id)` |
| `Drop` | `danger` bold; disabled likewise | release | `proxy.drop_item(id)` |
| `Forward all` | `text`; disabled when off and empty | release | `proxy.forward_all` |
| `Intercept is on` / `off` | `warn` bold / `text_muted` | release | `proxy.intercept_toggle` |
| `Responses on` / `off` | `text` / `text_muted` | press | `proxy.intercept_responses` |

Forward and Drop carry the id they were drawn for, so if the queue moves
between press and release nothing fires (good, keep it).

**Forward all keeps intercept on (change, §12 #1).** As built it forwards
everything *and* turns intercept off. That is exactly what the
`Intercept is on` toggle already does, so two controls have the same
effect, and there is no way to clear a burst of noise while staying in
intercept mode. That second use is the reason Forward all exists. New
behaviour: forward every message queued at the moment of the click (edited
ones with their edits), leave intercept on, and toast `Forwarded 7
messages`.

## 5. Message pane

- Title: `Intercept · request 2 of 3[ · edited | · too large to edit]`.
  Empty: `Intercept`.
- Info line (1 cell padded): direction arrow (`accent`), method or
  `302 for GET` (bold), URL, then `· from <client> · <time>` muted.
  Truncated with `…`. Good as built.
- **Editor options (change, §12 #2):** line numbers **on**. Editable message
  panes (Intercept, Recast request, Ritual positions) show line
  numbers. Read-only viewers (history Request/Response) do not. As built,
  the intercept editor has numbers off and its text touches the left
  border (`┃GET /a`), which breaks the 1-cell padding rule (`shell.md`
  §1). Wrap stays **on** (a long Cookie must not hide its tail while you
  edit it). `Alt+L` / `Alt+Z` toggle per editor as usual.
- **Bottom border = `EditorStatus::line()` (change, §12 #3).** As built, the
  pane hand-rolls the border. When a framing warning shows it replaces the
  detection segment and **drops the caret position**. The editor spec
  says the position is never dropped (`editor.md` §6). Use the shared
  `EditorStatus` with the framing warning as the caveat (`warn`, bold, `! `
  prefix), so the narrowing order is the same everywhere: drop `CRLF`,
  shorten the position, drop charset and kind, truncate the caveat (12
  cells minimum). The position is never dropped.
- Framing warning copy (as built, good): `Content-Length 12 ≠ body 16 ·
  connection will close`, `Body of 5 B where none is allowed`, `Chunked
  body is malformed`, … It is information, not a block: forwarding stays
  allowed (this is a testing tool). C5 added the opt-in fix: when Fix
  Content-Length (`Alt+K`) would cure the warning, the caveat names it
  before the consequence: `! Content-Length 12 ≠ body 16 · M-K fixes ·
  connection will close` (the message menu lists it too, `editor.md` §11).
- Empty states (as built, good; they follow `shell.md` §6):

| State | Headline | Teaching lines |
|---|---|---|
| off | Intercept is off | `{proxy.intercept_toggle} turns it on` / Requests then wait here to be edited |
| on | Intercept is on | Waiting for requests to `{proxy.listener}` / `{proxy.intercept_toggle} turns it off` |
| on + responses | Intercept is on | Waiting for requests and responses / `{proxy.intercept_toggle} turns it off` |
| loading | Loading the message… | (none) |

## 6. Pending pane

- Rows: `▸` current marker, edited marker, index, `→ METHOD` or `← 302`,
  URL, time. Oldest first. A click selects (that is out-of-order
  forwarding), Enter focuses the editor, arrows/PgUp/PgDn/Home/End move,
  and the wheel scrolls.
- **Edited marker is `•` in `warn` (change, §12 #4)**, the same glyph
  Recast's tab strip uses for unsent edits. As built it is `*`.
- **1-cell padding (change, §12 #4):** rows start one cell in from the
  border and the time ends one cell before it (`shell.md` §1). As built,
  `│▸* 1` and `22:13:21│` touch the border.
- Empty: `Nothing pending` (as built).

## 7. Bindings (decision 1)

| Action | Key | Context | Notes |
|---|---|---|---|
| Toggle intercept | `Ctrl+T` | **global** (was `[proxy]`) | A visible state toggle. Its state is in the status bar in every tool, it never acts on a hidden message, and it is the conventional key. Turning it off forwards held messages, edited ones with their edits (as built). |
| Forward intercepted message | `Ctrl+Space` (user decision 2026-12-21; was `Ctrl+F`, now Find) | **`[proxy]`, acts only in Proxy › Intercept** | The chord that casts in Recast. In HTTP history the app answers with a toast instead of acting (§9); from another tool Forward is in the palette and toasts the same. |
| Drop intercepted message | `Ctrl+D` | **global binding, acts only in Proxy** | Outside Proxy the app answers with a toast instead of acting (§9). |
| Go to Proxy intercept / HTTP history | `Alt+Shift+I` / `Alt+Shift+H` | global | §2 |
| Forward all, Toggle intercepting responses | (palette, toolbar) | | No default key. |

> **2026-12-21 (user decision):** Forward is `Ctrl+Space` in `[proxy]`
> and `Ctrl+F` is Find everywhere (`message-views.md` §3). What follows
> still holds for the scoped effect and for `Ctrl+D`; read `Ctrl+F` below
> as "Forward's chord".

**Decision 1: global binding, scoped effect.** Ctrl+F and Ctrl+D must
never forward or drop a message the user cannot see. That rules out the
fully global always-on behaviour. Binding them only in `[proxy]` (as
built) makes them dead keys elsewhere: pressing Ctrl+F in Recast does
nothing and says nothing (verified in the pty). So they are bound in
`[global]`, and the app's existing guard for `Action::Forward | Drop`
outside Proxy shows where to go:

- pending > 0: `Forward is in Proxy · Alt+Shift+I goes there` /
  `Drop is in Proxy · Alt+Shift+I goes there`
- pending = 0: `Nothing intercepted`

**Inside Proxy › HTTP history they toast too (decided at sign-off;
this replaces "they act there").** The intercepted message is not on
screen in HTTP history either, so acting there would break the rule this
decision rests on: never forward or drop a message the user cannot see.
History gets the same toast as other tools (`Forward is in Proxy ·
Alt+Shift+I goes there`, or `Nothing intercepted`). "In Proxy" is still
true there, and one copy everywhere is easier to learn than a variant.
`KEYBINDINGS.md` already says so. **Consequence for later items:**
Ctrl+F is taken, so editor find (C3/E-series) must not use it. Use `/` in
read-only panes and `Alt+/` in editors (`Alt+F` became Create finding from
this; `Ctrl+Shift+F` is never bound because it collapses to Ctrl+F,
`findings.md` §8).

## 8. Status-bar hints (decision 7)

| Pane, state | Hints, highest priority first |
|---|---|
| Intercept, message loaded | `^Space forward` · `^D drop` · `^R Recast` · `^T intercept` (`M-Up expand` first while a selection exists, `editor.md` §9 #8) |
| Intercept, nothing pending | `^T intercept` |
| Pending, items | `^Space forward` · `^D drop` · `Enter edit` · `^T intercept` |
| Pending, empty | `^T intercept` |

As built the list is static, so `^Space forward · ^D drop` show while nothing
is pending, and they are dead (`intercept_off_80x24`). Hints follow state
via `ToolView::hints()`.

As built at sign-off, 80×24 with `1 pending` shows `^Space forward ·
^P palette`. Rule 4 (2 blank cells) costs `^D drop` there. HTTP history
at 120 columns loses `^T intercept` and `h highlight` the same way.
**Decided: keep rule 4, and widen rule 5** (`shell.md` §4, folded into
A6): the left segment shrinks to `Proxy` before *any* tool hint is
dropped, not only the first. The focused pane already names itself in
its thick title, so `› Intercept` is the cheapest thing on the row. With
that, 80×24 shows `^Space forward · ^D drop`. Until then the toolbar's
`[ Drop ]` and the palette cover Drop, so this is not a blocker.

Before the fix round, at 80×24 with `3 pending`, only `^Space forward` fit.
At 60×16, no tool hint fits at all, and the pinned palette hint touches the
count with a single space (`1 pending ^Sh-P palette`). Two shell rules fix
this (`shell.md` §4, rules 4 and 5): at least 2 cells before the first
hint, and the left segment shrinks to the tool name before the first tool
hint is dropped.

## 9. Toasts (decision 6)

Budget: ≤ 44 cells measured with the longest labels (kitty), `shell.md` §5.

| When | Copy | Level |
|---|---|---|
| Message queued while another tool is shown | `Request intercepted · Alt+Shift+I to view` / `Response intercepted · …` | Info |
| More arrive while that toast is up | `3 requests intercepted · Alt+Shift+I to view` (`messages` when mixed). Update in place, **do not restart** the timer per message. | Info |
| `show_intercept` unbound | `Request intercepted · see Proxy › Intercept` | Info |
| Forward / Drop | `Forwarded GET example.com/login` / `Forwarded edited …` / `Dropped …`: method + host + path, `…`-cut to fit. As built only the host shows (`Forwarded GET 127.0.0.1`), which does not say *which* request left when several share a host. An edited request names the request line that was sent (`Forwarded edited POST example.com/new`; a first line that is no request line is quoted, `Forwarded edited "lol" to example.com`; CQ-5). | Info |
| Forward all | `Forwarded 7 messages` | Info |
| Toggle off with edits | `Sent 2 messages with edits · intercept is off` (as built) | Info |
| Edits lost | `Edits discarded · the client disconnected` etc. (as built) | Warn |
| Ctrl+F / Ctrl+D outside Proxy › Intercept (other tools and HTTP history) | §7 | Info |
| Send to Recast/Ritual on a response | `A response · send its request from history` (was `This is a response · that takes a request`). Fold into B3+: send the response's originating request. Do that, and this toast goes away. | Info |
| Right-click / `Alt+M` (no E3 yet) | `No menu yet · Ctrl+Shift+P lists actions` (40). As built, `No context menu yet · Ctrl+Shift+P lists act…` overflows with kitty labels. | Info |

## 10. Mouse and keyboard parity

| Capability | Keyboard | Mouse |
|---|---|---|
| Forward / Drop current | Ctrl+F / Ctrl+D | toolbar (release) |
| Forward all, responses toggle | palette | toolbar |
| Toggle intercept | Ctrl+T | toolbar, (status bar later) |
| Pick another pending item | ↑/↓ in Pending | click a row |
| Edit | type in the editor | click, drag, double/triple-click |
| Show intercept | Alt+Shift+I | Go menu `Held` row, status `N pending` (§12 #9) |
| Send to Recast / Ritual, Copy URL / curl | Ctrl+R / Alt+I, palette | E3 context menu (fold) |

## 11. Decisions log

1. Ctrl+F/Ctrl+D: global binding, effect only in Proxy, toast elsewhere.
   Ctrl+T global.
2. Sub-tabs confirmed, no auto-switch. `Alt+Shift+I/H` global.
3. Forward all leaves intercept on.
4. Editable panes show line numbers. Read-only viewers do not, but keep 1
   cell of padding.
5. One sub-tab style for all tools (`selection`, bold).
6. Toast copy and coalescing per §9.

## 12. Review result

**UX CHANGES REQUESTED [B3-UI]**

Fix now:
1. Forward all forwards what is queued and **keeps intercept on**. Toast
   `Forwarded N messages` (§4).
2. Intercept editor: line numbers on, so the text no longer touches the
   border (§5).
3. Bottom border via the shared `EditorStatus::line()`, with the framing
   warning as the caveat. The caret position is never dropped (§5).
4. Pending rows: `•` (`warn`) as the edited marker, 1-cell padding on both
   sides (§6).
5. Sub-tab strip: active view in `selection_fg` on `selection`, bold (16
   colours: bold + underline). Not `accent` (§3.1, `theme.md` §5).
6. Keymap: `proxy.intercept_toggle`, `proxy.forward`, `proxy.drop` move to
   `[global]`. Outside Proxy, Forward/Drop give the §7 toasts. Update
   `keymap.default.toml` comments and the keymap test (§7).
7. State-dependent hints per §8 (no `^F`/`^D` when nothing is pending).
   Status bar rules 4 and 5 of `shell.md` §4 (≥ 2-cell gap; shrink
   `Tool › Pane` to `Tool` before dropping the first tool hint). Add a
   60×16 snapshot with 1 pending that shows `^Space forward`.
8. Toasts per §9: coalesce intercept toasts (count, no timer restart),
   name the path in Forwarded/Dropped, and use the shorter
   context-menu and response copy. Every toast ≤ 44 cells with kitty
   labels. Add a unit test that renders each toast template with the
   longest labels.
9. The status bar's `N pending` segment is a mouse target for
   `proxy.show_intercept`.

Fold into later items:
10. **B3+**: Send to Recast/Ritual on an intercepted response sends
    its originating request (convention parity).
11. **E3**: editor context menu in the intercept pane (Forward, Drop, Send
    to Recast/Ritual, Copy URL, Copy as curl, plus the `editor.md`
    §9 #12 items). *Done at `3a7a646`; fits 24 rows. `Alt+M d` drops at
    once, like `Ctrl+D` (accepted, `interaction.md` §8 rule 4). On an
    intercepted response the request-only rows are disabled with reason
    `a response`; rename it `request only` (fold into B3+ with #10, which
    makes them send the originating request instead).*
12. **C5**: framing caveat gains the Content-Length fix key. *Done in C5: `· M-K fixes`.*
13. **Later (config)**: opt-in `[proxy] intercept_bring_to_front`. Default
    off.

## 13. Sign-off review (`3cf3dc4`)

Evidence: the seven `intercept_*` snapshots (60×16, 80×24, 120×40), the
styled test of the sub-tab, edited-marker and caveat colours,
`intercept_tests.rs`, and the debug build in a pty at 80×24
(`Ctrl+F` from HTTP history, `Ctrl+R` from history into Recast).

Requests 1–9 of §12: all done.
- 1 Forward all keeps intercept on and toasts `Forwarded N messages`
  (`forward_all_sends_edits_and_keeps_intercept_on`, plus the race test).
- 2 Line numbers on; nothing touches the border.
- 3 The shared border status: `5:17 · 79/79 B ━ ! Content-Length 12 ≠
  body 16 · connection will close`. The position survives the warning.
- 4 `•` in `warn`, 1-cell padding on both sides of Pending rows.
- 5 Sub-tab style `selection_fg` on `selection`, bold; bold + underline
  in 16 colours (`Theme::active_subtab`).
- 6 `Ctrl+T/F/D` in `[global]`; the elsewhere toasts.
- 7 State-dependent hints; rules 4 and 5; the 60×16 snapshot shows
  `Proxy │ Intercept on · 1 pending   ^F forward · ^P palette`.
- 8 Coalesced toasts without timer restarts, method + host + path, the
  short menu and response copy, a ≤ 44-cell test with kitty labels.
- 9 `N pending` is a click target.

Implementer deviations, decided:
- `Ctrl+F/D` toast in HTTP history: **accepted, spec changed** (§7).
- Recast also toasts: **as specified** (outside Proxy).
- Rule 4 costs a hint (`^D drop` at 80, `h highlight` at 120):
  **rule 4 stays; rule 5 widens** (§8), folded into A6.
- The 1 MiB item load takes 60–80 ms: **accepted for v1** as a known
  performance follow-up. It is under the ~100 ms threshold where a
  click starts to feel laggy. If it grows past 100 ms, show the existing
  `Loading the message…` state instead of blocking the frame.

**UX SIGN-OFF [B3-UI]**

Fold into later items (in addition to §12 #10–#13, which stay open):
1. **A6**: `shell.md` §4 rule 5 as widened. Snapshot: intercept at 80×24
   with 1 pending shows `^Space forward · ^D drop`.
2. **B3+**: the info line narrows by dropping `· <time>`, then `from
   <client>`, before it cuts the URL. At 60×16 it reads `→ POST
   http://example… · from 127.0.0.1:50001 · 22:13:21`, so the URL, the
   one part you need, is the part that gets cut.
3. **Perf follow-up**: the 1 MiB load (60–80 ms) moves off the frame
   path, or shows `Loading the message…` above 100 ms.


## 14. WebSocket messages (B5, review at `be123bf`)

Spec in `websockets.md` §4. The decisions that touch this view:

- **Labels (fix now, `websockets.md` §7 #4):** `ws:text` / `ws:binary`
  in the Pending row **and** the info line (`→ ws:text message to
  wss://…`; as built the info line says `ws text`). The Pending `what`
  column widens from 7 to 9 cells while a WebSocket item is queued, so
  `ws:binary` is not cut. The title `Intercept · WebSocket message to
  server 1 of 2` is good.
- **Editor:** plain text, no HTTP framing warning, line numbers on, as
  for HTTP items (as built). Hints: Forward, Drop, intercept, as for
  responses (as built).
- **Send-to (fold, §7 #14):** in the editor menu, Send to Recast /
  Ritual / copy-as become disabled rows with the reason `WebSocket
  message`. The keys keep the toast `A WebSocket message · not an HTTP
  request`.
- **Toolbar (fold, §6.2):** `[ WS off | → | ← | →← ]` right of
  `Responses`, shown from 86 columns, dropped first. A click opens a
  two-row menu with the two direction toggles. A right-click anywhere on
  the toolbar opens *Intercept options*: `Intercept responses`,
  `Intercept WebSocket messages to the server`, `… to the client` (checked
  items). As built, the toolbar has no menu.
- **Status bar (fix now, §7 #1):** `Intercept on · WS →← · 2 pending`.
  The WS part is `text_muted` while the master switch is off. It is the
  only always-visible sign that WebSocket interception is armed and that
  in-scope handshakes lose their compression offer.


## 15. Content-Length updated on forward (user request 2026-12-15)

"When holding a request and modifying it, the content length should be
automatically updated." Built in the engine
(`hexe_core::intercept::update_forward_length`, the rewrite Recast and
Ritual use on cast), so the TUI, the palette and any other driver of the
queue get the same result.

- **When:** forwarding an *edited* held request or response (Forward,
  Forward all, intercept off with edits) while `[proxy]
  intercept_update_content_length` is on (the default). An unedited
  forward is byte-identical; WebSocket messages have no length.
- **What:** `Content-Length` becomes the edited body's length in bytes
  (an empty body: `0`; CRLF typed in the body counts two bytes; non-UTF-8
  bytes count as bytes). Repeated `Content-Length` headers become one.
- **Left as written:** no `Content-Length` header (none is added, so a
  GET stays bare; a body typed without one keeps the framing warning);
  a `Transfer-Encoding` in any spelling (chunked framing, chunk sizes
  included, is relayed as typed); a response to HEAD or with status 1xx,
  204 or 304 (its length describes the representation). HTTP/2 messages
  are updated when they carry the header, never given one.
- **Held rule:** while it is on and the edit's length is one it fixes,
  the framing warning is replaced by a note in `info` colour, no `!`:
  `Content-Length 12 → 16 on forward`. Off, the C5 warning and its fix key
  come back (`! Content-Length 12 ≠ body 16 · M-K fixes · connection will
  close`).
- **Toast:** `Forwarded edited · Content-Length 12 → 16` (Info; the length
  is the news, the request line does not fit beside it in 44 cells).
- **Switch:** Settings › Proxy › *Update length on forward*
  (keyboard and mouse, saved, applies at once) and the palette row *Toggle
  updating Content-Length on forward* (`proxy.intercept_update_content_length`,
  unbound, `keybindings.md` §3.11), which flips the engine at once and
  saves the setting; off for request-smuggling tests.

**Tree schema.** Held's own schema is "Tree schema" at the end of this
file (ST5). No new node for this switch: the switch is a Settings row
(a `setting` node of the Settings tree, `Bool`, action `toggle`), the
palette action has no node of its own, and the rule's note is part of the
message pane's status text (target-controlled: no, it is HEXE's number).

**Tutorial checklist.** Steps: none (Forward already taught; the note
explains itself). First-visit tour: none. Tip: none. Practice task: none.
Last-card row: none.

## Tree schema [ST5, built]

Held on the semantic tree (`docs/arch/semantic-tree.md` §16 WP-T5, D13; builder
`crates/hexe-tui/src/tools/proxy/intercept_render.rs`, pinned by
`tree__held__two_held` in `tools/proxy/snapshots/` and the
`tree__held__<scenario>.txt` captures). The tree drives the drawing (the bar
from the `Toolbar` node's buttons, the message through the rule and the message
role, the Pending rows from the `List` node's items), the dispatcher's chain,
help and palette by node. Keys after `#`, actions in `{}`, `«…»` is
target-written text (`Origin::Target`). Nothing here is offered to agents.

```text
Window "HEXE"                                                              #root
└─ Lens(held) "Held" = "on" | "off"  ctx=proxy                              #held
   ├─ Toolbar "Held actions"                                                #bar
   │  ├─ Button "Forward" [disabled with nothing held] {proxy.forward primary}          #forward
   │  ├─ Button "Drop" [disabled with nothing held] {proxy.drop}                         #drop
   │  ├─ Button "Forward all" [disabled while off and empty] {proxy.forward_all}         #forward-all
   │  ├─ Button "Intercept is on" | "Intercept is off" {proxy.intercept_toggle}           #switch
   │  └─ Button "Responses on" | "Responses off" {proxy.intercept_responses}              #responses
   ├─ RequestView{editable} | ResponseView "Intercept · request 1 of 3 · edited · …"
   │     = «GET /login HTTP/1.1 · 312 B» — "! Content-Length 12 ≠ body 15 · …"
   │     [focusable, focused?, read-only when too large] ctx=editor (once loaded)       #message
   │  └─ Label "Held message" = «→ GET http://app.test/login · from 127.0.0.1:5 · 12:01:33»   #info
   └─ List "Pending" count={held, first shown} [focusable, focused while no row is] ctx=list   #pending
      └─ ListItem "1" = «→ GET http://app.test/login 12:01:33» — "edited"
            [selected = the message shown, focused while the list has the keys]        #intercept:<id>
```

- **Keys:** a Pending row is its intercept id, wherever it scrolls; the list
  holds the rows drawn (the dispatcher's tree: the last frame's rows) and the
  `Count` of the whole queue.
- **Mouse:** the buttons' gestures are the targets they were drawn for
  (release-fired, carrying the item id, the queue generation or the state they
  set: a release after the queue moved on hits nothing), a layout hint like the
  bar's colours (Forward accent, Drop danger, the switch warn while on). The bar
  keeps its own look (one cell between buttons, coloured verbs) until the
  redesign; the Toolbar role's look (two cells, the default button) would change
  the screen.
- **Chain (pinned):** message `editor` (once loaded) → `proxy`; Pending `list`
  → `proxy`, exactly the pane chain.

**Tutorial checklist (ST5 port).** Steps: none new (the Held steps of the
Traffic chapter still pass the headless run). First-visit tour: none. Tip:
none. Practice task: none. Last-card row: none.


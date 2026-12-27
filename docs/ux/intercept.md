# Held spec (the intercept queue)

The view is the layout **Kinds** of the design round of 2026-12-22 (§3 to
§6, §10, tree schema). Placement, chords, hints, toasts and the
`Content-Length` rule are older decisions that still hold (§2, §7 to §9,
§14, §15); the reviews in §12 and §13 are about the view before it.
Shared rules live in `shell.md`, `interaction.md`, `editor.md` and
`theme.md`.

## 1. What it is

The messages the proxy holds until the user forwards or drops them, listed
by **kind**: the method, the host and the path with numbers, ids and the
query left out (`hexe_core::intercept::RequestKind`). A page that polls
sends one kind forty times; the user acts on the kind once, or lets it pass
from then on, and sees the one request that matters.

Nothing leaves until the user acts, or turns intercept off, which releases
everything. A held message always has a row: nothing the view does may leave
a browser waiting for one that is not on screen.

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

From 100 columns, while the left bar is shown, the kinds are its page. From
130 columns beside it the messages of the shown kind stand beside the
message, else under it.

```text
 ← Places              Held │ ─ GET /api/poll · 44 · shop.local ────│   ▶ Forward     [ ] stop its response   [ Drop ]     → Recast
                            │ [ Forward these 44 ]  Let this kind … │ ━ ▸ Request · edited ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 Stopped             oldest │                                       │  1 GET /api/poll?t=1 HTTP/1.1
▸•GET  /api/poll 44  2m 06s │ ▸•GET  /api/poll?t=1           2m 06s │  2 Host: shop.local
  POST /api/cart         9s │   GET  /api/poll?t=2           2m 03s │
                            │   GET  /api/poll?t=3           2m 00s │
                            │                                       │
 Passes by itself    so far │                                       │
 [x] GET /api/ping       31 │                                       │
 [x] static files       212 │                                       │
 [x] responses              │                                       │
 [x] sockets                │                                       │
 [ ] anything new           │                                       │
 [ Forward all 45 ]         │                                       │ 1 change · line 1  t=1 → t=2           Show before   Undo
```

Without the page (under 100 columns, the bar hidden, or after `← Places`)
one list under the message holds the kinds, with the shown kind's messages
under its line, and the last row holds the verbs:

```text
   ▶ Forward     [ ] stop its response   [ Drop ]              → Recast
━ ▸ Request ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 1 GET /api/poll?t=1 HTTP/1.1
  GET  /api/poll 44                                              2m 06s
▸   GET  /api/poll?t=1                                           2m 06s
    GET  /api/poll?t=2                                           2m 03s
[ Forward these 44 ]  Let pass  wider ▾  [ Drop 44 ]   Passes  [ Forward all 45 ]
```

- **A kind of one message is one row and no list of its own**: its row says
  the message's path, and `Let this kind pass` is on the message's bar.
- **Buttons keep their rows.** The message's verbs are the first row and,
  where a list shares the message's column, the kind's verbs the last, so a
  growing or shrinking list moves neither. What stands between Forward and
  Drop is as wide for a response as for a request.
- **The checklist keeps its rows.** `Passes by itself` stands on the last
  rows over `Forward all`, which is there also with nothing to forward. The
  four switches are always its last rows; the user's rules stand above them,
  the newest on top. Kinds that come and go move none of them.
- Kinds keep the order they first came in; a kind that empties goes. Which
  of them waits longest is in the `oldest` column.
- After a message leaves, the next of its kind is shown, else the one after
  it, else the one before.

## 4. The verbs

| Control | Does | Action |
|---|---|---|
| `▶ Forward`, `Drop` | the shown message | `proxy.forward`, `proxy.drop` |
| `[ ] stop its response` | when this request is forwarded, its response is held too (this one only) | `proxy.stop_response` |
| `Forward these N`, `Drop N` | the messages of the kind | `proxy.forward_kind`, `proxy.drop_kind` |
| `Let this kind pass` / `Stop this kind again` | a pass rule for the kind; sends nothing that waits | `proxy.let_pass` |
| `wider ▾` | menu: the kind, its folder, its host, its method, each with how many wait of it | `proxy.let_pass_wider` |
| `Passes` | menu of all that passes, each with a tick | `proxy.passes` |
| `Forward all N` | everything held; intercept stays on | `proxy.forward_all` |
| `→ Recast` | a request, as edited, in a new tab; sends nothing | `recast.send_to` |

**What a press means (QA-3124).** A held message leaves, is dropped or
loses its edit only through an action aimed at it, or at the set it was in
when the user saw it. Every button and every row of the menu carries its
message, its kind, or the last message that was there, and a release runs
what was pressed. What arrives in between stays held; what left in between
is named (`That message already left the queue`). An open row menu stays
about the message it was opened on; when that one leaves, the rows that would
act on the message shown now (Paste, Send to Recast) are off, `its message
left`. The status bar's `forward` and `drop` name their message too.

For 0.4 s after a change these are held back, with `That just changed ·
nothing was done`; the buttons are dim meanwhile:

| What changed | Held back |
|---|---|
| the user's own Forward, Drop or Discard brought up another message, or `Let this kind pass` flipped | clicks on every verb; keys go on, so Forward can be repeated |
| `Forward all` or a kind's verb ran | those clicks, and the keys for all and for a kind |
| the message was replaced by itself, or one arrived in an empty view | those clicks, and every key that sends, drops, lets pass, ticks `stop its response` or undoes the edit |

A row the user picked takes everything at once. The switches of the chooser
take no click and no Enter for 0.4 s after the last message left, `Stop these` / `Turn
off` none after a click on it, and a rule's row none after a rule came or
went.

**Pass rules** live for the session. They are listed under `Passes by
itself` with how many requests each let through; unticking one takes it
back. If a wider rule still lets the kind pass, the toast says so. A
response to a request a rule let pass passes too, unless `stop its response`
was ticked for it. A folder's rule does not match a path that may lead out
of the folder (`/api/../admin`, also encoded): that one stops. `anything
new` is about requests; socket messages follow `sockets` alone.

## 5. The message

- The rule: `Request`, `Response · 200`, `Socket message to the server`,
  then `· edited`, `· before the edit`, `· edit kept`, `· too large to
  edit`, `· rule no-gzip applied`. The framing caveat and the length note
  stand on it (§15).
- **Held response:** the request it answers stands above it, as it was
  sent, read-only, with the lines changed by its edit marked. With fewer
  than 24 rows one of them shows, with the `Request  Response` switch
  (`message-views.md` §4).
- **What the edit changed:** the last row says `2 changes · line 10
  "price":4200 → 1`; `Show before` shows the message as it came (read-only),
  and Forward reads `▶ Send edit` meanwhile; opening Find goes back to the
  edit. `Undo` puts it back as one undoable step. Changed lines are marked in the
  editor.
- `goes to https://10.0.0.5:8443` stands over the message only when it goes
  somewhere else than its URL says. The client's address and the time are in
  the row's menu (`This kind ▸`).
- **The browser gave up (QA-3125):** an edited message stays as a row
  (`gave up`), with the reason and `→ Recast` and `Discard the edit` in the
  place of Forward and Drop. Nobody waits for it, so the verbs for a kind
  and for all leave it. At most 20 are kept; quitting names them (`2 kept
  edits will be lost`).

## 6. The lists

`▸` marks the shown one, `•` (`warn`) an unsent edit, `←` what comes back
from the server. The host follows the path only when the held kinds go to
more than one. The wait turns `warn` after 60 s. Clicking a row shows it;
the wheel scrolls and never changes what is shown. `Enter` goes to the
message, `Tab` steps through what is on screen.

**Nothing held** is the place to choose what stops:

```text
 Intercept is off   Tick what should stop here                  ▶ Stop these

 Stop  What the browser asked for                                      seen
▸[x]   GET    /api/poll            shop.local                            31
 [ ]   POST   /api/cart            shop.local                             2

 [x] anything new   [ ] every response   [ ] socket messages   [ ] static files
```

The rows are the kinds seen this session (at most 200), counted with
intercept off too. With the proxy stopped the view says so and offers to
start it. When a message arrives while the arrows or `Enter` were used here,
the keys do not reach it for 0.4 s, so an `Enter` meant for a tick is not an
edit.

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
| The browser gives up on an edited message | the edit is kept (§5); the toast says why it left | Warn |
| A kind forwarded / dropped | `Forwarded 44 · GET /api/poll` / `Dropped 44 · …` | Info |
| Let pass / taken back | `Passes now · GET /api/poll` / `Stops again · …` | Info |
| Ctrl+F / Ctrl+D outside Proxy › Intercept (other tools and HTTP history) | §7 | Info |
| Send to Recast/Ritual on a response | `A response · send its request from history` (was `This is a response · that takes a request`). Fold into B3+: send the response's originating request. Do that, and this toast goes away. | Info |
| Right-click / `Alt+M` (no E3 yet) | `No menu yet · Ctrl+Shift+P lists actions` (40). As built, `No context menu yet · Ctrl+Shift+P lists act…` overflows with kitty labels. | Info |

## 10. Mouse and keyboard parity

| Capability | Keyboard | Mouse |
|---|---|---|
| Forward / Drop the shown message | `{proxy.forward}` / `{proxy.drop}` | the message's bar (release) |
| A kind, everything | palette, Space menu, `This kind ▸` in the menu | their buttons (release) |
| Let pass, wider, take back | palette, the menus | their buttons, the ticks |
| Show another | arrows in a list | click |
| Choose what stops | arrows and `Enter` with nothing held | click a row |
| Intercept, responses, sockets, static files | `{proxy.intercept_toggle}`, palette | the ticks, the top bar |
| Before / Undo | palette, `{editor.undo}` | the change line |

The new actions ship unbound (`keybindings.md` §3.11).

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

## Tree schema

Built by `tools/proxy/intercept_render.rs` (the view) and
`tools/proxy/held_page.rs` (the left bar's page). Keys after `#`, actions in
`{}`, `«…»` is target-written text (`Origin::Target`). Nothing here is
offered to agents but the view switch and find (`read`).

```text
Lens(held) "Held" = "on" | "off"  ctx=proxy                                 #held
├─ with something held
│  ├─ List "Stopped" count ctx=list            (only without the page)      #kinds
│  │  ├─ ListItem «GET /api/poll» = "44 waiting, 2m 06s" — «host, edited»
│  │  │     [selected?, focused?] {proxy.select_kind primary}               #kind-<n>
│  │  └─ ListItem «GET /api/poll?t=1» = "2m 06s" {proxy.select_item}        #intercept:<id>
│  ├─ Toolbar "Kind actions" (likewise)                                     #kinds-bar
│  ├─ Region «GET /api/poll» = "44 held"  (page, a kind of two or more)     #kind
│  │  ├─ Toolbar "Kind actions"                                             #bar
│  │  │  ├─ Button "Forward these 44" {proxy.forward_kind}                  #forward-kind
│  │  │  ├─ Button "Let this kind pass" | "Stop this kind again" {proxy.let_pass}  #let-pass
│  │  │  ├─ Button "wider" {proxy.let_pass_wider}                           #wider
│  │  │  └─ Button "Drop 44" {proxy.drop_kind}                              #drop-kind
│  │  └─ List "Messages" count ctx=list, items as above                     #members
│  ├─ Toolbar "Held actions"                                                #bar
│  │  ├─ Button "Forward" {proxy.forward primary}                           #forward
│  │  ├─ CheckBox "stop its response" = on|off {proxy.stop_response}        #stop-response
│  │  │     (Label "What it is" for a response or socket message)           #what
│  │  ├─ Button "Drop" {proxy.drop}                                         #drop
│  │  ├─ #let-pass, #wider (a kind of one)
│  │  └─ Button "Recast" {recast.send_to}                                   #recast
│  │     (a kept edit: #recast, "Discard the edit" #discard, Label #why)
│  ├─ Label "Held message" = «→ GET http://… · from 127.0.0.1:5 at 12:01»   #info
│  ├─ RequestView "Request · as sent" = «…» [read-only] ctx=editor          #answers
│  ├─ RequestView{editable} | ResponseView "Request · edited" = «…» ctx=editor  #message
│  │  ├─ TabList "View": Tab "raw" {view.raw}, "pretty" {view.pretty}, both offered  #view
│  │  │     to agents as `read` (not for a socket message, nor while "before" shows)
│  │  └─ the message role's bottom bar; the Request/Response switch where one fits
│  └─ Toolbar "What the edit changed"                                       #change
│     Label "Changes", Label "Change" = «old → new» (a credential: its length),
│     Button "Show before" {proxy.show_before}, Button "Undo" {proxy.undo_edit}
└─ with nothing held
   └─ Region "What stops" = "Intercept is off"                              #chooser
      ├─ Toolbar "Intercept": Label #headline, Label #hint | #why,
      │     Button "Stop these" {proxy.intercept_toggle}                 #switch
      │     | "Start the proxy" {proxy.restart}                             #proxy
      ├─ List "What the browser asked for" count ctx=list                   #seen
      │  └─ CheckBox «GET /api/poll» = on|off — «host, seen 31» {proxy.toggle_seen}  #kind-<n>
      │     (Status "Nothing seen yet" #empty before any)
      └─ Toolbar "Also stops": CheckBox #new {proxy.stop_new}, #responses, #sockets
            {proxy.intercept_ws}, #static {proxy.stop_static}, Button "Passes"  #also

Left bar page:
├─ Button "Places" {proxy.held_places}                                      #held-back
├─ Region "Held kinds" ctx=proxy                                            #held-kinds
│  ├─ List "Stopped" ctx=list, a ListItem a kind                            #kinds
│  └─ Group "Passes by itself"                                              #passes
│     └─ CheckBox «GET /api/ping» | "static files" | "responses" | "sockets" | "anything new"
│          = on|off — "31 passed" {the switch | proxy.take_back}            #static … #pass-<n>
└─ Button "Forward all 45" {proxy.forward_all} [disabled with none]         #held-all
```

- **Mouse:** a sending button's press is a hint of the toolbar role
  (`Hint::press`): the action with what it was drawn for, on release.
- **Give-way on the message's rule:** the title and the framing caveat first;
  of the view switch `pretty` goes first, then all of it. The caveat gives up
  whole parts (what the connection does, then the key). While the pretty view
  is on, the switch is the way back: it stays, and the title gives up its
  `pretty view` for it. The pretty view is read-only, a key typed there goes back to raw and changes
  nothing (`message-views.md` §1.6).
- **Chain:** the messages `editor` → `proxy`; the lists `list` → `proxy`;
  the chooser `list` → `proxy`, or `proxy` before anything was seen.

**Tutorial checklist.** Steps: none (the Traffic chapter's Held steps name
actions, not places). First-visit tour: the step names the verbs of a kind
and the pass rule. Tip: none. Practice task: none. Last-card row: none.

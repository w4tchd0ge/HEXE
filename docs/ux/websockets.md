# Proxy › WebSockets history (B5)

Status: implemented (B5) at `9f4fe9c`. UX review at `be123bf`:
**changes requested** (§7). §6 records the decisions on the open
questions; sections marked *(change)* are the requested target.

The third Proxy sub-tab, next to *Intercept* and *HTTP history*: every
WebSocket message the proxy relayed, newest at the bottom, and a viewer for
the selected one. Modelled on a "WebSockets history" tab (domain only).

## 1. Layout

```text
 Intercept   HTTP history   WebSockets history
┌WebSockets history · 12──────────────────────────────────────────────────┐
│ / filter…                       both ways all types edited hex          │
│   #  Conn Dir      Type   Length UTC      Fl  URL                       │
│   4   #3 ← client text      24 B 22:13:24 Z   wss://chat.example.com/…  │
│ ▸ 5   #3 → server text      25 B 22:13:25 E   wss://chat.example.com/…  │
└─────────────────────────────────────────────────────────────────────────┘
┌Message #5 → server · text · 25 B · edited───────────────────────────────┐
│ {"type":"chat","text":"hi there"}                                       │
└edited · original 8 B────────────────────────────────────────────────────┘
```

- **Table** (55 %): filter bar, header, one row per message. Columns: `#`
  message id, `Conn` (the history id of the upgrade request: the
  connection), `Dir` (`→ server` / `← client`), `Type` (`text`, `binary`,
  `close`, `ping`, `pong`, `cont`, `0x3`…), `Length` (payload; decoded size
  for compressed messages), `UTC`, `Fl` flags, `URL` (`ws://` / `wss://`).
  Narrow terminals drop `UTC`, then `Conn`, then `Fl`.
- **Flags**: `E` edited in intercept, `D` dropped in intercept, `Z` sent
  compressed (`permessage-deflate`), `…` truncated (larger than the
  per-message cap), `!` protocol note (unmasked client frame, reserved
  opcode, …; the note is in the viewer's bottom border).
- **Message** (45 %): the payload read-only as text (non-UTF-8 bytes as
  `\xNN`) or hex. Title: id, direction, type, size and flags. Bottom
  border: the protocol note, `edited · original N B`, or `first 256 KiB of
  N` for long payloads. An empty payload (close without a code, empty ping)
  says `Empty message`.
- Title counts: `WebSockets history · N`, `· N matching` while filtered,
  `· newest 5000` when older messages exist than the view mirrors.

## 2. Filters

| Chip / key | Does |
|---|---|
| `both ways` / `→ server` / `← client` · `t` | cycle the direction |
| `all types` / `data` / `control` · `m` | cycle the message type |
| `edited` · `e` | only messages edited or dropped in intercept |
| `hex` · `b`, **`alt+t` (change, §7 #3)** | show the message as hex (a view switch, not a filter); `alt+t` works from both panes, as Transmuter and Scry's text/hex switch |
| `clear` · `x` | clear every filter (shown while any is set) |
| `/` | text filter: ASCII case-insensitive substring of the payload or URL |

Typing in the text filter queries after 150 ms; Enter applies now and keeps
the text, Tab or a click elsewhere keeps it, Esc restores what the field
opened with. ↑/↓ still move the table while typing.

## 3. Keyboard and mouse

Chain `global > proxy > websockets > list` in the table,
`global > proxy > editor` in the viewer.

- `j`/`k`/arrows, PgUp/PgDn, Home/End (`g`/`G`) move the selection; the
  first ↑ with nothing selected takes the last shown row. Enter focuses the
  message. Tab / Shift+Tab switch panes.
- `Alt+Shift+W` (`proxy.show_websockets`) goes to this view from anywhere;
  the sub-tab label is clickable.
- Mouse: click a row to select it, double-click to open the message; click a
  chip to toggle it; click the filter text to edit it; the wheel scrolls the
  hovered pane; drag selects in the viewer. Right click on the table opens
  the filter menu (also the WebSocket intercept toggles); on the viewer, the
  editor menu (copy, …).
- New messages never move the selection; while the last row is visible the
  table follows the newest.

## 4. Intercept (WebSocket messages)

Off by default. *Toggle intercepting WebSocket messages to the server* /
*… to the client* (palette, or the table's right-click menu) switch each
direction; both obey the master intercept switch (`Ctrl+T`) and, by
default, only in-scope connections (the handshake URL against the target
scope).

- A held message appears in the Intercept queue as `→ ws:text` /
  `← ws:binary` with the `ws://` URL; the editor shows the payload as plain
  text (no HTTP parsing, no framing warning). Forward sends it (edited: as
  one new frame of the same type; towards the server with a fresh mask),
  Drop discards just that message (the connection stays open). An empty
  edit is a valid empty message.
- Send to Recast / Ritual / copy-as on a WebSocket item says
  `A WebSocket message · not an HTTP request` (WebSocket Recast is a later
  item). Copy URL copies the `ws://` URL.
- Toasts: `WebSocket message intercepted`, `N WebSocket messages
  intercepted`, `N messages intercepted` when mixed with HTTP.
- While either direction is switched on, in-scope handshakes lose their
  `permessage-deflate` offer, so held messages can be edited and dropped
  safely. A connection that negotiated compression before (intercept turned
  on later) only offers messages for interception in directions without
  context takeover.
  Accepted, but it must be visible (status bar, handshake caveat, config
  switch): §6.7.

## 5. Copy rules

- Empty: `No WebSocket messages yet` · `Open a page that uses WebSockets
  through <listener>` · **(change, §7 #2)** `<menu key> menu · intercept
  WebSocket messages` · `<key> HTTP history`. The old third line pointed at
  the Intercept view, which holds nothing while the WebSocket toggles are
  off (the default).
- Toggle toasts **(change, §7 #2)**: with the master switch on, as built
  (`WebSocket messages to servers: intercepted`, `… pass through`). With
  it off, turning a direction on says `WS messages to servers armed · ^T
  starts` (the live `Ctrl+T` label, ≤ 44 cells), since nothing is held
  until `Ctrl+T`.
- No match: `No matching messages`.
- Store failure: `WebSockets history unavailable` + the error.

## 6. Decisions (were the open questions)

1. **Grouping by connection: no grouping mode; a connection filter
   instead (fold).** A grouped tree would break the flat-table model
   shared with HTTP history and Logger (selection, follow mode, `N new`).
   Instead: a click on a `Conn` cell, or the row menu's `Only connection
   #3`, sets a `conn #3` chip (active style, before `clear`; `x` clears
   it). The row menu also gets `Show handshake in HTTP history` (selects
   row #3 there). That answers "what else happened on this socket" and
   "what did the upgrade look like" without a second layout.
2. **Intercept toolbar: a `WS` button where it fits, a menu everywhere
   (fold).** At 80 columns the toolbar is full (74 of 79 cells), so two
   more toggles cannot be buttons. One button `[ WS off ]` / `[ WS → ]` /
   `[ WS ← ]` / `[ WS →← ]` (`text_muted` off, `text` on, like
   `Responses`) sits right of `Responses` from 86 columns and drops
   **first** when short of room. A click opens a two-row menu with the
   two checked toggles (the same items as the WebSockets table's menu).
   A right-click on the toolbar opens the same *Intercept options* menu
   (`Intercept responses`, `Intercept WebSocket messages to the server`,
   `… to the client`, all checked items), so 80×24 also has a mouse path.
   The status bar carries the state at every width (§7 #1).
3. **Close codes: decoded in the viewer, not the table (fold).** The Type
   column stays `close` (width 6; most rows are data). For a close frame
   the viewer's bottom border reads `close 1000 normal closure` or
   `close 1008 policy violation · reason "bye"` (RFC 6455 §7.4 names,
   `close 4000 application` / `close 3000 registered` for the ranges,
   `close · no code` for an empty payload, `! close code 1005 is reserved`
   as a protocol note). The body stays byte-exact (two code bytes as
   `\x03\xe8`), as raw bytes are authoritative. A protocol note still
   wins the border; the code then moves into the title.
4. **`alt+shift+w` is a good chord: kept.** `W` for WebSockets matches its
   siblings `alt+shift+h` / `alt+shift+i` (global, nameable in toasts).
   It is free in every context. `alt+w` (close Recast/Ritual tab,
   Scry words) differs by Shift. With Caps Lock on, legacy terminals
   can turn `alt+w` into `alt+shift+w`, but that only switches view and
   destroys nothing. It is ESC + `W`, which every terminal delivers, so it
   needs no alternate. Missing: `docs/KEYBINDINGS.md` lists neither it nor
   the `[websockets]` context (§7 #5).
5. **Flag letters: kept as letters, with a readable header and colours
   by meaning (fold).** Single letters keep the column at 3 to 5 cells,
   and users know the `Edited` idea. But `Fl` is not a word and every
   letter is `warn` today. Target: header `Flags` (column 5 wide, the URL
   gives 2 cells). `E` and `D` (your edits) `warn`, `!` (protocol note)
   `warn` bold, `Z` and `…` (facts about transport) `text_muted`. The
   viewer title spells out every flag of the selected row, so selecting a
   row decodes it: add `compressed` when `Z` was not decoded (as built,
   only `decompressed` shows) and `protocol note` when `!` (the note
   itself stays in the border). Legend: the `?` overlay's WebSockets
   history section gets one line, `Flags: E edited · D dropped · Z
   compressed · … truncated · ! protocol note`.
6. **Discovering WebSocket interception.** Today it is reachable only
   from the palette and the right-click menu of a table that most people
   open only after they want it, so it is effectively hidden. Paths after
   this review: the status bar `WS` segment (§7 #1), the empty-state line
   and the toasts (§7 #2), the Intercept toolbar button and menu (§6.2),
   the palette (as built; `ws` already fuzzy-matches), and the `?`
   overlay.
7. **Stripping the deflate offer: acceptable, and must be visible.**
   Keeping it tied to the WebSocket toggles rather than the master switch
   is right. The common flow is to arm interception, load the page, then
   press `Ctrl+T` just before the interesting action, and a socket opened
   while the master switch was off would otherwise be compressed with
   context takeover and could never be edited or dropped safely. The
   toggles are an explicit opt-in, it only touches in-scope handshakes by
   default, and the server merely loses an optional extension. But a
   testing tool must not change traffic invisibly:
   - the status bar shows the armed toggles even when the master switch
     is off (§7 #1). That is the "it is on" signal;
   - the handshake's HTTP history Request pane shows the caveat
     `permessage-deflate offer removed (WebSocket intercept)` in its
     bottom border (`warn`, same slot as the other caveats,
     `proxy-history.md` §8), from a note the recorder stores on the
     exchange (fold, needs a core field);
   - a config switch `proxy.websocket.strip_deflate = true` lets a user
     who must see the server's real compression behaviour turn it off;
     interception then only offers messages in directions without context
     takeover (as built for late toggles) (fold).

## 7. UX review (`be123bf`)

Reviewed from the snapshots (`websockets_{80x24,120x40,empty_80x24}`, the
re-recorded Proxy, Intercept, palette, help and shell snapshots), the
tests in `websockets_tests.rs`, the keymap, and the rendering and menu
code. Nothing was built (QA was reviewing the code in parallel).

Checklist:
1. *Obvious what it is / what next*: the table, viewer and titles are
   clear, and the empty state teaches traffic but not interception (#2).
2. *Keyboard = mouse*: chips, rows, sub-tab and menu all work. Gap: hex is
   bound only in the table chain, so the viewer (`editor > proxy`) cannot
   toggle it by key, and its `hex` hint resolves to no key (#3). The menu
   uses "Cycle direction / type" items. Radio rows are better (#9).
3. *Hidden things*: WebSocket interception (§6.6), and that deflate
   stripping is active (§6.7).
4. *Consistency*: the strip, the pane style and the filter bar match HTTP
   history. Off: the id cell `#5` (HTTP history: `5`), Length `25 B`
   (HTTP history: plain bytes), `ws:text` in Pending vs `ws text` in the
   info line, and `b` for hex where Transmuter and Scry use `alt+t` (#3,
   #4, #12).
5. *Sizes*: the strip with all three sub-tabs is 51 cells at most (with a
   3-digit pending badge), so it fits at 60×16 (snapshots
   `min_size_60x16`, `history_stacked_60x16`, `intercept_request_60x16`).
   The table at 60 columns drops `UTC` and keeps a 17-cell URL (computed
   from `widths`). There is no WebSockets snapshot at 60×16 or 200×60 and
   none of a WebSocket intercept item, so they are not verified (#4).

Strip check: every re-recorded Proxy snapshot shows ` Intercept   HTTP
history   WebSockets history ` without clipping at 80×24 and 60×16. Good.

**UX CHANGES REQUESTED [B5]**

Fix now:
1. **Status bar WS segment.** After `Intercept on|off`, add `· WS →`,
   `· WS ←` or `· WS →←` while a WebSocket toggle is on. Style it like the
   intercept word (`warn` bold when the master switch is on, `text_muted`
   when off). It stays at every width (it is ≤ 8 cells, and hints give way
   first). Snapshot at 80×24 with master off and WS → on.
2. **Teach interception.** Empty-state line 3 becomes `<menu key> menu ·
   intercept WebSocket messages` and line 4 `<key> HTTP history` (both
   live labels, ≤ 58 cells). Toggle toasts with the master switch off use
   `WS messages to servers armed · ^T starts` (and `… clients …`) (§5).
3. **Hex from the viewer.** Bind `websockets.hex` also to `alt+t`, reachable
   from both panes (a context in the viewer chain, never bare letters there:
   read-only editors keep typing keys). Keep `b` in the table. The viewer's
   `hex` hint then shows `M-T hex`.
4. **One WebSocket label in Intercept, and snapshots.** Use `ws:text` /
   `ws:binary` in both the Pending row and the info line. The Pending
   `what` column is 7 cells, so `ws:binary` is cut. Widen it to 9 while a
   WebSocket item is queued. Add snapshots: an intercepted `ws:binary` at
   80×24 and 60×16, WebSockets history at 60×16 and 200×60, and one styled
   (16-colour) table to show the flag colours.
5. **Docs.** `docs/KEYBINDINGS.md`: add `Alt+Shift+W` next to the other
   *Go to Proxy …* chords, a `[websockets]` section (`t m e b x`, `/`), and
   the WebSockets table to the context-menu table. Fix the keymap comment
   "Palette (and the intercept toolbar) only" (there is no toolbar button
   yet).

Fold:
6. **B5 follow-up**: flags as §6.5 (header `Flags`, colours by meaning,
   title spells out `compressed` / `protocol note`, legend line in `?`).
7. **B5 follow-up**: binary messages open in hex by default (as the editor
   does for binary bodies, `editor.md` §6). The `hex` chip shows the
   effective state, and `b` / `alt+t` override it per view.
8. **B5 follow-up**: close codes in the viewer border (§6.3).
9. **B5 follow-up**: right-click on a row adds row actions (`Copy URL`,
   `Copy payload`, `Only connection #N`, `Show handshake in HTTP history`)
   above the filters. Direction and type become radio rows (`Both
   directions` / `To server` / `To client`, `All types` / `Data` /
   `Control`) instead of "Cycle …". `conn #N` chip as §6.1.
10. **B5 follow-up**: Intercept toolbar `WS` button and the *Intercept
    options* right-click menu (§6.2, `intercept.md` §14).
11. **B5 follow-up (core + UI)**: the handshake caveat in HTTP history and
    the `strip_deflate` config switch (§6.7, `proxy-history.md` §8).
12. **B5 follow-up**: id cells without `#` (header `#`, as HTTP history);
    `Conn` keeps `#3` (a reference). Length is plain bytes, right-aligned,
    as in HTTP history. The long-payload caveat uses HTTP history's
    copy and capitalisation (`First 256 KiB of 1.2 MiB`).
13. **WebSocket Recast item**: an edited message's viewer offers
    `original` / `edited` (a chip and `alt+o`), as comparable tools do. Today only
    `original N B` is shown.
14. **B5 follow-up**: in the Intercept editor menu, Send to Recast /
    Ritual / copy-as on a WebSocket item are disabled rows with the
    reason `WebSocket message` (as other disabled menu rows), rather than
    enabled rows that toast a refusal. The keys keep the toast.

## 8. Re-check (at `2d635c4`; fixes `83e2b66`)

Reviewed from the new snapshots (`status_ws_armed_intercept_off_80x24`
and its `_styled` twin, `intercept_ws_binary_{80x24,60x16}`,
`websockets_{60x16,200x60,80x24_c16}`, the re-recorded
`websockets_{80x24,120x40,empty_80x24}`), the keymap, `KEYBINDINGS.md`
and the toast code. Nothing was built.

Fix now:
1. **Status segment**: done. `Intercept off · WS →` is muted with the
   master switch off (styled snapshot: one `text_muted` run up to the
   hints) and `warn` bold when on. It stays at every width, and at 60
   columns the worst case `Intercept on · 2 pending · WS →←` is 39 cells.
2. **Teaching**: done. The empty state reads `Shift+F10 menu · intercept
   WebSocket messages` / `Alt+Shift+H HTTP history` (live labels, 45
   cells). The armed toasts are `WS messages to servers armed · ^T
   starts` (and `… clients …`), with the key resolved from the live
   keymap, Info.
3. **Hex from the viewer**: done. `websocket_message` context
   (`alt+t` only, no bare letters), table `b` + `alt+t`. The chain is
   documented.
4. **One label, snapshots**: done. `ws:binary` in the info line and the
   Pending row. The `what` column is 9 cells while a WebSocket item is
   queued, and `GET` rows align under it at 80×24 and 60×16. All the
   asked-for snapshots exist. 60×16 keeps all four chips, `Flags` and a
   15-cell URL. 200×60 shows `UTC` and the full URL, with nothing
   stretched.
5. **Docs**: done. `Alt+Shift+W`, `[websockets]` / `[websocket_message]`,
   the context-chain rows and the context-menu row are in place, and the
   keymap comment is fixed.

Folds done: #6 (`Flags` header; the c16 dump shows `E`/`D` `warn`, `!`
`warn` bold), #7 (binary opens in hex in the history viewer), #8 (close
codes in the border). Two found-on-the-way bugs were fixed too: the
spurious `· to https://host` note, and the selected row scrolling out of
view on shrink.

Note: in Intercept, a `ws:binary` message shows as `\xNN` escapes rather
than hex. That is right for an editable item, matching an editable
request body (hex is the read-only view, `editor.md` §6), so #7 does not
apply there.

**UX SIGN-OFF [B5]**

Open folds, carried as B5 follow-ups (none blocks):
- #6 remainder: the `?` overlay legend line `Flags: E edited · D dropped
  · Z compressed · … truncated · ! protocol note`.
- #9 row actions and radio rows in the row menu, `conn #N` chip.
- #10 Intercept toolbar `WS` button and the *Intercept options* menu.
- #11 handshake caveat in HTTP history, `strip_deflate` switch.
- #12 id cells without `#` (still `#5` in every snapshot), plain-byte
  Length.
- #13 `original` / `edited` switch for edited messages.
- #14 disabled Send to Recast / Ritual / copy-as rows with the reason
  `WebSocket message` in the Intercept editor menu.

## 9. Tree schema [ST5, built]

Traffic › sockets on the semantic tree (`docs/arch/semantic-tree.md` §16 WP-T5,
D13; builder `crates/hexe-tui/src/tools/proxy/websockets/view.rs`, pinned by
`tree__traffic__sockets` in `tools/proxy/snapshots/` and the
`tree__traffic__sockets*.txt` captures). The tree drives the drawing (the header
from the visible `ColumnHeader`s, the rows from the `Row` nodes, the viewer
through the rule and the message role), the dispatcher's chain, help and palette
by node. Keys after `#`, `«…»` is target-written text. No node action: the
view's keys stay the keymap's (`[websockets]`, `[websocket_message]`), nothing is
offered to agents.

```text
Window "HEXE"                                                              #root
└─ Lens(traffic) "Traffic" = "sockets"  ctx=proxy                           #traffic
   ├─ Region "Messages" ctx=websockets                                      #list
   │  └─ Table "WebSockets history" count={rows, first shown} [focusable, focused while no row is] ctx=list   #table
   │     ├─ Row "Columns"                                                   #header
   │     │  └─ ColumnHeader "#" | "Conn" | "Dir" | "Type" | "Length" | "UTC" | "Flags" | "URL"
   │     │       = "ascending" | "descending" (the sorted one; default `#` ascending, oldest first)
   │     │       [selected: the sorted one, hidden when the width sheds it]
   │     │       {websockets.sort.<column> (agent=read)}                    #id | #conn | … | #url
   │     ├─ Row "5" — «protocol note» [selected?, focused while the list has the keys]   #ws-message:5
   │     │  └─ Cell "#" = "5" … Cell "URL" = «wss://app.test/chat»          #<column>
   │     └─ TextInput "Filter" [focused] ctx=text_input                     #field  (while typed)
   └─ Region "Message" [hidden while the peek is closed] ctx=websocket_message   #message
      └─ Document "Message 5 → server · text · 31 B · edited" = «text · 31 B»
            — «edited · original 12 B» | «! note» | «close 1000 normal closure»
            [focusable, read-only, focused?] ctx=editor                     #viewer
```

- **Keys:** a row is its message id (`ws-message:<id>`, new `NodeKey` variant,
  additive), wherever it scrolls; the table holds the rows drawn and the `Count`.
- **Chain (pinned):** list `list` → `websockets` → `proxy` (`text_input` first
  while the filter is typed); viewer `editor` → `websocket_message` → `proxy`.

**Tutorial checklist (ST5 port).** Steps: none new. First-visit tour: none.
Tip: none. Practice task: none. Last-card row: none.


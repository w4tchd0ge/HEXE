# Proxy › HTTP history spec (B7)

Owner: ux-engineer. Status: **B7 signed off at `3cf3dc4`** (§12). The
first review at `7c23070` requested changes (§11); all fix-now requests
are done. This file records the history table, the filter bar
and the two message panes as built, plus the review decisions. Shared
rules live in `interaction.md`, `shell.md`, `editor.md` and `theme.md`.
This file only records what is specific to the history and any deviations.
The third sub-tab, *WebSockets history* (B5), has its own spec in
`websockets.md`.

Evidence: snapshots in `crates/hexe-tui/src/tools/proxy/snapshots/` and
`crates/hexe-tui/src/ui/snapshots/hexe__ui__tests__proxy_*`, plus the
real binary in a pty at 80×24, 72×24 and 60×16 with curl traffic through
the proxy to a local `http.server`.

## 1. What it is

The Proxy › HTTP history: every message that went through the proxy,
newest first (since playtest B3, 2026-12; newest last before), with the
selected message shown read-only below.

**Proxy-only since G3** (`ee7eb2b`, confirmed in `logger.md` §10 Q1).
Before G3 the table also listed Recast and Ritual rows (they share
the project's history store). Now it is the `source = proxy` view; every
tool's rows are in the Logger. While the proxy-only count loads, the
title shows no count. When only other tools have rows, the empty state
adds `Recast and Ritual requests are in Logger` (`logger.md` §10 #10,
done).

```
┏ ▸ HTTP history · 6 of 12 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ Filter: missing          2xx 3xx 4xx 5xx  hide:static params scope mime:all clear ┃ ← filter bar
┃    #▲ Host           Method URL                Status Length MIME   UTC      ┃ ← header (click sorts)
┃ ▸●* 1 127.0.0.1:18090 GET   /missing0          404       520 html   22:23:32 ┃ ← ▸ selection, ● highlight, * comment
┗ * needs auth check ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ 3 new ↓ ━┛ ← comment (§5), badge (§6)
┌ Request · 117 B ─────────────────────┐┌ Response · 404 · 520 B · 30 ms ──────┐
│GET /missing0 HTTP/1.1                ││HTTP/1.0 404 File not found           │
└ 1:1 · 0/117 B ──── No body · read-only┘└ 1:1 · 0/520 B ─ HTML · utf-8 · read-only┘ ← editor status in border (§8)
```

(The sketch matches the build at `3cf3dc4` in structure. The snapshots
are the reference for exact copy and order. `30 ms` is the folded
spacing of §12 #1.)

## 2. Layout (decision 7)

- Panes in reading and Tab order: **HTTP history** (top), **Request**,
  **Response**. Rows split 55/45. The bottom half is `Cols` 50/50 and
  stacks to `Rows` 50/50 below 80 columns (`shell.md` §1, R10).
- **The sizes stand.** At 80×24 the table shows 8 rows and each message
  pane shows 8. At 60×16 the table shows 4 and each stacked message pane
  shows 1. That is cramped but usable, and it degrades without overlap.
  At 72×24 the stacked message panes keep 3 rows each. The editor status
  row must move into the border (§8) so that those rows hold content.
- **Splitters: yes, both are draggable** (history | messages, and request |
  response) once the shared `PaneSet` splitter lands. They use the static
  grip glyph of `interaction.md` §6 and there is no hover state. Ratios are
  kept for the session. Fold into D1 (Recast needs the same splitter).
  D1 also decides whether Request and Response become one tabbed pane
  below 80 columns instead of stacking. *Decided in the G1 review: yes,
  as a `PaneSet` deck when a stacked pane would get fewer than 4 content
  rows (`shell.md` §1, `target.md` §2). Proxy adopts it in B7+.*

## 3. Table

### 3.1 Columns (decision 4)

Display order follows convention: `# Host Method URL Status Length MIME Title TLS
Time Took Tool Comment`. Each row starts with a 3-cell prefix: `▸`
(selected, `accent` bold), `●` (highlight colour), `*` (has a comment,
`text_muted`).

**Priority: decided as built.** `#`, Host, Method, URL and Status are
always shown. The optional columns are added in this order while they fit
at their minimum width: Length, MIME, Time, Title, Took, TLS, Tool,
Comment. Leftover width goes to Host (cap 20), Title (cap 32), Comment
(cap 24), and then to URL. Time beats Title at 80 columns because it
costs 9 cells to Title's 11, and the order of events is what you scan
for. Title appears from about 84 columns.

**Time is UTC: accepted for v1, but say so.** Rename the header to `UTC`.
The values stay `HH:MM:SS`. Reasons for keeping UTC:
- it matches the `Date:` header of every response shown right below it;
- it has no timezone dependency;
- the header makes the zone explicit, so nobody misreads it as local time.

The palette title becomes `Show or hide history column: Time (UTC)`. A
`[ui] clock = "utc" | "local"` option, and showing the date when the
history spans more than one day, are deferred (§11 #20).

**Header rules.**
- Headers are `text_muted` bold. The sorted column is `text` bold with
  `▲`/`▼`.
- **The arrow must never truncate the header** (done). **Decided at
  sign-off:** only the *sorted* column reserves the arrow's cell, so
  its width is `max(min, header + 1)` and the others keep `min`. Sorting
  can therefore shift the columns to its right by one cell (Host gives
  it back: `www.example.c…` becomes `www.example.…`). Accepted: reserving
  a cell in every sortable column would cost 6 cells of URL at 80
  columns, all the time, to avoid a one-cell shift on a deliberate click.
- Clicking a sortable header sorts by it, and a second click reverses.
  TLS and Comment are not sortable and their headers are inert.

**Cell rules (as built, approved).**
- Control characters become `·`, so traffic cannot inject escapes.
- Method is bold. `#`, Time and Took are `text_muted`.
- Status uses the `http.status_*` colours: 2xx `ok`, 3xx `info`, 4xx
  `warn`, 5xx and `ERR` `danger`, and `drop` or `—` `text_muted`.
- **A pending row** (CQ-5, `docs/design/pending-rows.md`): a request that
  went upstream and is not answered reads `wait` in Status (`···` in the
  lens list's three cells; a word, not a colour). The response pane says
  `Waiting for the server` / `Only the request was recorded so far`. When
  the answer or the failure arrives the row changes in place: same `#`,
  selection and scroll untouched; the shown exchange is read again.
- Length is right-aligned.
- **Host keeps its port** when cut. Cut the host name and keep `:port`
  (`127.0.0…:18090`), because the port is what tells two local targets
  apart (§11 #14).

### 3.2 Selection and default position (decision 1)

**Changed by playtest B3 (2026-12): newest first.** The Proxy history
(Traffic › `proxy`) opens sorted by `#` **descending**: the newest row is
the top row, the viewport starts there and follow mode pins it there. There
is no config key; `Reverse history sort order` gives `#` ascending for the
session. The Logger (Traffic › `all`) opens the same way (the user's answer
of 2026-12-13); Target's contents table keeps `#` ascending. Everything below that says "the newest end" means the top under
the default order and the bottom under `#` ascending; `Home`/`g` reach the
newest row under the default order, `End`/`G` under `#` ascending. The
order is on screen: the list's header reads `#▼`, and the help overlay's history group
starts with `Newest first: Move to top is the newest request, Move to
bottom the oldest` while the Proxy history is the place.

**Before B3 (kept for the record): the as-built default.** The table opened
sorted by `#` ascending, scrolled to the newest end, with nothing selected,
in follow mode. Comparable tools open at the top, but the newest traffic is what a terminal
user came to see, especially when reopening a long project. With nothing
selected the panes stay empty, so live traffic never triggers record
loads.

- **First move with nothing selected:** `↑`/`k` selects the **last**
  visible row (the newest one while following) and `↓`/`j` selects the
  first visible row. Today both select the top visible row, so pressing
  `↑` at the tail jumps away from the newest message (§11 #2).
- Click selects. Double-click or `Enter` focuses the Request pane. The
  wheel scrolls the viewport and never moves the selection.
- **The panes always mirror the visible selection.** When the filter
  hides the selected row, there is no selection and the panes show their
  empty state. Today the panes keep showing a row the table no longer
  lists (`0 of 6`, but the Request still shows #1). If the filter is
  loosened again, restore the selection by id where the window still holds
  it (§11 #7).

### 3.3 Row actions and bindings (decision 2)

**Decision: bind them, in a new `[history]` context.** It is not `[list]`,
because `[list]` is shared by every list in the app, and it is not
`[proxy]`, because B3 will add an intercept-queue list to Proxy. The
history pane's chain becomes `global > proxy > history > list` (with
`> text_input` while a field is open). Logger reuses `[history]` later.
`[list]` binds none of these keys, and the text-entry stop keeps them out
of the filter field, so bare letters are safe
(`interaction.md` §3.2, amended).

| Action id | Title (palette, help) | Default | Why this key |
|---|---|---|---|
| `history.highlight_next` | Highlight history item (next colour) | `h` | mnemonic; the cycle ends at "none" |
| + `history.highlight_prev` | Highlight history item (previous colour) | `H` | steps back; from none it goes to Gray, then up the list |
| `history.comment` | Comment on history item | `c` | opens the note window (§5) |
| `history.delete` | Delete history item | `Del` | opens the confirm dialog, which is the second keystroke (`interaction.md` §3.5, amended) |
| `history.sort_next_column` | Sort history by next column | `s` | |
| `history.toggle_sort_dir` | Reverse history sort order | `S` | shift+letter arrives as the upper-case char on every terminal |
| `history.filter.clear` | Clear history filters | `x` | non-destructive and one step; it never fires from inside the field |
| `nav.top` / `nav.bottom` (`[list]`) | Move to top / bottom | add `g` / `G` | macOS laptops have no Home/End; vim parity with `j`/`k` |

All of these keys are legacy-deliverable (no kitty needed). The filter
chips, the MIME cycle, `Select newest history item` and the column toggles
stay palette-only. The chips and the badge are also clickable, and E3
adds the header menu. That is enough paths for actions you use rarely.

Not bound on purpose:
- `d` for delete, because it reads as Drop next to `^D`;
- `Backspace` for clearing the filter, because it gets pressed by
  accident;
- `Ctrl+L`, because users expect it to redraw the screen.

### 3.4 Highlight display (decision 3)

**Decision: keep the `●` marker in the prefix. Do not tint the row.**
- A tinted row background competes with the selection band. It breaks the
  status colours' contrast on 9 different backgrounds. And it turns into an
  unreadable patchwork, the "list full of red rows" that `theme.md` §3.3
  already rules out for severity.
- The dot is a glyph, so it needs only the ≥ 3.0 non-text contrast on
  `bg` and on `selection`.
- In `none` colour mode every highlight is the same `●`. This is accepted:
  it still says "highlighted".
- Colours become theme tokens (`theme.md` §3.4) instead of the literals in
  `Theme::highlight` (fold into A6).
- When a "highlighted only" filter or a Highlight column arrives, it reuses
  the same tokens.

## 4. Filter bar (decision 5)

Row 1 of the history pane, always visible once there is history.

| State | Left side | Style |
|---|---|---|
| idle, no text | `/ filter…` (the key comes from the live keymap) | key `key`, text `text_muted` |
| field open | `Filter: ` + text + caret. Empty → muted placeholder `url, host or header text` | label `accent` bold, text `text` |
| closed, text set | `Filter: ` + text (fitted) | label `text_muted`, text `text` |

**Chips** are right-aligned, and each one is a click target:

```
2xx 3xx 4xx 5xx  hide:static params scope mime:all clear
```

- On: `key` fg, bold and reverse. Off: `text_muted`. Reverse is the
  colour-free cue.
- The status chips are a group: none on means any status, including rows
  with no status. They are separated from the other chips by 2 spaces.
- **`static` is renamed `hide:static`.** Every other toggle reads "show
  only X" when on, and this one hides. The `key:value` form matches
  `mime:all`.
- `mime:<preset>` cycles on click: all, html, json, script, xml, css,
  text, image, binary, then all again.
- **`clear`** is new. It appears only while any filter is active and fires
  `history.filter.clear`. It is never dropped.
- When space runs short, chips are dropped from the right, but `clear` is
  kept, and the text keeps ≥ 18 cells.

**Typing.** The query runs 150 ms after the last key. `Ctrl+U` empties
the field, `Ctrl+A`/`Ctrl+E`/`Home`/`End`/arrows move the caret, and
`↑`/`↓` still move the table selection underneath. Paste takes the first
line.

**Esc and Enter (decided: Esc cancels).** As built, Esc and Enter both
keep the filter, and the hint `Esc close` does not say so. More
importantly, terminal users from k9s, lazygit and fzf expect Esc to
abandon what they typed. The rule becomes:
- `Enter` keeps the text and closes the field.
- `Esc` restores the text the field opened with (the live preview is
  undone) and closes the field.
- Blur (Tab, a click elsewhere) keeps the text, the same as Enter. Typing
  is never lost to a stray click.
- A comment is not written here: it has its own window (§5).

Field hints: **`Esc cancel`** (decided at sign-off; was `Enter apply ·
Esc cancel` / `Enter save · Esc cancel`). Enter is a typing key inside
`[text_input]`, so it has no status-bar hint, the same as Recast's
target field. That is acceptable here: the filter applies live, Enter
and blur both keep, and only Esc needs saying because it is the one key
that throws the text away.

**Counts.** The title reads `HTTP history · 12` and, while any filter is
active, `HTTP history · 6 of 12`. Approved. Together with the persistent
`Filter: …` text and the `clear` chip, a closed filter is obvious at a
glance.

**No matches** (in the table body, below the header):

| Line | Copy |
|---|---|
| headline | `No matching items` |
| teaching | `{n} item(s) hidden by the filter` |
| teaching | `{nav.search} edit · {history.filter.clear} clear filters` |

This replaces `/ edit · palette: Clear history filters`.

## 5. Comments

- **One way to write a note** (user decision 2026-12-31): `c`, `note…` and
  *Comment…* open the note window the Map has (`entity-graph.md` P5b), here on
  the selected request. The line that stood in the filter's place is gone.

```text
┏ Note · #12 GET /reports/3.pdf ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ ask Sam                                                      ┃
┃ before the retest                                            ┃
┃                                                              ┃
┃                                         [ Save ]  [ Cancel ] ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- `Enter` is a new line; `Tab` goes to Save. **A click outside saves** (not on
  the status line, whose hints are buttons). Nothing changed: it closes.
- **Nothing is lost unasked.** `Esc` and Cancel ask `Discard your changes?`
  when there are any, with *Keep editing* the default; saving an empty note
  over one asks `Remove the note?`. A note that could not be saved stays in
  the window with the reason.
- A note opens with the caret at its end. Its byte counter shows only from 90 % of
  the limit (16 384 bytes).
- **Where one line fits** (the Comment column, the exchange's line, the list's
  rule, the peek) a longer note shows its first line and how many more there
  are: `ask Sam +1 line`, cut with `…` where that is too long. Nothing else shows or searches a note's text: the
  filter has `note:yes` / `note:no`, and no copy or export carries it.
- The Logger has the same window and the same line. The window moves like the
  tags window (`theme.md` §11.3) and the list under it stands still.
- The `*` prefix marks a commented row.
- The Comment column has the lowest priority, so below about 196 columns
  the text was invisible unless you opened the editor.
- **New:** the history pane's bottom border, left side, shows the
  **selected row's** comment as `* <text>` (`text`, cleaned and fitted,
  leaving room for the badge) whenever the Comment column is not shown.

## 6. Live traffic, follow mode and the "N new" badge (decision 6)

**Badge placement: approved.** The badge reads ` 3 new ↓ ` (or `↑` when
the newest end is at the top). It sits in the history pane's bottom
border, right-aligned, 2 cells from the corner. It is `accent_fg` on
`accent`, bold, because it is a control (`theme.md` §1). Clicking it runs
`Select newest history item`. It is hidden when the pane is narrower than
the badge + 4.

**Follow rules (changed: the selection is the user's).**
1. Follow pins the **viewport** to the newest end. It is on at startup.
   It turns on again when the user moves the viewport or the selection to
   the newest end (`End`/`G`, scrolling down, clicking the badge) and off
   when they move away.
2. **New rows never move the selection.** The viewport keeps scrolling
   while the selected row stays visible. Once the next row would push the
   selected row out of view, follow stops and the badge counts.
   - As built, a selection on the newest row jumps to every new row, so the
     Request and Response panes change under the reader. Reproduced in
     the pty: select #12 with `End`, send 4 requests, and the panes show
     #16 (§11 #1).
3. `Select newest history item` (badge click) selects the newest row and
   turns follow on.
4. With a sort that has no newest end (anything but `#`), new rows only
   count. Clicking the badge restores the table's own `#` order (descending
   in the Proxy history and the Logger since playtest B3) and then
   selects the newest row. Today it selects the last row of the current sort, which is
   not the newest row.

## 7. Message panes

- Read-only C3 editors: wrap on, line numbers off (a viewer, not an
  editor). Typing toasts the editor's read-only rejection.
- Titles:
  - `Request · 117 B`
  - `Response · 404 · 520 B · 30 ms`
  Sizes use `B`, `KiB` and `MiB` as in `editor.md` §7 (done). Durations
  in titles have a space before the unit (`30 ms`, `12.3 s`), as in
  Recast's response title. The Took column stays compact (`30ms`)
  because it is a table cell. As built the title reads `30ms` (§12 #1).
  What the text cannot show is said after the name (QA-PX-4, 5, 11):
  `Request · sent twice` (HEXE repeated it by itself), `Response ·
  incomplete` (a failed row keeps what had arrived; a response too large to
  hold went to the client whole, the row keeps its start), `Response · expired
  certificate` (accepted because verification is off; also self-signed,
  for another name, from an unknown issuer, …).
- States, in pane copy:

| Situation | Headline | Teaching |
|---|---|---|
| nothing selected (Request) | `No request selected` | `Select one in HTTP history` / `{recast.send_to} Recast · {ritual.send_to} Ritual` |
| nothing selected (Response) | `No response selected` | `Select one in HTTP history` |
| loading | `Loading #12…` | none |
| load failed | `Cannot show #12` | the error, cleaned |
| no response recorded | outcome line (`Request failed: …`, `Response dropped`, `No response`) | `Only the request was recorded` |

- Send to Recast, Send to Ritual, Copy URL and Copy as curl work from
  all three panes and use the **full** recorded bytes, even when the view
  is truncated. `Alt+I` from the Request pane turns the editor selection
  into a payload position.

## 8. Truncated view and editor status (decision 8)

**Decision: the editor status moves into the pane's bottom border now.**
B7 is the first bordered host to ship, and the in-pane row is already
wrong in the field:
- at 80×24 the detection segment, including `read-only`, is dropped;
- at 72×24 the row takes one of the 3 content rows, which breaks the
  ≥ 6-rows rule.

So the hosts set `show_status = false` and draw `EditorStatus` in the
bottom border (`editor.md` §6 host rule, request C3 #8, pulled forward
from D1 for Proxy):
- left: the position (`Ln 1, Col 1 · 0/117 B`, short form `1:1 · 0/117 B`);
- middle: the caveat, in `warn`;
- right: the detection, including `read-only`;
- the narrowing order is the one in `editor.md` §6;
- 1 cell of border stays at each corner.

Build it as a shared helper so D1 and B3 reuse it.

**Truncated view.** Messages over 256 KiB are shown cut to the first
256 KiB.
- The note leaves the title. It becomes the caveat in the border (done).
  **Copy (changed at sign-off):** `First 256 KiB of 1.2 MiB` (`warn`).
  It narrows to `256 KiB of 1.2 MiB`, and only then is it cut. As built,
  `Showing first 256 KiB of 5 MiB` is cut to `Showing first 256 KiB …`
  in a 58-cell pane (120 columns), which drops the one number the
  caveat exists to give (§12 #2). The title still has the true size, so
  this is polish, not a blocker.
- It outranks the editor's own caveat, because there is only one caveat
  slot.
- The title keeps the true size (`Response · 200 · 1.2 MiB · 31ms`).
- Actions still use all bytes (§7).
- When a "load full message" action exists, the caveat gains its key.

**WebSocket handshakes (B5, `websockets.md` §6.7, fold).** When the proxy
removed a handshake's `permessage-deflate` offer (WebSocket interception
armed, in scope), the Request pane caveat reads `permessage-deflate offer
removed (WebSocket intercept)` (`warn`). It ranks below the truncation
caveat, so the one slot shows the cut first. The recorded request is what
was sent, so without the caveat the change is invisible.

## 9. Mouse and keyboard parity

| Capability | Keyboard | Mouse |
|---|---|---|
| select row | `↑↓ j k PgUp PgDn Home End g G` | click |
| open request | `Enter` | double-click |
| scroll | (selection moves) | wheel over the pane |
| sort | `s`, `S`, palette | header click (again reverses) |
| filter text | `/` | click the bar |
| quick filters | palette (`Toggle history filter: …`), `x` clears | chip click |
| highlight, comment, delete | `h`/`H`, `c`, `Del` | E3 context menu |
| show or hide columns | palette | E3 header menu |
| jump to newest | `Home`/`g` (default sort, newest first; `End`/`G` under `#` ascending), palette | badge click |
| send to Recast or Ritual | `^R`, `M-I` | E3 context menu |

## 10. Status-bar hints (decision 9)

These rows replace the Proxy rows of `shell.md` §4:

| Tool › pane | Hints, highest priority first |
|---|---|
| Proxy › HTTP history | `/ filter` · `^R Recast` · `^T intercept` · `h highlight` · `c comment` |
| Proxy › HTTP history, filter field open | `Esc cancel` (§4) |
| Proxy › Request, Response | `^R Recast` · `M-I Ritual` · `^T intercept` (D1/C3 #8 adds `M-Up expand` while a selection exists) |

Room, as built: at 80 columns `/ filter · ^R Recast` fit; at 120 the
`· 20 in history` count in the middle segment pushes `^T intercept` out;
at 200 all five show. `shell.md` §4 rule 5 (amended at sign-off, folded
into A6) gets `^T intercept` back at 80 and 120.

## 11. Review result (first review, `7c23070`)

**UX CHANGES REQUESTED [B7]** (all fix-now requests done; see §12)

Fix in B7 now:
1. **Follow never moves the selection** (§6 rules 1–4), including the
   badge on a non-`#` sort. Add a regression test: select the newest row,
   add rows, and assert that the selected id and the loaded record are
   unchanged.
2. First `↑`/`k` with nothing selected selects the last visible row, and
   `↓`/`j` the first visible row (§3.2).
3. The `[history]` context and bindings of §3.3:
   - add `history.highlight_prev`;
   - add `g`/`G` to `[list]`;
   - add the new chain to `KNOWN_CHAINS`;
   - update the keymap comments and `docs/KEYBINDINGS.md`;
   - rename the palette titles to `Highlight history item (next/previous
     colour)` and `… column: Time (UTC)`.
4. The filter field:
   - Esc restores;
   - Enter and blur keep;
   - field hints `Enter apply · Esc cancel`;
   - muted placeholder `url, host or header text` in an empty filter
     field (§4).
5. Chips:
   - rename `static` to `hide:static`;
   - put a 2-space gap after the status group;
   - add a `clear` chip, shown while any filter is active and never
     dropped (§4).
6. No-match copy per §4. Empty-history third line:
   `{proxy.intercept_toggle} toggles intercept` (drop `/ filter`: there is
   nothing to filter yet).
7. A selected row that the filter hides clears the panes. Restore the
   selection by id when it matches again (§3.2).
8. The sort arrow never truncates a header (`Statu…`, `Metho…` today)
   (§3.1).
9. Message titles use B, KiB and MiB. `244K B` is a bug (§7).
10. The editor status goes into the message panes' bottom border through a
    shared helper. The truncation caveat goes there too and leaves the
    title (§8).
11. The selected row's comment goes in the history pane's bottom border
    when the Comment column is hidden (§5).
12. Rename the Time header to `UTC` (§3.1).
13. Host truncation keeps `:port` (§3.1).
14. Snapshots:
    - 72×24 (stacked) and 60×16;
    - the header sorted by Status, descending;
    - a closed active filter with the `clear` chip;
    - the no-match state;
    - a truncated message caveat;
    - the comment in the border;
    - the badge with a selection kept while following.

Fold into later items:
15. **D1**: draggable splitters for Proxy (both) with grip glyphs and
    session ratios. Decide on tabbed Request/Response below 80 columns
    (§2).
16. **E3**: a row context menu (Send to Recast or Ritual, Copy URL,
    Copy as curl, Highlight ▸ the 9 colours and none, Comment, Delete) and
    a header menu (show or hide columns, sort) (§9). *Done at `3a7a646`
    (snapshot `history_row_menu_120x40`). `Delete…` opens the same
    confirmation as `Del`.*
17. **A6**: the `highlight.*` tokens of `theme.md` §3.4. Remove the colour
    literals from `Theme::highlight`.
18. **J1**: a help group "Proxy history" with the `[history]` keys and the
    mouse-only paths (header click, chip click, badge click).
19. **B7+ follow-up**: multi-row selection (`Shift+↑/↓`, `Shift`+click,
    which is best-effort per `interaction.md` §6), so that delete,
    highlight and comment act on N rows. Dialog copy: `Delete 3 history
    items?`.
20. **B7+ follow-up**:
    - `[ui] clock = "utc" | "local"`;
    - a date prefix when the history spans days;
    - an `err` chip for rows without a status;
    - status codes outside 100–599 styled as `http.status_4xx`
      (`theme.md` §3.2).

## 12. Sign-off review (`3cf3dc4`)

Evidence: the 18 `history_*` snapshots (80×24, 72×24, 60×16, 100×30
styled, 120×40, 200×60), `proxy_*` in `ui/snapshots`, the code, and the
debug build in a pty at 80×24 and 200×60 with curl traffic through the
proxy to a local origin (first `↑` selects the newest row, `Ctrl+F` in
history, filter typing and `Esc`, the delete dialog, `Ctrl+R`).

Requests 1–14 of §11: all done.
- 1 Follow keeps the selection; regression tests
  `follow_never_moves_the_selection_and_stops_before_hiding_it` and
  `a_burst_newest_first_keeps_the_selected_row`; badge snapshot
  `history_badge_kept_selection_80x24`.
- 2 First `↑` selects the newest row (verified in the pty).
- 3 `[history]` context, `H`, `g`/`G`, UTC titles.
- 4 Esc restores or discards, Enter and blur keep, placeholder.
- 5–6 `hide:static`, the 2-cell gap, `clear`, no-match copy.
- 7 A hidden selection empties the panes.
- 8–13 Arrow, `KiB`/`MiB`, border status through `tools/border.rs`,
  comment in the border, `UTC`, `127.0.0…:54803` (seen live).
- 14 Every requested snapshot exists.

Implementer deviations, decided:
- Only the sorted column reserves the arrow cell: **accepted** (§3.1).
- The delete dialog's key line names the trigger chord (`Del or Y
  deletes · Esc keeps it`) even when it was opened from the palette:
  **accepted**. The dialog arms the chord whatever opened it, so the line
  is true and it teaches the binding. `shell.md` §8 is amended.
- The truncation caveat is cut at 120 columns: **new copy, folded** (§8,
  #2 below).
- Field hints show only `Esc cancel`: **accepted** (§4).

**UX SIGN-OFF [B7]**

Fold into later items (in addition to §11 #15–#20, which stay open):
1. **B7+ follow-up** (with §11 #20): durations in message titles read
   `30 ms` (space before the unit). Took column unchanged (§7).
2. **B7+ (load full message)**: caveat copy `First 256 KiB of 5 MiB`,
   narrowing to `256 KiB of 5 MiB` before any cut (§8).
3. **A6**: `shell.md` §4 rule 5 as amended. The left segment shrinks to
   the tool name, and the wide-only `N in history` count gives way,
   before *any* tool hint is dropped. Snapshot: history at 80×24 shows
   `/ filter · ^R Recast · ^T intercept`.
4. **E1**: wrapped text in message panes keeps 1 cell of right padding.
   The truncated snapshot (`history_truncated_120x40`) wraps body text
   into the last cell before the border.
5. **New follow-up "PaneSet splitters"** (was §11 #15 → D1): still open. Neither Proxy nor
   Recast has draggable splitters yet. That is a mouse-parity gap for
   the whole layout grid, not for B7 alone. Track it as its own
   follow-up ("PaneSet splitters"), not under D1, which closes with this
   review. A keyboard path (palette actions, key decided then) lands
   with it.

## 13. The hide list (playtest B8, user decision 2026-12-12)

Proxy history (Traffic › `proxy`)
opens with a default filter that hides responses that are rarely worth
reading: **images (SVG included), audio and video, CSS, fonts and source
maps. Scripts stay visible**, and so do HTML, JSON and every request that
has no response yet. The Logger (Traffic › `all`) opens unfiltered, as
before.

**Model (decided here).** The hide list is a **new toggle beside
`static`**, not a change to it:

| Toggle | Action | Hides | Default |
|---|---|---|---|
| `assets` | `history.filter.hide_list` | the list in `[proxy] history_hide`; default `image`, `media`, `css`, `font`, `sourcemap` | **on** in Proxy history; no list (and no chip) in the Logger |
| `static` | `history.filter.hide_static` | images, fonts, CSS, **scripts**, media — unchanged | off |

Making `static` itself configurable would have changed what the existing
toggle does for the people who use it (it would stop hiding scripts), so it
stays as it is; with both on, the union is hidden.

**Classes** (`hexe_core::history::HideClass`): `image` is the stored image
kind or any `image/*` media type (so `image/svg+xml`, whose kind is XML);
`media` the media kind or `audio/*` / `video/*`; `css`; `font` the font
kind or `font/*`; `script`; `sourcemap` a request path ending in `.map`
(case-insensitive; the query string is not part of the path, so
`/app.js.map?v=3` is a map and `/find?file=x.map` is not). A class is read
from the entry row (kind, media type, URL) in the query, off the UI thread —
never from a body — and a row without a response is never hidden.

**On screen.**

- The chip, being on, outlasts the idle chips when the line is short. On
  the context line it stands after `scope` (idle chips give way in line
  order, so turned off it is the last of them to go):
  `2xx 3xx 4xx 5xx  static scope ● assets` (`●` marks a chip that
  is on). On: `key` fg, bold, reverse, as every chip.
- The count is the filter's: `19 of 20 flows`; when nothing is hidden it reads `20 flows`. The list alone brings
  no `clear` chip (its own chip turns it off; `clear` appears, as before,
  once the user narrows the list).
- **In words, from 120 columns (QA-2901).** The lens list's own context
  line is the list column (57 to 62 cells) beside the exchange and already full with the chip and
  the count, so a crumb there never fits. From a 120-column terminal the
  list's **last row** is a muted note instead: `assets hides 1: images,
  media, CSS, fonts, source maps` (the words follow `[proxy] history_hide`;
  while nothing is hidden, or a filter of the user's also narrows the
  list, it reads `assets hides images, …`; cut with `…` in a narrow list). It is there while the
  list is on, not over the empty lines (they name the classes themselves),
  not in a list shorter than ten rows, and not below 120 columns, where
  every row is needed.
- The chip is one word, so the classes are named where there is room:
  toggling toasts `Showing images, media,
  CSS, fonts, source maps` / `Hiding …`; and when every row is hidden the
  empty lines add `assets hidden: images, media, CSS, fonts, source maps`
  above `{nav.search} edit · {history.filter.clear} clear filters`.
- An empty history shows the onboarding empty state, not "hidden by the
  filter": the list alone hides nothing of nothing.

**Turning it off and on.** A click on the chip; the palette row *Toggle
history filter: hide page assets (the hide list)* (`history.filter.hide_list`,
no default chord: `keybindings.md` §3.11); `{history.filter.clear}` turns it
off with every other filter (so "clear" always shows every row) and leaves
the chip to turn it back on. `history.filter.reset` (*Reset history filters
(as the view opens)*, palette, no chord) is the other direction: the
user's own filters are cleared and the list is applied again; over the
Logger, which has no list, it is the same as clear. The toggle is for the
session. It composes
with the text filter and every other toggle. Over the Logger the palette row
answers `The hide list is for Proxy history`.

**The default is a setting.** `[proxy] history_hide` (a list of class
names; `[]` hides nothing and removes the chip), Settings › Proxy ›
**History hides** (comma-separated; an empty field writes `[]`, the default
list removes the key, an unknown class is refused inline). It applies at
once: a changed list starts applied, the same list leaves the session's
toggle alone.

**Go to a hidden row (QA-2900).** `go to id…` of a row the list hides
answers `#N is hidden by assets · palette: hide page assets` (QA-2909:
the longer wording was cut at 120 columns before it named the way out; the
`assets` chip it names is on screen for the mouse); a row a filter of the user's hides
keeps `#N is not in the current filter`, and an id that does not exist
reads `No request #N`.

**Cost (QA-2902, fixed).** The list alone keeps the unfiltered list's
exact path: a new row is tested against the list from its summary in
memory (the same rule as the query), so no count and no page is asked per
row and the counts stay exact. Only a request that was listed while it
waited and is answered with a hidden class (an image, a stylesheet) needs
the store: one debounced count per burst (250 ms), not one per response.
A filter of the user's on top takes the debounced refresh as before.

**The path of a source map** ends at whichever of `?` and `#` comes first,
in the query and in memory alike (`a.map#x?y` is a map).

Follow-up: a per-project list.

## 14. Traffic layout (playtest E3)

**What it is.** Where Traffic shows the selected exchange beside its list.
One choice for Traffic › `proxy` (this view) and Traffic › `all` (the
Logger), `[ui] traffic_layout`:

| Layout | Under 100 columns | From 100 columns |
|---|---|---|
| `auto` (default, the behaviour before E3) | the list; `{traffic.peek}` opens the peek under it | list │ exchange column |
| `side` ("side by side") | list │ exchange column | list │ exchange column |
| `bottom` ("pair at the bottom") | the list over the pair | the list over the pair |

- **The exchange column** is U5's (`shell.md` L3, L4): request above
  response, heights split evenly. Under 100 columns (`side` only) the
  columns take the two-column widths; where the 44/36 drag minimums do
  not both fit (under 81 cells) the list starts at half (39 │ 40 at 80)
  and the divider moves while each column keeps 20 cells.
- **The pair** is the exchange under the list: request │ response side by
  side, each its own pane and rule, stacked (request above response) below
  80 columns, exactly like an opened exchange. It is focusable like the
  exchange column: `Tab` reaches it, `{traffic.peek}` focuses it, `Enter`
  opens the exchange over the whole body, `Esc` goes back. With no exchange
  header above it (the context line spans the list), the request rule
  carries the selected row's comment (QA-1623) in its free run. Default
  height: the body halved, the odd row to the list (list 11 / pair 10 at
  80×24).
- **The peek** (the `auto` layout under 100 columns) is unchanged: brief or
  raw, read-only, never focused, default height as before (U4).
- **Opened exchange** (`Enter`) is the same in every layout.
- **One message at a time** (PT042-A P14): in the exchange column, the pair
  and the opened exchange alike, a request above its response that would
  have fewer than 24 rows together shows one of them, with the switch in
  its rule (`message-views.md` §4). The layout says where the exchange
  goes, the room says whether both messages fit, so `traffic_layout` needs
  no value for it. A split turned by hand (`{layout.split_toggle}`) is not
  asked: the same rule holds. With the keys in the list `{message.switch}`
  changes the message and the list keeps them, so the arrows walk the
  responses.
- Changing the layout keeps the selection. Leaving a layout whose exchange
  had focus for the `auto` peek puts focus on the list (the peek never takes
  it), and the viewers show raw again, as when an opened exchange closes.

**Choosing it.**
- Palette and keys: `traffic.layout_next` ("Traffic layout: next", auto →
  side → bottom → auto), `traffic.layout_auto`, `traffic.layout_side`,
  `traffic.layout_bottom`. **All ship unbound** (suggestions in
  `keybindings.md` §3.11). The change shows at once on both Traffic views,
  toasts `Traffic layout: pair at the bottom`, and is saved as `[ui]
  traffic_layout` (the J5 writer, force; a quiet reload follows). In a
  tutorial chapter, the Settings preview or the example project it holds
  for the session only and the toast reads `Traffic: <layout> · this session`. A failed write
  says `Traffic layout not saved · this session only` (warn).
- Mouse: Settings › Display › **Traffic layout** (`auto`/`side`/`bottom`,
  applies at once like every Display row), and the palette by click.
- Node: the `Split "Traffic layout"` node carries the four actions (tree
  schema below), so the help overlay and ST3's dispatcher see them.

**The divider (boundary 0, every layout).**

| Form | Divider | Drag axis | Default | Minimums |
|---|---|---|---|---|
| exchange column | the `│` between list and column | columns | L3 widths; half under 81 | list 44, exchange 36; under 81 cells 20 each (halved below 41) |
| pair | the pair's top rule row (request and response rules) | rows | half | list 5 rows (header + 4), pair 4 rows (rule + 3) |
| peek | the peek's rule row | rows | U4 (≤ 11 content rows) | list 5, peek 4 (rule + 3) |

- **Mouse:** drag the divider (a rule's runs of `─`/`━` fill: the title,
  meta and the view switch stay clickable, `HitMap::trim_rule_gutters`).
  The pair also has the request │ response divider (boundary 1: the `│`
  side by side, the response's rule stacked), resized like an opened
  exchange's (they share `[layout.<tool>] ratio`'s second number).
- **Keyboard:** Resize panes (`{mode.resize}`, the Mode menu), arrows move
  the active divider 2 cells (`Shift`: 8), `Tab` the next one, `0` resets
  it; or `{layout.pane_grow}` / `{layout.pane_shrink}` grow or shrink the
  focused side (the list, or the exchange/pair across boundary 0; request
  or response in an opened exchange). At a minimum the mode says `at
  minimum` (L23).
- **Persisted:** the column ratio stays `[layout.<tool>] ratio`'s third
  number (U5); the stacked share (pair and peek alike, percent of the body
  height) is the **fourth** (`0` in the third means the column default).
  Applied at startup; a reset removes it. Every percent move changes the
  height by at least one row, so tall terminals never stick.
- **At 80×24** (21 body rows): pair = list 11 rows (header + 10) and the
  pair 10 (rule + 9 content rows, request 40 │ response 39 cells); side =
  list 39 │ exchange 40. **At 160×45** (42 body rows): pair = list 21, pair
  21; side and auto = rail │ list 62 │ 79.

**Not changed:** WebSockets (`sockets`) keeps its peek-sized message pane;
the Map's card preview keeps its own peek; Recast has its own layout choice,
request │ response by default (the Recast half of E3, `recast.md` §2.1).

### 14.1 Tree schema (rule 10) [E3]

The layout's slice of Traffic's tree (`crates/hexe-tui/src/tools/
traffic_layout.rs`, built every frame by both Traffic views and placed in
the layout map; since ST5 the list and the exchange hang under it, §17). Format of `semantic-tree.md` §17; pinned by
`tree__traffic__<layout>` snapshots in `tools/proxy/snapshots/`.

```text
Window "HEXE"                                                    #root
└─ Lens(traffic) "Traffic" = "proxy" | "all"   ctx=proxy | logger  #traffic
   └─ Split "Traffic layout" = "auto · side by side" | "auto · peek" | "side by side" | "pair at the bottom"
        {traffic.layout_next, traffic.layout_auto, traffic.layout_side, traffic.layout_bottom}   #layout
      ├─ Region "Traffic list" [focusable, hidden in an opened exchange] ctx=history   #list   (ST5: was List; the table under it is the list)
      ├─ Splitter "Divider" = "48%" | "48% · default" | "not drawn" [hidden?]
      │    {mode.resize, layout.pane_grow, layout.pane_shrink}            #divider
      └─ Region "Exchange" [focusable, expanded when opened, hidden when nothing shows; ST5: focus is on its message views]
           | "Peek" [read-only] {traffic.peek}                          #exchange
```

- **Keys:** fixed slots; no domain id (rows join under `#list` when the
  list is ported, `…/traffic/layout/list/history:42`).
- **Target-controlled text:** none in this slice (labels and values are
  HEXE's).
- **Actions and exposure:** every action is `agent=never`: a layout or a
  divider move is saved to `config.toml`. Nothing here sends traffic or
  touches scope.

## 15. The filter language (playtest E9 phase 1, E2; user decision 2026-12-13)

Traffic › `proxy` and Traffic › `all` read one filter language
(`hexe_core::history::filter_lang`; proposal
`docs/design/proposals/playtest-E9-filter-language.md`). Plain words stay a
substring search over URL, host and headers, so nothing typed before E9 means
anything new; a word is a term only when the part before its first `:` names a
field.

| Field | Values | Example |
|---|---|---|
| `host` | exact (case-insensitive) or a `*` glob, a list is any of | `host:*.example.com`, `host:a.test,b.test` |
| `port` | number, range, comparison | `port:8000..8999`, `port:>1024` |
| `path` | a path prefix starting with `/` | `path:/api` |
| `method` | methods (upper-cased; `=` keeps the case) | `method:POST,PUT`, `method:=get` |
| `status` | code, class, range, comparison | `status:4xx`, `status:400..499`, `status:>=500` |
| `mime` | `html json script xml css text image binary form font media empty` | `mime:json` |
| `source` (`tool`) | a tool or an external tool's name | `source:recast,ffuf` |
| `scan` | a scan task's id | `scan:q-…` |
| `scope`, `params` | `yes` / `no` | `scope:yes`, `params:no` |
| `static` | `yes` hides images, fonts, CSS, scripts, media | `static:yes` |
| `assets` | `yes` / `no`: the hide list on or off (§13) | `assets:no` |
| `since` | a duration: `s m h d w`, summed | `since:5m`, `since:1h30m` |
| `last` | the newest N matching rows (1 to 1,000,000) | `last:500` |

- `-term` and `NOT term` leave rows out (`-status:404`, `NOT host:cdn.test`,
  `-(method:GET path:/static)`); `-word` is the text `-word`. A negated term
  keeps rows it cannot decide (`-status:404` keeps rows without a response).
- `"quoted values"` hold spaces and `:` (`\"` is a quote inside).
- Two terms are an AND, also two of one field (`status:4xx status:404`);
  `a,b` is the any-of. `( … )` groups. `OR` / `|` parse but are refused with
  `OR is not available yet` until phase 2 (as are `size:`, `time:`, `ext:`,
  `url:`, `title:`, `req*`, `resp*`, `param:`, `dedupe:`).
- `tag:idor`, `tag:"pdf generator"`, `tag:pdf*`, `tag:*` (any tag at all), `-tag:done`: rows by
  their tags (§20). A plain word also finds a tag that holds it.
- `mark:yes`, `mark:no`, `mark:red,blue`: rows with a mark, without one, or
  with one of these colours. `note:yes` / `note:no`: rows with or without a
  comment (§19).
- `since:` slides: the list is counted again every 10 s, so rows that grew too
  old leave it. `last:N` is an id bound over the rows matching everything else.

**The text is the one state (decision 3).** Each chip writes or removes its
term and lights when the text has it: `2xx`…`5xx` → `status:4xx` (two chips →
`status:4xx,5xx`), `static` → `static:yes`, `scope` → `scope:yes`, `params` →
`params:yes`, `mime:` cycle → `mime:json`, `assets` → `assets:no` (the hide
list is on by default without a term; turning it back on removes the term;
after `clear` it writes `assets:yes`). The Logger's source chips write one
`source:proxy,recast` term. Typing `status:4xx` lights the `4xx` chip. A chip
acts on what the list shows: while the typed text has an error, the chip edits
the last good text and replaces the typed one.

**E2: the last minutes and the newest rows.** `history.filter.since`
(`since:5m`) and `history.filter.last` (`last:500`) toggle their terms. They
are rows of the Space menu's Find group (`last 5 minutes`, `newest 500`;
disabled `in Traffic` elsewhere), palette rows, and chips on the context line
while set (`since:5m`, `last:500`; a click removes the term). No chord
(keybindings.md §3.11).

**The note row.** While the typed text cannot be used, the list's first row
says why and the list keeps the last good result:

```
 ✗ 4x9  status: expected 404, 4xx, 400..499 or >=500
```

The mark is `danger` bold (the marked text underlined), the message
`text_muted`; a click on the row opens the filter field. While the field is
open and the word at the caret starts a field name, the row offers the
completions (`Tab completes status:  static:`, key from the live keymap for
`focus.next`); `Tab` (the field's own, like the save prompt's) or
`history.filter.complete` (palette, unbound) completes the first, a click
completes the one clicked (`history.filter.complete_with`, not bindable). A
near-miss field (`stat:4xx`) works as text and the row says
`stat: is not a field and is searched as text · did you mean status:?`.

### 15.1 Tree schema (rule 10) [E9]

The Traffic surface is not yet built from the tree (ST5); these are the nodes
its builder adds for the filter line. Keys after `#`, actions in `{}`; `«…»`
is target-written text.

```text
Place(traffic) "Traffic"                                   ctx=history
├─ SearchBox "Filter" = text [invalid?, focused?] {nav.search, history.filter.complete, history.filter.clear}   #filter
│    state invalid carries the error's byte span and message (description)
├─ Status "Filter note" = "✗ 4x9 · status: expected …" | «stat: is not a field …»   #filter-note
│  └─ MenuItem "status:" {history.filter.complete_with}      #complete:status   (one per completion)
├─ ToolBar "Quick filters"                                  #chips
│  ├─ ToggleButton "4xx" [checked?] {history.filter.4xx}    #chip:4xx   (2xx 3xx 5xx alike)
│  ├─ ToggleButton "static" | "scope" | "assets" | "params" | "mime:json" [checked?] {history.filter.*}
│  ├─ ToggleButton "since:5m" [checked] {history.filter.since}   #chip:since   (while set)
│  └─ ToggleButton "last:500" [checked] {history.filter.last}    #chip:last    (while set)
└─ List "Requests" …                                        (unchanged; host and title «…»)
```

The filter text is the user's (`Origin::User`); a filter written by a pivot
carries host and path text from traffic and is escaped as target text. None of
these actions sends traffic or changes scope.

## 16. A request a proxy rule changed (MR phase 1, user request 2026-12-15)

Spec of the rules: `settings.md` §19; file format: `CONFIG.md` › Match and
replace. History keeps the request **as sent** as the row's request and the
bytes the client sent beside it (core `HistoryRecord::request_original`, a
`rewrites` side table, no schema version bump).

```text
 ⇄ 11 POST /api/v1/cart                200 …     ← list: `⇄` (warn) in the mark column
━ ▸ Request · as sent · 270 B ━━━━━━━━━━━━━━ brief  raw  hex ━
⇄ rewritten by swap-coupon · [ show original ]   ← warn; narrow: `⇄ swap-coupon [ show original ]`
  1 POST /api/v1/cart HTTP/1.1
```

- `[ show original ]` (click) or `traffic.show_original` (palette, unbound)
  swaps the request pane to the client's bytes: `Request · as the client
  sent it · <size>`, `[ show sent ]`. The size in the title is the shown
  bytes'. On a row no rule changed: toast `No rule changed this request`.
- The highlight and comment marks win the mark column; `⇄` shows when
  neither is set.
- A held request (Intercept) already shows the rewrite; its title adds
  `· rule <id> applied` / `· rules a, b applied`.
- `proxy.rule.test` tests a rule on the selected row's **original** bytes.

### 16.1 Tree schema (rule 10) [MR]

Traffic's message panes keep their own drawing until Traffic is ported;
when they are, the rewrite line is:

```text
Region "Exchange"                                          #exchange
└─ Status "rewritten by <ids>" [warn]                      #exchange/rewritten
     {traffic.show_original "Show original" | "Show sent"}  agent=never
```

- **Target-controlled text:** none (rule ids are the user's, escaped).
- **Actions and exposure:** `traffic.show_original` is a view switch; it is
  `agent=never` only because the rule surface is (a rule changes what is
  sent); it sends nothing.


## 17. Tree schema [ST5, built]

Traffic › proxy and Traffic › all on the semantic tree (`docs/arch/semantic-tree.md`
§16 WP-T5, D13; builder `crates/hexe-tui/src/tools/traffic_view.rs` over the
layout's slice in `traffic_layout.rs` (§14.1), pinned by
`tree__traffic__proxy_list` in `tools/proxy/snapshots/` and the
`tree__traffic__<scenario>.txt` captures). The tree drives the drawing (the list
through the `Table` role, the messages through the rule and message roles), the
dispatcher's chain, help and palette by node. Keys after `#`, actions in `{}`,
`«…»` is target-written text (`Origin::Target`). Held (the intercept view) and
the sockets view have their own schemas (`intercept.md` and `websockets.md`
"Tree schema", ST5 lane C).

```text
Window "HEXE"                                                    #root
└─ Lens(traffic) "Traffic" = "proxy" | "all"   ctx=proxy | logger  #traffic
   └─ Split "Traffic layout" = …  {traffic.layout_*}                #layout   (§14.1)
      ├─ Region "Traffic list" [focusable, hidden in an opened exchange] ctx=history   #list
      │  └─ Table "History" | "Log" count={matched, offset} [focusable, focused while no row is] ctx=list   #table
      │     ├─ Row "Columns"                                         #header
      │     │  └─ ColumnHeader "#" | "Tool" | "Method" | "Host" | "Path" | "Status" | "Size" | "Size bar"
      │     │       | "Type" | "Took" | "Title" | "TLS" | "UTC" | "Comment"
      │     │       = "ascending" | "descending" (the sorted one) [hidden when the width sheds it]
      │     │       {history.sort.<column> (agent=read)}           #id | #tool | #method | #host | #path | …
      │     ├─ Row "#42" — «comment» [selected?, focused while the list has the keys]   #history:42
      │     │  └─ Cell "<heading>" = «GET» | «/login?next=/» | «app.example.test» | "302" | "481" | "12/32" …   #<column>
      │     ├─ Row "loading"                                         #ordinal:<row>   (a row not loaded yet)
      │     └─ TextInput "Filter" [focused] ctx=text_input  #field   (while typed)
      ├─ Splitter "Divider" …                                        #divider  (§14.1)
      └─ Region "Exchange" | "Peek" …                                #exchange (§14.1)
         ├─ RequestView "Request" = «GET /login HTTP/1.1 · 312 B» [focusable, read-only, focused?] ctx=editor   #request
         │  ├─ TabList "View" → Tab "brief" | "raw" | "hex" [selected] {view.* | intercept.pane_view.* (agent=read)}   #view
         │  ├─ Status "Rewritten by" = "rule-1" → Button "show original" | "show sent" {rules.show_original}   #rewrite   (MR)
         │  └─ Button "Derived" = "derived · …" [expanded while its line shows] {history.derived (agent=read)}   #derived  (QA-2748, §19)
         ├─ ResponseView "Response" = «HTTP/1.1 200 OK · 1.2 KiB» [focusable, read-only, focused?] ctx=editor   #response
         │  └─ TabList "View" → Tab "raw" | "decoded" | "hex" | "render" {… (agent=read; render never)}   #view
         ├─ Toolbar "Actions" → Button "Send to Recast" | "Send to Ritual" | the next mark | the comment   (agent=never)   #actions  (§19)
         └─ (in the peek) Document "Request" | "Response" = «summary» [read-only]   #request | #response
```

- **Keys:** a row is its history id (`…/traffic/layout/list/table/history:42`),
  wherever it scrolls; a column is a fixed slot. Only a row not loaded yet uses
  `Ordinal` (it has no id until its page arrives).
- **Virtualised:** the table holds the rows drawn (the dispatcher's tree: the
  table's page) and the `Count` of the whole filtered set; scrolling changes the
  window, never the ids.
- **Layout, not meaning:** a column the width sheds stays in the tree, `HIDDEN`;
  a folded column (one value across the set) is not a column, it is a crumb on
  the context line.
- **Chain:** the focus path's contexts are exactly the old pane chain
  (`text_input` › `list` › `history` › `proxy`|`logger`, `editor` › `proxy`|`logger`),
  pinned in `tools/proxy/tree_tests.rs` and the Logger's tests.
- **Target-controlled text:** cells of method, host, path, title and comment, the
  row's comment, the message summaries (`Origin::Target`, cleaned).
- **Actions and exposure:** sorting and the view switches are `agent=read` (how a
  view shows what it holds); the Render view runs a renderer and is `never`; the
  layout and divider stay `never` (§14.1). Nothing here sends, forwards or drops.

## 19. The page on the left bar and the exchange's words [TRAFFIC-A]

Layout A of the design round (`docs/design/traffic-layouts.md`, picked by the
user 2026-12-22). It replaces, where they differ, the chips of §4 from 100
columns, the size bar and `Time` heading of §3, the hide list's note row of
§13 and the `derived` row of the request pane.

**The page.** From 100 columns, while the left bar is shown, Traffic › proxy and
Traffic › all put their filters on it; `← Places` brings the places back until
`traffic.page`, the `filters` word on the context line (it never gives way,
also beside a long filter), or Traffic is shown
again. It is 24 cells wide from 150 columns, 22 under that.

```text
 ← Places     Traffic
  proxy  all  sockets

 Hosts              4      ← all of them; the biggest 8 (at least 3) are listed
▸all
 shop.localhost   112
 api.localhost     61
 22 more…                  ← every host in a menu, and `Type host:…`

 Status
 [ ] 2xx          132
 [x] 5xx            1

 From                      ← Traffic › all: the tools
 [ ] recast

 Marks
 [ ] ● marked       3
 [ ] with a note    2

 Hide                      ← what the switch leaves out, while it is on
 [x] assets        14
 [ ] static
 [ ] out of scope
```

- **The text is the one state** (§15): a row writes or removes its term. A host
  replaces the picked host; picking it again shows all; `-host:` terms stay.
- **Counts.** Every group is counted without its own terms, so a number says what
  picking that row shows (`HistoryFacets::counts`). They come with the list's
  facet pass, off the UI thread and cancelled by the next filter; until they land
  a row has no number; nor has any row while `last:` is set, whose window moves
  with every choice. Hosts stay listed without theirs. A stored mark or note reads
  them again. `marked` and `with a note` each keep the other's term. A pass that stopped at its cap writes `n+`. A row that
  would show nothing is muted; it still works.
- **Project.** While a page stands on the left bar, which names the project
  otherwise, the status line names it (every view with a page, so the Map too).
- **Room.** The hosts give way first (8 down to 3), then the blank lines, then the
  page scrolls (the wheel anywhere on it, or the keys walking off its edge).
- **Traffic › sockets** has the head alone; its chips stay on its line. Held has
  no page.
- **Keys.** `Tab` goes page → list → messages; `shell.rail_focus` and
  `traffic.page` go to the page. There the arrows walk the rows, page up/down the
  groups, `nav.confirm` picks, `nav.cancel` goes back to the list; the list's own
  keys (`nav.search`, `history.filter.clear`, …) work in it.

**The context line** has, beside the page, the filter, the chips the page has no
row for (`params`, `mime:`, `since:`, `last:`, while set), `clear`, the badges and
the count. Under 100 columns it has all chips, with their counts where there are
rows (`4xx 38`), and `4 hosts ▾`, which opens the menu of hosts. When the line is short
the chips' counts go first, then the idle chips; the hosts stay, for their menu
has no other control there.

**The layout.** `auto` puts the pair under the list from 100 to 149 columns while
the page shows (three columns would starve the list); after `← Places` it is the
exchange column again. From 150 columns nothing changes. The Host column is left
out of a list under 80 cells beside the page unless it was unfolded by hand
(it stays in the tree, hidden).

**The list.** `# Method Path Status Size Type Took`. The size bar is off by
default: `history.column.size_bar` and the header menu switch it on.

**The exchange's line**: `#200 · shop.localhost · 14:03:06 UTC` and, right, the
words `→ Recast ^R   → Ritual M-I   ● mark h   note… c`, each a click for what its
key does. The note word is the row's comment (its first line, §5) once it has one. Give-way: the keys,
the time, the host, the words. The peek's rule has the same words where there is
room (at 80 columns in place of the host and the time; the Map's preview has none); the pair under the list has them on the list's context line.

**Derived.** `2 derived` on the Request rule (`derived` where it is short); a click (`history.derived`) shows
the line above the request and hides it again. The bottom bars of the panes stay
(F5: size, time and find have one owner), although the design drew them away.

**Playtest P-DE (2026-12-22).**

- *Column widths (P-DE-14).* Each heading but `#` and `Path` has a `│` at
  its right edge: drag it, or use Resize panes (`{mode.resize}`; also
  `Set column widths` in the heading menu), where the column edges come after
  the pane splits (next split, move, reset). `Path` takes what is left. A set
  width gives way only when `Path` would have under 8 cells. The widths are
  kept in `[layout.proxy]` / `[layout.logger]` `columns` (`host 40, title
  30`). The edge is the `Table` role's (`Look::edges`), so another table gets
  it by naming its columns. A set Host width also keeps Host on the list
  beside the page under 80 cells.
- *Time (P-DE-15).* `UTC` (`HH:MM:SS`, when the request was sent) is on by
  default after `Took`, the first column to go when room is short, and left out
  of a list under 90 cells, so `Path` keeps its room at 80 columns.
- *Filter chips (P-DE-16).* Traffic's line (`ContextLine::steady`) keeps two
  cells for the mark while a chip is off, draws `clear` before the chips and keeps room for the
  count to grow, so switching one on moves none of them. When the line is too
  short, the room for the marks goes after the chips' counts and before any chip.
- *Brief (P-DE-5, P-DE-6).* `Host` is no longer on the default fold list. The
  peek is one row taller for it (11), so a short body still shows at 80×24.
  A further row of a wrapped line starts with a muted `↪ ` (`> ` in plain
  glyphs; none under 12 cells).

### 19.1 Tree schema (rule 10)

```text
Bar(left) "Rail"  ctx=proxy | logger                                          #rail
├─ Group "Traffic"                                                             #traffic-head
│  ├─ Button "Places" {traffic.places (agent=read)}                            #places
│  └─ TabList "Traffic views" → Tab "proxy" | "all" | "sockets" [selected]     #views
└─ Region "Traffic filters"  ctx=history                                       #traffic-filters
   └─ Group "Filters"  ctx=list  {traffic.page_scroll_down / _up}                         #groups
      ├─ List "Hosts" = "4"                                                    #hosts
      │  ├─ ListItem "all" [selected?] {history.all_hosts}                     #all
      │  ├─ ListItem «shop.localhost» = "112" [selected?] {history.host}       #host-<key of the name>
      │  └─ Button "22 more…" {history.host_menu}                              #more
      ├─ Group "Status" → CheckBox "2xx" = "on" | "off", "132 rows" {history.filter.2xx}   #status/2xx …
      ├─ Group "From" → CheckBox "recast" {logger.source.*}   (Traffic › all)  #from/recast …
      ├─ Group "Marks" → CheckBox "marked" | "with a note" {history.filter.*}  #marks/marked | noted
      └─ Group "Hide" → CheckBox "assets" | "static" | "out of scope" {history.filter.*}   #hide/…
```

- **Target-controlled text:** the hosts' names (`Origin::Target`, cleaned, cut to
  64 cells). A host row carries a hash of its name, never a position, so a click
  on a row that moved picks what was drawn.
- **Exposure:** the page is `agent=read`: it changes which rows the list shows.
  It sends nothing, stores nothing and leaves the scope alone (`out of scope`
  only hides rows). The words of the exchange are `never`.

## 20. Tags on a request [TAGS]

User idea (2026-12-30): name an exchange in free words (`pdf generator`), go on
with something else, find it again by its tag. The speed is the feature: open,
type, `Enter`, back where you were.

**Tagging.** `tag.edit` works on what is selected, in every view: the row in
Traffic (all marked rows in Mark rows), the opened exchange, the attempt shown in
Recast, a card on the Map. Ways in: the word `tag…` on the exchange's line, the
row's right-click menu, the Space menu, the palette, and `#` in lists
(`keybindings.md` §3.11). In a message or a Recast request `#` is text; the other
ways work there without leaving it. *Add a tag…* and *Remove a tag…*, the Map's
actions, do the same on a request: there is one kind of tag.

```text
┏ Tags · #214 GET /reports/export ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃   idor                                                       ┃
┃ ──────────────────────────────────────────────────────────── ┃
┃ Add: pd                                                      ┃
┃    ▸ pdf generator                                           ┃
┃      pdf upload                                              ┃
┃ free text · a comma between two · 1 of 32 tags               ┃
┃                                                     [ Done ] ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- `Enter` adds what is typed (or the picked name) and closes; a toast says
  `Tagged #pdf generator`. A comma adds several. A refusal keeps the dialog and
  the text, with the reason. Removing a tag keeps the dialog open.
- **Suggestions** are the project's names, most recently used first, five at most:
  a name that starts so, then a word in it that does, then one that holds it. `↓`
  `↑` pick, `Tab` completes, a click adds. They belong to the dialog's field
  (`tags::Suggest`), so the Map's tags have them too.
- Several rows: the list shows every tag any of them has; one that only some have
  reads `idor · 2 of 3`, and adding it gives it to the rest.
- **A tag** is 1 to 64 characters of free text on one line, kept in lower case,
  spaces folded, a leading `#` dropped. Refused: a comma, control characters,
  invisible and direction-changing ones. 32 tags on a request, 4,096 names in a
  project. The Map's tags have the same rules (`hexe_core::tag`).

**Shown.** On the row at the right end of the path's cell, muted, `#idor +1` (20
cells at most), in cells the path leaves free; a query is cut for it, the path
before the `?` never is, nor method or status. A row
without a highlight or a note has `#` as its mark, so a tag shows also where the
path fills its cell. On the exchange's line the word `tag…` reads
`#pdf generator +1`; where the line is short the host gives way to it (the
request below says it).

**Seen.** A new tag is stamped on where it stands and its entry on the left
pulses; the rows a picked tag finds glow once; the window opens and closes as the
Go menu does (`theme.md` §11).

**Found again.** (1) The `Tags` group on the left bar, under Hosts, once something
is tagged: the five most used with their counts; a click shows only its requests,
again shows all; `edit tags…` or `n more…` opens every tag. (2) `tag:` in the
filter. (3) Find (`find.open`), which in Traffic is the filter: a plain word
finds a tag that holds it.

**One tag everywhere.** `tag.list` is a menu of every tag with its requests and Map
entities; each opens to `Show in Traffic`, `Rename…`, `Delete…`. `tag.rename` and
`tag.delete` take the tag the list is filtered by, else open that menu. Renaming
to a name that exists makes the two one, and the dialog says so before. Deleting
asks, with Cancel the default. Both reach every request, the Map and the open
Recast tabs.

**Kept.** Tags are the user's text, stored with the project; they never touch a
message. Deleting a row deletes its tags, and the question names them; the name
stays a suggestion. Nothing trims history by itself today; anything that will
must spare tagged rows. A Recast tab opened from a tagged request keeps its tags
and gives them to every cast, so a lead and what was tried on it stand together.
Ritual does not: its hundreds of rows would bury the lead. Nor does Replay as:
each identity's request is tagged on its own, in the view or in Traffic. HEXE's browser and
other callers use `EngineHandle::add_tags` and `known_tags` (at most 256 names).

**Speed** (release build, 100,000 rows, half of them tagged, 2026-12-30): a page
with its count takes under 1 ms for a rare tag and 38 to 50 ms for one on half of
the rows; the left bar's counts take 25 to 92 ms, as without a tag. All of it runs
off the UI thread (`a_hundred_thousand_rows_filter_by_tag_fast`).

### 20.1 Tree schema (rule 10)

```text
Row "214" "… · #idor · #pdf generator"                                         (Traffic's table, §17)
Toolbar "Actions" → Button "Tag…" {tag.edit (agent=never)}                     #actions/tag…
List "Tags"                                                                    #tags        (left bar, §19.1, after Hosts)
├─ ListItem «pdf generator» = "3" [selected?] {tag.pick}                       #tag-<key of the name>
└─ Button "edit tags…" | "4 more…" {tag.list}                                  #tags-all
```

- **Untrusted text:** a tag's name (a plugin or an imported project may have
  written it): escaped, cut to 64 cells, marked so.
- **Exposure:** `tag.pick` changes only which rows show. Adding, renaming and
  deleting write to the project: never an agent's.
- The dialog is an overlay with hit regions, as the Map's was (`entity-graph.md`
  P5b).

### 20.2 Tutorial checklist (tags)

- Main tutorial: none. The chapter teaches the list; the word `tag…` stands on the
  exchange's line and says what it does.
- First visit: none. Live tip: none (`untagged-host` stays the Map's).
- Practice: `Tag a request, then find it by its tag` (`tag-request`), done when
  `request found by tag` (new fixed check: Traffic is filtered by one tag and the
  selected request carries it). `tag-host` is unchanged in words; `Enter` now also
  closes its dialog.
- Last card/help: the help group `Tags and notes` lists `tag.edit`, `tag.list`,
  `tag.rename`, `tag.delete`, on the Map, in Traffic and in Recast.
- Data and test: `practice.toml`, `tutorial/check.rs`, `app_tags_tests.rs`,
  `tutorial::headless_tests`.

## Tutorial checklist
- Note window (2026-12-31): none new. The word `note…` stands on the exchange's line, `c` in the status line, and the window's own line names its keys; no step, tour or practice task used the old field. Test: `tutorial::headless_tests`
- TRAFFIC-A main tutorial: the Traffic chapter's "click 5xx" step lights the page's `5xx` row from 100 columns and the chip under that (`Anchor::Context` falls back to the page); its words no longer say where 5xx stands. `clear` stays on the context line
- TRAFFIC-A first visit, tip, practice, last card: none new. The page is labelled rows with counts and the chapter clicks one; `assets-hidden` now says "click assets to show them"
- TRAFFIC-A data and test: `chapters.toml`, `tips.toml`, `tours.toml` (`traffic-filter`); `tutorial::headless_tests`, `tutorial::mouse_tests`, `tools/proxy/page_tests.rs`
- Main tutorial:  none — the Traffic chapter's steps point at `/api/v1/export`, `/api/v1/cart`, `/api/v1/users/42` and `/search?q=hexe`, none of them hidden. Its "clear the filter" step (`filter shows all`) holds once nothing the user set narrows the list, with the hide list on or off (clicking `clear` turns the list off too; un-clicking `5xx` leaves it on; both complete the step). Chapters and steps **restore with `history.filter.reset`**, not `clear`, so a chapter never starts with the list switched off by an earlier restore: in the example project the list hides one row (`/static/site.css`) and the line reads `19 of 20 flows` unless the user turned the list off. The Look around card says "the requests" instead of a number while rows are hidden (`{n}` is filled only when the list shows every row)
- First visit:    `traffic-filter` (E9; `when = "traffic-filter"`): the first time Traffic › proxy's filter field opens, one look-only card at the context line: "Words search URL, host and headers. Terms narrow: status:4xx lights its chip; so do host:, -method:GET, since:5m, last:500. {focus.next@global} completes a field name." (Pinned to `global`: unpinned, the list context left `focus.next` without a key and the card fell back to the palette route.) No `covered_by` (no chapter teaches the language). Before E9: none — the main tutorial teaches the list, and the `assets` chip is taught by the live tip below
- Live tip:       `filter-terms` (E9, `moment = "filter-plain-text"`): the first time Traffic › proxy is filtered by words alone, the field closed · "The filter also reads terms: host:example.com status:4xx -method:GET since:5m" (short: "Try status:4xx or since:5m in the filter"). Look only, no key. The builder half of the proposal's tip (`{filter.builder}`) waits for E9 phase 3.
- Live tip:       `assets-hidden` (`moment = "assets-hidden"`): the first time Traffic › proxy shows rows hidden by the hide list alone · "assets hides images, CSS, fonts and media here · click the chip to show them" (short: "assets hides page assets · click it to show them"). Look only: it names a click on a chip that changes what is listed, nothing else; no key in the text (the toggle ships unbound). At most three showings, never after `Don't show again`, not during the tutorial
- Live tip (E3):  `peek-resize` (`moment = "peek-opened"`): the first time a Traffic peek opens · "Drag the peek's rule to resize it · layouts: {traffic.layout_next}" (short: "Drag the peek's rule to resize it"). Look only; at most three showings
- Practice:       none
- Last card/help: none new for E9 phase 1 (`filter.builder` is phase 3)
- Last card/help: traffic.layout_next — switches the Traffic layout (auto, side by side, pair at the bottom); unbound, palette and Settings › Display (E3)
- Last card/help: history.filter.hide_list — turns Proxy history's hide list off and on (never a hard-coded key; it ships unbound)
- ST5 (tree port): none new — the port changes no behaviour, so no step, tour, tip or practice task is added; the Traffic chapter's steps (rows, filter chips, the exchange) keep their anchors, now recorded by the Table role and the message rules, and the headless tutorial run (`tutorial::headless_tests`) is the proof
- Data and test:  E9: `assets/tutorial/tours.toml` (`traffic-filter`), `tips.toml` (`filter-terms`), `TourWhen::TrafficFilter`, `Moment::FilterPlainText`, `tutorial::live_tests::a_plain_text_filter_brings_the_terms_tip`, `the_filter_field_brings_its_tour`; E3: `tips.toml` (`peek-resize`), `Moment::PeekOpened`, `tutorial::live_tests::the_first_peek_brings_the_resize_tip`; `assets/tutorial/tips.toml` (`assets-hidden`), `Moment::AssetsHidden`, `chapters.toml` restores; `tutorial::live_tests::rows_hidden_by_the_list_bring_the_assets_tip`, the every-moment-has-one-tip and fits-one-line tests, and the headless tutorial run (`tutorial::headless_tests`)
- Live tip (MR):  `rule-rewrote` (`moment = "rule-rewrote"`): the first proxied request a rule changed this session · "A rule rewrote this request · the original: {traffic.show_original}". Look only; data and test: `tips.toml`, `Moment::RuleRewrote`, `tutorial::live_tests::the_first_rewritten_request_brings_the_rule_tip` (see `settings.md` §19 checklist)

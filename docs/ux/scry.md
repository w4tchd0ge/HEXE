# Scry spec (H3)

Owner: ux-engineer. Status: **built (H3), reviewed 2026-10-31; §8
requests 1 to 8 and 10 built in the H3 QA pass, 9 (draggable splitter)
deferred.** Lines marked *(review)* were decided in the review. Follows
`interaction.md` (keys, mouse, menus) and `shell.md` (panes, status bar,
empty states); this file records Scry's own layout and deviations.
Domain model: the Scry, two lists of the same items (pick item 1 in
the first, item 2 in the second), *Compare … Words / Bytes*, and a
side-by-side result with modified, deleted and added bytes coloured and
the two views scrolled together. Code: `crates/hexe-tui/src/tools/scry/`
(UI), `crates/hexe-core/src/compare/` (diff), `crates/hexe-tui/src/engine/compare.rs`
(job).

## 1. Layout

```
┏ ▸ Item 1 · #1 ━━━━━━━━━━━━━━━━━━━━━━━┓┌ Item 2 · #2 ─────────────────────────┐
┃▸ #1      66 B  GET /account?id=17 HT…┃│  #1      66 B  GET /account?id=17 HT…│
┃  #2      63 B  GET /account?id=18 HT…┃│▸ #2      63 B  GET /account?id=18 HT…│
┃                                      ┃│                                      │
┃                                      ┃│                                      │
┃                                      ┃│                                      │
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛└──────────────────────────────────────┘
  Compare: Words  Bytes    ◂  1/2  ▸    Text  Hex    Modified  Removed  Added   
┌ Item 1 diff · #1 · 66 B ─────────────┐┌ Item 2 diff · #2 · 63 B ─────────────┐
│GET /account?id=17 HTTP/1.1           ││GET /account?id=18 HTTP/1.1           │
│Host: shop.test                       ││Host: shop.test                       │
│Cookie: s=abc123                      ││Cookie: s=zz9                         │
│                                      ││                                      │
│                                      ││                                      │
│                                      ││                                      │
│                                      ││                                      │
```

- Four panes in reading order: **Item 1** and **Item 2** (lists, chain
  `global > scry > list`), **Item 1 diff** and **Item 2 diff**
  (read-only editors, chain `global > scry > editor`). Tab cycles all
  four; a click focuses the pane under the pointer and acts in the same
  press.
- The lists take about a third of the height (5 to 12 rows), the bar one
  row, the diffs the rest. Lists and diffs are always side by side, also
  below 80 columns: a diff stacked top to bottom would lose the point of
  comparing. At 60 columns each side is 30 cells wide and wraps.
- **Lists.** Both show every item, oldest first:
  `▸ #3  1.2 KiB  200 OK  Proxy #12 · response`: the picked
  marker, the item number (unique for the session, never reused), its
  size, its first line (controls, invisible and bidi characters shown as
  `·`; it is what tells items apart, so it comes first), then where it
  came from in `text_muted` while there is room. The picked row is drawn selected
  (reverse in 16 colours and no colour) in both lists, focused or not,
  because both picks matter at once; the list title repeats it
  (`Item 1 · #3`).
- **Bar** (not a pane, no focus; everything in it is also a palette
  action): `Compare: Words Bytes` (the mode on screen is drawn active),
  then the difference stepper `◂ 1/12 ▸` (or `Comparing…`,
  `Not compared`, `Identical`; `coarse` when a limit was hit), the view
  chips `Text Hex`, and the legend `Modified Removed Added` drawn in the
  difference styles. A group that does not fit whole is left out, the
  legend first.
- **Diffs.** Each side is the raw bytes of its item in a read-only
  built-in editor (soft wrap on, no line numbers, `\xNN` escapes for
  non-UTF-8, hex view on request), titled `Item 1 diff · #3 · 1.2 KiB`.

## 2. Behaviour

- **Items** come from *Send to Scry* (never switches tools, never
  compares; toast `Sent to Scry #4 · Alt+8 goes there`, the key
  being the live `tab.select.8` binding; without one, the default since
  2026-11-08, the toast is `Sent to Scry #4`):
  - any message editor: the selection, else the whole message (label
    `<Tool> › <pane>`, plus `· selection`);
  - Proxy HTTP history and Ritual results rows: the row's request
    (*Send to Scry (request)*) or response (*… (response)*), once
    the row's record has loaded (`loading`, `no response` otherwise; a
    menu opened while the record loads updates in place when it lands);
  - a paste into an item list (`Added #5`, label `Pasted`);
  - a Scry list row itself (a copy, `Copy of #3`).
- Sending an item picks the **two newest** (item 1 the older), so two
  sends and `Alt+W` compare them. At most 50 items are kept; the oldest
  goes first. If it was one of the compared items, the comparison is
  cleared and the send says so (`Sent to Scry #51 · comparison
  cleared`). Items sent while Scry is off screen show from the top
  of the lists.
- **Compare** (`Alt+W` words, `Alt+B` bytes, `Enter` or a double click
  on a row for words) diffs the two picks. Words are runs of letters,
  digits, `_` and non-ASCII bytes, or single punctuation bytes;
  whitespace is compared between them, so a changed word is marked whole
  and a whitespace-only change still shows. Bytes are compared one by
  one. Comparing the same item twice is allowed (identical).
- The result opens on the **first difference**: it is selected in both
  editors and each is scrolled to it. *Next / Previous difference*
  (`Alt+→` / `Alt+←`, the `◂` `▸` buttons) step through them and re-align
  both sides; at either end a toast says `Last difference` /
  `First difference` (no wrap). A removed or added difference has bytes
  on one side only; the other side gets the caret at the gap.
- **Synced scrolling.** The wheel over either diff, `Ctrl+↑/↓` and
  `PgUp/PgDn` in a diff scroll both sides by the same rows. Caret keys
  (arrows, `Shift+arrows` to select) move only the focused side, so text
  can still be selected and copied (`Ctrl+C`), sent on (*Send to Transmuter*,
  *Send to Scry*), or expanded (`Alt+↑`). *Line wrap* and *Line
  numbers* apply to both sides.
- *Swap item 1 and item 2* swaps the picks and, with a comparison on
  screen, compares again the same way. *Remove item* removes the focused
  list's pick (the next row is picked instead), or with a diff focused
  the item that side shows; removing a compared item clears the
  comparison (`Removed #3 · comparison cleared`). *Clear Scry* empties
  both lists. Items are copies, so neither asks first.
- **Back to the exchange** [UA2]. An item sent from a stored exchange (a
  Traffic, Logger or Map row, a Traffic message pane, a finding's
  evidence, a canary hit, a pivot) keeps its row. Its list menu (right
  click, `Shift+F10`, `.`) is titled with the item (`#2 · Proxy #7 ·
  response`; with the entity graph on, the pivot title `Pivot · request
  #7` and the request's pivots lead it, without `→ Send to Scry`) and
  a keyboard-opened one starts on *Show in Traffic* (Traffic › all with
  that row selected and the list focused, whichever tool recorded it; a
  filter hiding it is cleared and says so; a deleted row says `#7 no
  longer exists` and leaves the filter alone), then *Send to Recast* and
  *Send to Ritual* (the exchange's request in a preloaded tab, never
  sent). A pasted item (or a copy of one) shows the three rows
  unavailable with the reason `pasted text`; an item from an editor
  outside Traffic `not from Traffic`. The same reasons are toasted when
  the action runs from the palette. *Create finding from this* and *Add
  as evidence to…* stay unavailable on an item (it holds bytes, not the
  exchange's target): `via Show in Traffic` for a stored row, which
  creates it from the row there.

## 3. Off the UI thread

Pairs with both sides up to 32 KiB are diffed on the UI thread under a
small work budget (a few milliseconds). Anything larger, or a small pair
whose diff does not finish within that budget, goes to the engine's
blocking pool; the diff panes say `Comparing…` with the item numbers,
mode and sizes, and only the latest request's answer is shown: a newer
request cancels a running diff (tokenising, interning and the search
check a flag at fixed checkpoints) and one still waiting never runs. The core
diff refuses sides over 8 MiB (or over a million words) and stops
searching after a fixed amount of work: the rest is reported as coarse
changed regions (bar `coarse`, Warn toast `n differences · some shown
coarsely`).

## 4. Empty and state text

| Pane, state | Headline | Teaching lines |
|---|---|---|
| Item 1, no items | Nothing to compare yet | Use Send to Scry on two messages / Or paste text here |
| Item 2, no items | No items yet | Both lists show every item |
| Item 1 diff, nothing compared | No comparison yet | Differences appear here |
| Item 2 diff, under two items | No comparison yet | Pick item 1 and item 2 above |
| Item 2 diff, two items or more | No comparison yet | `{scry.words} words · {scry.bytes} bytes` |
| either diff, comparing | Comparing… | `#3 and #5 · Words` / `1.2 MiB and 1.3 MiB` |
| Item 1 diff, refused | Not compared | the reason (`item 1 is 9437184 bytes; the limit is 8388608`) |
| Item 2 diff, refused | Not compared | Compare bytes, or smaller items |

Toasts: `Sent to Scry #4 · Alt+8 goes there` (Success; the hint only
with a `tab.select.8` binding, none by default);
`2 differences · Alt+→ steps through` (Success); `Items are identical`;
`Needs two items · Send to Scry adds one`;
`Pick item 1 and item 2 first`; `Not compared · see the comparison`
(Warn); `Nothing to send · select a message or a row`;
`No response here · select a row with one` (Recast: `No response yet
· send the request first`); `Cleared 14 items`. When the 50-item cap or
*Remove* drops a compared item (Info, the comparison is cleared):
`Sent to Scry #51 · comparison cleared` (replaces the `goes there`
hint), `Added #51 · comparison cleared` (paste),
`Removed #3 · comparison cleared`. All within 44 cells.

## 5. Difference styles (`theme.md`)

`Theme::diff_mark`, drawn over the text by the editor's
`OverlayKind::Change`:

| Kind | Truecolor / 256 | 16 colours | No colour |
|---|---|---|---|
| Modified (both sides) | `bg` on `warn`, underline *(review: underline added)* | `warn`, underline, bold | underline |
| Removed (item 1 only) | `bg` on `danger` | `danger`, reverse | reverse |
| Added (item 2 only) | `bg` on `ok` | `ok`, reverse | reverse |
| the current difference | + bold, underline | + bold, underline | + bold, underline |

Without colour, removed and added look alike on purpose: a one-sided
change can only be on its own side (item 1 loses bytes, item 2 gains
them). The selection over the current difference adds the usual
selection band.

*(review)* **Shape carries the meaning at every depth, colour only
reinforces it:** Modified is underlined, one-sided changes are a solid
fill, in truecolor and 256 as in 16 colours and no colour. On one side
the only pair to tell apart is Modified vs Removed (item 1) or Modified
vs Added (item 2); amber against green (`#e8b339` / `#5fb86c`) is the
classic deuteranope confusion, so hue alone is not enough. In truecolor
the selection band replaces the fill of the current difference, so its
kind is named in the bar instead: `◂ 4/6 ▸ Modified`, the word drawn in
that difference's style (§8 #3).

## 6. Status bar

| Focus | Hints |
|---|---|
| Item 1 / Item 2, two items or more | `M-W words` · `M-B bytes` |
| Item 1 / Item 2, under two items | none |
| Item 1 diff / Item 2 diff, comparison shown | `M-Right next` · `M-Left prev` · `M-T view`; with a selection `M-Up expand` first |
| a diff, nothing shown | `M-W words` · `M-B bytes` (two items or more) |

## 7. Keys, palette, menus

`[scry]`: `Alt+W` Compare words, `Alt+B` Compare bytes, `Alt+→` /
`Alt+←` Next / Previous difference (the tool's main sequence,
`interaction.md` §3), `Alt+T` Switch text and hex view. In the lists the
`[list]` keys move the pick (`↑/↓`, `j/k`, `Home/End`, `g/G`, `PgUp/PgDn`)
and `Enter` compares words. Palette and menu only: Swap item 1 and item
2, Remove Scry item, Clear Scry, Send to Scry, Send response
to Scry (no default key). Scry actions run from the
palette anywhere switch to Scry.

Menus: an item list (titled with the item): Show in Traffic, Send to
Recast, Send to Ritual · Compare words, Compare bytes, Swap item 1 and
item 2 · Remove item, Clear Scry. *Show Scry item in Traffic*
(`scry.show_in_traffic`) is palette and menu only. A diff: Next difference, Previous
difference, Show as hex/text · Copy, Select all, Send to Transmuter, Send
to Scry · Line
wrap, Line numbers. Every message editor's menu gains *Send to Scry*
after *Send to Transmuter*, except Proxy › Intercept, whose menu must fit
24 rows (`interaction.md` §8; the palette action works there); Proxy history and Ritual results row menus
gain *Send to Scry (request)* and *(response)* after the sends.

Mouse: click a row to pick it, double-click to pick and compare words,
the wheel over a list scrolls it without moving the pick; the bar's
buttons and chips act on press; the wheel over either diff scrolls both;
right click opens the pane's menu (a row is picked first).

## 8. UX review (2026-10-31, main `3c7f651`)

Checked: the seven snapshots, plus throwaway renders (not committed) at
60×16 and 80×24 of a realistic pair of responses (words, bytes, hex,
stepping, diff focused, truecolor), 14 items, and the truecolor marks.

**Checklist.** (1) What it is and what to do next: yes. Every empty
pane teaches a step, the toasts name the next key, sending auto-picks
the two newest, so two sends and `Alt+W` compare. (2) Keyboard and
mouse parity: yes (pick, compare, step, view, scroll, menus). The one
gap is that the lists/diffs split is fixed (#9). (3) Nothing is
hidden: every verb is a palette action and a menu row. (4) Consistent
with the other tabs: `Alt+←/→` is the tool's main sequence (Recast
history, Ritual/Oracle views), `Alt+T` matches Transmuter, and
there is exactly one thick focus border. `Alt+W` is also Recast's and
Ritual's close-tab alternate; that is accepted, because the Scry
meaning is harmless and Recast's close is guarded (confirm on unsent
edits, `Alt+Shift+T` reopens). (5) Sizes: see below.

**Decisions on the open questions.**

- **Intercept menu: accepted as built.** The message-editor menu
  leaves out *Send to Scry* so it fits 24 rows (`interaction.md`
  §8). The palette path exists, and Intercept is the place you are
  least likely to be comparing. Add it to the *queue-row* menu, which
  is short (#5).
- **Recast *Send response to Scry*: a gap to close (#4).** In
  Recast the action should take the tab's current response from any
  pane. "No response here · select a row with one" talks about a row
  that Recast does not have.
- **Target: a gap to close (#6).** Target rows get *Send to Scry
  (request) / (response)* like Proxy history, as a site map has.
- **No default chord for Send to Scry: kept.** There is no established default. The
  free global Alt letters are scarce and better spent on actions used
  every few seconds, and both entry points (the editor menu and the row
  menu) are one `Alt+M` away. It is rebindable through
  `scry.send_to` / `scry.send_response_to`. The palette should
  also match "diff" (#8).
- **Legend copy `Modified  Removed  Added`: kept.** It is the conventional set
  with *Removed* for the usual *Deleted*: *Delete…* is already the
  destructive verb in history rows, and *Removed* reads correctly as
  "item 2 lacks this". It is the first group dropped when width runs
  out, which is right because the colours repeat the shape coding (§5).
- **Colour-only distinction: not readable enough.** Modified vs Added
  (amber vs green) relies on hue alone in truecolor/256. Fix: underline
  Modified at every depth (#1). The current difference loses its kind
  under the selection band, so the bar names it (#3).
- **Remove / Clear without confirm: kept**. Neither has a
  default key, both are menu/palette only, and a removal says
  `Removed #3`. Clear should say how many it removed (#7).
- **80×24: good.** The bar fits whole (78 cells). A 6-difference
  response pair reads at a glance, the diffs get 12 text rows, and the
  lists show 5 rows (the pick is kept in view). Problem: two responses
  with the same status line are told apart only by size, because the
  source label is cut off (#2).
- **60×16: degrades sanely.** The legend goes first, as specified, and
  the stepper and chips stay. The lists get 3 rows and the diffs 6, and
  stepping re-aligns both sides on the same row. Hex shows 6 bytes per
  row with `›`, which is acceptable at that width. The Item 1 empty
  state loses its third line ("Or paste text here"). The toast tail is
  cut (`Alt+8 go…`), but that is the shell's budget at 60 columns, not
  Scry's.
- **200×60: good.** The lists clamp at 12 rows, the source labels show
  in full, and nothing stretches awkwardly.

**Requests.**

1. **fix now.** `Theme::diff_mark` in truecolor/256: add `UNDERLINED`
   to Modified, so shape distinguishes Modified from one-sided changes
   at every depth (§5). Re-accept the colour snapshots, and add one
   truecolor `styled_at` snapshot of the marks pair (the existing pair
   covers only 16 colours and no colour).
2. **fix now.** List rows must tell responses apart at 80 columns.
   Drop the protocol version from a status line (`HTTP/1.1 200 OK` →
   `200 OK`; requests unchanged). Size the size column to the widest
   size shown instead of a fixed 8 cells. Target row:
   `▸ #2  253 B  200 OK  Proxy #3 · response`, so the source label
   survives at 38 cells. Re-accept the list snapshots.
3. **fold.** Name the current difference's kind after the stepper:
   `◂ 4/6 ▸ Modified`, the word in that difference's `diff_mark` style.
   It stays part of the stepper group, so at 60 columns it is dropped
   together with the stepper and never alone. The reason: in truecolor
   the selection band hides the current mark's fill.
4. **fold.** Recast: implement `compare_source(Response)` as the
   tab's last response (label `Recast #n › Response`) whatever pane
   is focused. Where there is genuinely no response, the toast reads
   `No response yet · send the request first`.
5. **fold.** Proxy › Intercept queue-row menu: add *Send to Scry*
   (the current message as edited, label `Intercept · request` /
   `· response`) after the sends. The message-editor menu stays without
   it. Note this exception in `KEYBINDINGS.md` (the "Any message
   editor" row) as well.
6. **fold.** Target site map / Contents row menu: add
   `menu::scry_row_entries` after the sends, enabled once the
   row's record is loaded, as in Proxy history.
7. **fold.** *Clear Scry* toasts `Cleared 14 items` (Info). The
   empty state then shows what to do next.
8. **fold.** Palette keywords: `diff` for Compare words/bytes, Next and
   Previous difference, and the Send to Scry pair.
9. **fold.** Make the bar row draggable as a horizontal splitter between
   lists and diffs, the same as other panes' splitters (lists 3 rows to
   60% of the body; the current 35%/5–12 rows stays the default and
   what a double-click restores).
10. **fold.** Add *Send to Scry* to the diff editors' menu after
    *Send to Transmuter*. §2 already promises it, and the palette path
    works. Also fix `KEYBINDINGS.md` line 64, whose order is
    "selection, else message, else row"; the code (and this spec) does
    the row first.

Aside for the test kit (not H3): in 16-colour `styled_at` dumps a
reversed blank cell is printed without its fg (`50-51 r` where the
truecolor dump has `@ok`). With reverse on, that fg is the visible
background, so the dump hides a real colour.

## 9. Re-check (at `2d635c4`; fixes `a43cb50`, `379b9de`)

**Fix-now requests.** #1, Modified underlined at every depth: done, with
the new `scry_marks_80x24_truecolor` snapshot next to the c16 and
no-colour ones. #2, list rows: done. `200 OK` without the protocol, and
the size column fits the widest size shown (`30 B`). At 80×24 the label
reads `Proxy #3 · respon…`, so the source number that tells two
same-status responses apart survives. The tester verified both in the
real app. Folds #3 to #8 and #10 also landed in `a43cb50`. #9
(draggable bar) stays open.

**QA-90 to QA-94 (`379b9de`), checked against the spec.**
- QA-90: a row menu opened while its record loads now updates in place
  (§2). That is the right behaviour: the menu keeps its anchor, its
  highlighted row and an open submenu, so nothing jumps under the
  pointer.
- QA-91: sends made while Scry is off screen show from the top, and
  a wheel scroll survives redraws.
- QA-92: Ritual labels are 1-based, matching the table.
- QA-93: eviction or *Remove* clears the comparison and says so. *Remove*
  with a diff focused removes that side's item, which is the
  least-surprising target.
- QA-94: a newer compare cancels a running one (§3).

**Toast copy.** `Sent to Scry #51 · comparison cleared` (41 cells, 43
at `#5123`), `Added #51 · comparison cleared` and
`Removed #3 · comparison cleared` fit the 44-cell budget. They are Info,
not Success, which is right: the user lost a result. They follow the
`<what happened> · <consequence>` pattern of the other toasts. Dropping
the `Alt+8 goes there` hint on an eviction send is the right trade, and
the diff panes' empty state then teaches the next step. The copy does
not say *why* (the 50-item cap). That is accepted, because the cap is
in the spec and the reason would push the toast past 44 cells. The three
variants are now listed in §4 (this commit).

**UX SIGN-OFF [H3]**

Open fold, carried: #9 (the bar row as a draggable splitter, with the
E5 splitter hover from `interaction.md` §11 #3).

## 10. Scry: the shared diff component and overlay (SCRY1)

**One component, several places.** `crate::scry::view::DiffView` is the
comparison widget: two read-only editors with the differences as overlays
(side by side) or one unified pane, a current-difference cursor, synced
scrolling and a summary (`3 differences · 1 modified · 2 added`, `coarse
(a limit was hit)`). The Scry tab's diff panes are one (behaviour and
snapshots unchanged); *Switch side-by-side and unified diff*
(`scry.layout`, palette and the diff pane's menu) shows its comparison
unified in one pane over both diff halves. The Scry overlay holds another.

**Unified layout** (`scry::unified`). Line-oriented `-` / `+` / context rows
derived from the byte hunks: each hunk touches lines on each side, hunks
whose lines overlap or meet form one block (all its A lines as `-`, then its
B lines as `+`), changed ranges inside a line keep the change styling, 3
context lines around each block and folds between distant blocks, drawn
`⋯ N unchanged lines` (the `⋯` in the sign column, `1 unchanged line` for
one). Blocks whose gap is not byte-identical on both sides are
merged, so a context row always stands for the same bytes on both sides.
Bytes stay authoritative: rows are byte ranges drawn through the editor's
escape model (`\xNN`, `\u{…}`); a changed line break shows as `\x0d` /
`\x0a`; a last line without a line break says `(no newline at end)`. At most
20,000 rows are built (`… N more lines not shown (row limit)`); stepping to
a difference past that cap shows the note and the summary says `difference
beyond the display cap`. Long lines soft-wrap: continuation lines keep the
`-` / `+` / space sign (no line numbers), the change styling carries across
the wrap, and next / previous difference scrolls the wrapped line that holds
the change into view. A line longer than 200 screen lines is cut with `›`,
painted in the warn style when a change lies past the cut. The rows are
built only when the unified layout is first shown (never for a result only
seen side by side).

**The overlay.** An app-level modal over the current tool (not an `Overlay`
variant: it holds editors), its own keymap context `[scry_overlay]`
(chain `scry_overlay > global`); dialogs, the palette and help still open on top. A
box of about 90 % × 85 %, the whole screen below 100 columns (where it opens
unified; wide screens open side by side). Title `Scry · A: <label>  ↔  B:
<label>`; row 1 holds the clickable `Request | Response` tabs (a part one
side lacks stays, muted, and shows `No request on side B`), `Words | Bytes`,
`Side by side | Unified`, the `◂ 1/3 ▸` stepper and `→ Scry tab`; row 2 the
summary with sizes and notes (`binary — showing byte diff`: a NUL or invalid
UTF-8 in either side switches a word diff to bytes once; `decoded body` /
`raw body`, see *Decoded bodies* below); the bottom row the
live `[scry_overlay]` keys, `close` first, then next / previous difference, part,
layout, mode and to Scry tab — entries that do not fit are dropped whole from
the end, never cut mid-entry. When the row is short, whole control groups
are dropped from the lowest priority up: `→ Scry tab`, then words/bytes, then
the layout switch; the parts and the stepper stay longest. Side-by-side pane
titles cut the label first, then drop it (`A · 78 B`); the size stays.
States: `comparing…` (off the UI thread; closing the overlay cancels the
engine job), `Identical requests` / `Identical responses` centred with both
sizes and the mode,
`Too large to compare (N MiB)` (a side over the 8 MiB `MAX_INPUT`: refused
before any work), `Not compared` with the reason. Comparing uses the
Scry's `CompareJob` (inline under 32 KiB, else the engine's blocking
pool through its own lane, `EngineHandle::compare_scry`, so the overlay and
the Scry tab never cancel each other's job). The layout follows a
terminal resize (unified below 100 columns) until the user switches it; a
terminal shrunk below the 60×16 minimum closes the overlay (`Scry closed ·
the terminal is too small`) rather than let it take keys behind the "too
small" notice, and it does not open there. *Send both to Scry* says the
item numbers it got (`Sent A and B to Scry as items 3 and 4 · <key> goes
there`, the go-to key only when one is bound).

**Decoded bodies (QA-2420).** When either response declares chunking or a
`Content-Encoding`, the response part diffs the **decoded** messages (head as
sent, body through R1's bounded `decode_body`, the view Ritual's `W`/`L`
read): the summary says `decoded body` and row 1 gains `decoded | raw`.
`scry_overlay.decoded` (provisional `d`) or a click switches to the raw bytes
(`raw body`; authoritative, always reachable) and back. A side that does not
decode, names a coding HEXE cannot undo, or exceeds the caps (128 KiB raw /
2 MiB decoded, since the decode runs on the UI thread) is compared raw:
`raw body — A body does not decode`. The request part and the Scry tab
always diff raw bytes.

**Anchor flow (Recast).** `scry.anchor` (provisional `Shift+F12`) copies the
active tool's `ToolView::scry_source()` — in Recast the shown history entry's
final exchange, label `Recast <tab title> · #<entry> · <status>` — into the
app as anchor A; again on the same entry clears it. `scry.compare`
(provisional `Ctrl+F12`) opens the overlay A vs the shown response; with no
A it says `Mark a response as A first (<key>)`, with no response `Nothing to
compare with A here`, on A itself `This is A`. Closing keeps A (compare it
with several Bs); the first time in a session an overlay opened from A
closes, a toast says so: `A kept · <scry.anchor key> on A clears it`.
Badges: `A` in the response title and `· A` in the request title while the
anchored entry is shown, `·A` (accent style, apart from the title text)
after its tab title in the strip while another tab is active, `A set · <key>
compare` in the status bar (a click compares); while the anchored response is
the one shown the chip adds `· <scry.anchor key> clear` and a click clears
A. The response pane's menu has *Mark response as A* /
*Clear anchor A* and *Compare with A*. `Esc` does not clear A in Recast (it
cancels a send / clears a selection first); *Clear Scry anchor A*
(`scry.clear_anchor`) is in the palette.

**On the lens shell (merged with Recast groups, 2026-11-22).** Each Recast
attempt is one history entry, so A is keyed `recast:<tab>:<attempt>` and
works between two attempts of one tab, across the members of a group and
across unrelated tabs. Badges there: the anchored attempt carries an `A`
(accent, bold) after its status in the attempts strip (`2 404 A`); the
request and response rules read `Request · … · A` / `Response · A · …` while
it is shown; the tab holding A reads `·A` in the context line's tab switcher
and in its bench row (rail, navigation menu) while another tab is shown; a
group's position line adds `· A in <n>` when A is another member. Proxy's
HTTP history detail (Traffic) offers its loaded row too (`Traffic #<id> ·
<status>`, key `history:<id>`), so a history row can be A or B against a
Recast attempt; its rows are not badged yet (follow-up).

**Other tools.** `AppRequest::OpenScry { a, b }` opens the overlay with two
`ScryItem`s (request/response pair, label, key); any tool can offer the
anchor flow by implementing `scry_source` (default `None`).

**Marking two rows (SCRY2, Scanner).** A tool with row lists answers
`scry.compare` through `ToolView::scry_marks() -> Option<ScryMarks>` (the
marked rows A first, the selected row, and its mark action); `scry.anchor` /
`scry.compare` stay the only two Scry actions. The app decides: **two marks**
open Scry with the first-marked as A and the second as B; **one mark**
compares it (A) with the selected row (B) and toasts `Comparing marked A with
the selected row`; **no marks** compare anchor A (if one is set) with the
selected row, else toast `Mark two rows (<mark key>) to compare` (`row menu`
when the mark action has no key; `scanner.mark` and `ritual.mark` are `m`
since QC3, provisional). A third mark
is refused (`Compare takes two · unmark one`) — never guessed. Two rows that
stand for the same exchange are refused too.

In the Scanner both the Issues and the Scan-tasks tables show an `A` / `B`
mark (bold on the accent: a glyph, not colour alone): the Issues table has a
one-cell mark column before its rows, the task list (lens line) uses the
second cell of its `▸ ` marker;
`scanner.mark` (`m`, provisional since QC3; not `Space`, the Space menu
in `[scanner]`; palette and row menu) toggles the selected row and moves down, the row menu has *Mark
as A / B to compare* / *Unmark A* and *Compare marked rows* / *Compare A with
this row* for mouse users. Unmarking A promotes B. Marks are session-only,
keyed by row id (never an index), pruned when rows go (*Clear finished*), and
stay after Scry closes. While rows are marked the list's title says `· N
marked` and the status hints are `<scry.compare> compare · <scanner.mark>
mark/unmark` (marking toasts `Marked A · <mark> marks B · <compare> compares
with the selected row` / `Marked B · <compare> compares A and B`).

**Ritual results (QC3)** use the same helper: `ritual.mark` (`m` in
`[results]`, provisional) marks a result row A / B (the badge in the row's
second lead cell, after the outlier `▌`), keyed by the row's arrival number
and pruned when the results are replaced; each row is its history
transaction, labelled `Ritual #<tab> · <row> <payload>` (the baseline `·
0 baseline`; the status is appended on load); a row with nothing recorded
is refused. `ritual.compare_baseline` (`b`, provisional; row menu *Compare
with baseline*) replaces the marks with the baseline as A and the selected
row as B and opens Scry in one step (`ritual.md` §8.2).

What is compared: an **issue** row is its evidence transaction (the first
`HitRecord` transaction, else the primary highlight's — what the issue
viewer loads); a **scan** ("run") row is its first issue's evidence
transaction, and a scan with no issue is refused (`nothing recorded for this
scan to compare`; nothing is invented). Labels are unique per row: `Scan #<id>
<check name> · issue <n>` (scan rows `Scan #<id> <check name>`), with the
response status appended once loaded (`· 200`, `· no response`).

Loading: rows are history transactions (`scry::marks::ScryRow::History`, the
reusable helper Ritual result rows can use), so the overlay opens at once in
its loading state (`Loading from history…`, each side `loading…` /
`loaded`) and each side fills when its `EngineNotice::HistoryRecord` arrives
(request-id matched); the comparison starts when both are in, on the part
both sides have. A missing row (`no longer in history`), a store error or no
engine is an inline `Could not load A` / `B` state with the reason — never a
hang; `Esc` closes as always.

**Known limits.** The unified pane does not scroll sideways (it wraps);
mouse selection works in the side-by-side editors only; the overlay has no
context menu.

## 11. Tree schema [ST5, built]

Scry (the Comparer) on the semantic tree (`docs/arch/semantic-tree.md` §16 WP-T5,
D13; builder `crates/hexe-tui/src/tools/scry/tree.rs`, pinned by
`tree__scry__two-items` in `tools/scry/snapshots/` and the `tree__scry__*.txt`
captures). Ported as it is (user 2026-12-17): the screens did not change. Each
frame builds the tree with the rows each list draws and the bar groups that fit
(the rest `HIDDEN`); pane titles and list rows are drawn from the nodes and every
click region is placed as its node (a bar button's press is its node's action, a
row keeps its `Row` press, the diffs their editor gestures). Keys after `#`,
`«…»` is target-written text. No node action is offered to agents.

```text
Window "HEXE"                                                              #root
└─ Place(scry) "Scry"  ctx=scry                                             #scry
   ├─ Region "Item 1" = "Item 1 · #2"?                                      #list-1
   │  └─ List "Items" count ctx=list [focused while no item is]             #items
   │     └─ ListItem "#2" = «first line» — "312 B · Proxy #12 · response" [selected = picked, focused?]   #item-2
   ├─ Region "Item 2" …                                                     #list-2
   ├─ Toolbar "Compare"                                                     #bar
   │  ├─ Group "Compare" [hidden when it does not fit]                      #compare
   │  │  └─ Label "Compare:" · Button "Words" {scry.words} · Button "Bytes" {scry.bytes} [selected = shown mode]
   │  ├─ Group "Differences"  (once compared)                               #differences
   │  │  └─ Button "◂" {scry.prev_diff} · Label "1/2" · Button "▸" {scry.next_diff} · Label "<kind>" · Label "coarse"
   │  │     | Label "Identical" | "Comparing…" | "Not compared"
   │  ├─ Group "View" → Label "Text" [selected] · Button "Hex" {scry.view_cycle} (the inactive one is the button)
   │  └─ Group "Legend" → Label "modified" · "removed" · "added"
   ├─ Region "Item 1 diff" = "Item 1 diff · #1 · 64 B"?                     #diff-1
   │  └─ Document "Diff" = "2 differences"? [read-only, focused?] ctx=editor   #viewer
   ├─ Region "Item 2 diff" …                                                #diff-2
   └─ Region "Unified diff" = "Unified diff · #1 ↔ #2 · …"  (unified layout, instead of the two sides)   #unified
      └─ Document "Diff" ctx=editor                                         #viewer
```

The shared `{view.hex}` and `{view.raw}` of every message view work in Scry
too (both sides as hex, or as text again); `{scry.view_cycle}` keeps
toggling.

- **Chain (pinned):** a list `list` → `scry`; a diff `editor` → `scry`.
- **Keys:** an item is `item-<n>` (its session number; no core `NodeKey` names a
  Scry item, so the key is a slot spelled from it).

## Tutorial checklist
- Main tutorial:  none
- First visit:    none
- Live tip:       none
- Practice:       none
- Last card/help: none
- Data and test:  not needed

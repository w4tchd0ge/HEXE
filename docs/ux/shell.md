# Shell spec: lens shell, classic shell, shared overlays

Owner: ux-engineer. **Status: the lens shell (Part 1) was specified in U0
(2026-11-18), built in U1–U6 and is the default since U7 (L26).** The classic shell (Part 2, §1–§4) is built
and stays selectable with `[ui] shell = "classic"`; it must keep
rendering exactly as before. Part 3 (§5–§12: toasts, empty states,
palette, help, dialogs, too-small state, change log) is **shared by both
shells**. Section numbers §1–§12 are stable because other specs cite them;
the lens shell's sections are L1–L25, tagged **[U0]** where U0 decided
something and **[Q0]** where the Phase Q spec (L18–L25: the header
correction, quick menus, the navigation and mode menus, the Mark rows and
Resize panes modes, the Space menu redrawn) decided it. The user's build brief (`docs/design/lens-shell.md`, 2026-11-18,
with the 12 mocks) is authoritative for the lens shell and supersedes §1–§2
of this file and the design skill's §4–§5 *for the lens shell only*.

Classic history: **A4 signed off at `c9cb129`** (first review at
`b2007d1`). Amended by the B3-UI/D-UI review at `5c7e4f9` (sub-tab strips
§2.1, hint rules 4–5, toast budget, destructive dialogs default to Cancel
§8; see `intercept.md`, `recast.md`). The **[change Rn]** tags
record where an A4 review request landed: R1–R11 are built, R12–R14 are
folded into A6/J1 (§12). Amended by the Oracle spec (K5–K7,
`oracle.md`): tool renamed, indicator click, hint and empty-state
rows. Amended at the A6/E1–E3 and Ritual sign-off (`bd98f8d`): hint
rule 5 as built, `M-M menu` outside rule 5, Ritual hint rows, the
OSC 52 toast fallback. Interaction rules (keys, chords, mouse, focus path)
live in `interaction.md`. Colours live in `theme.md`. Keys for the Space
menu and the peek: `keybindings.md` §3.9.

**Stale-fact fix [U0].** There are **15** tools (`ToolId::ALL`: Dashboard,
Proxy, Recast, Ritual, Target, Scanner, Transmuter, Scry, Logger,
Findings, Tools, Oracle, Canary, Extensions, Settings). Where Part 2 says
13 or 14 tools or quotes the widths at which they fit (117, 125, 138
columns), that is history: the classic bar computes its own fit, and 15
labels need more width than 14.

---

# Part 1: the lens shell (`[ui] shell = "lens"`) [U0]

## L1. Switch, scope and names

- `[ui] shell = "classic" | "lens"` (U1: documented, validated, hot-reloaded,
  editable in Settings). Lens is the default since U7 (L26). Both shells draw
  the same tools from the same state; the lens shell changes **chrome**
  (tab bar, strips, frames, status bar), not tools, `Action`s, keymap
  contexts, config keys or theme tokens. No tool, key or context is renamed
  in Phase U.
- **Names live in one place [U0].** Lens names (Traffic, Held, Map,
  Findings, Signals, Jobs, Bench) are working titles. One table in code
  (`shell/lens.rs`: id, title, the `ToolId`/view each lens opens in Phase U,
  its views) owns every string; the rail, context line chip, status line,
  Space menu, palette titles (`Go to Traffic`) and help read from it. A
  rename is one edit there plus the docs.
- Four rules drive the layout (brief): spend columns, not rows; no frames;
  fold what says nothing; one thing at a time (peek, open, back).

## L2. Screen grid

```
row 0        context line: one per column, on `surface`
rows 1..h-2  body: columns separated by a single `│` in `border`
row h-1      status line, full width, on `surface`
```

- No tool tab bar, no sub-tab strip, no pane frames. A column is a context
  line plus panes; a pane is a header rule plus content (L5).
- The rail (L10), when shown, is a column whose row 0 is `◆ project` (it
  sits where the context line would). Column separators run rows
  0..h-2; the status line crosses all columns.
- **The separator is the splitter [U0].** The `│` cell between list and
  exchange is the drag handle (`HitTarget::PaneGutter`, the mechanism of the
  resizable-panes work, `[layout.<tool>]` persistence, `Shift+F11` /
  `Ctrl+F11` / `Ctrl+Shift+F11`). It gets the `hover` background (underline
  in 16 colours and `none`) like any control. Dragging clamps the list to
  at least 44 cells and the exchange to at least 36; the rail is fixed. The
  defaults in L3 apply until the user resizes.
- Pane order is reading order = Tab order: rail, list, exchange; inside the
  exchange, request then response.
- **Minimum size 60×16** (unchanged). Below it the shared too-small state
  (§9). The lens shell has no height levels: height only decides the peek
  size (L8) and how the rail gives way (L10).

## L3. Width levels

Width means the terminal width `W` (the rail, when present, is inside it).

| `W` | Columns | Mocks |
|---|---|---|
| under 100 | **one**: the list, or the opened exchange after `Enter` (`Esc` returns). The peek splits the list top and bottom | 3, 4, 5, 7 |
| 100 to 149 | **two**: list │ exchange | 2 |
| 150 and up | **three**: rail │ list │ exchange | 1, 6 |

Widths (cells, separators counted; list default in bold):

| Form | Rail | List | Exchange | Check |
|---|---|---|---|---|
| one column | n/a | `W` | n/a | 60, 80, 99 |
| two columns | n/a | **max(56, ⌊0.48·W⌋)** | `W` − list − 1 | 100: 56/43; 120: 57/62; 149: 71/77 |
| three columns | 17 + 1 sep | **62** | `W` − 17 − 1 − 62 − 1 | 150: 69; 160: 79; 200: 119 |

- The list stays at 62 in the three-column form at every width. A wide
  screen earns the exchange column more cells, not the list more padding.
- An **opened exchange** (L4) takes the two widest columns: under 150 it
  takes the whole width `W` (the list and, when one existed, the rail are
  not drawn: mock 5); from 150 the list gives way and the rail stays
  (mock 6; the exchange area is `W` − 18).
- Resizing the window re-derives the level; nothing is stored but the
  user's ratio. Crossing 100 or 150 keeps the selection and the focused
  *kind* of pane (list stays list; a focused exchange pane stays focused).

## L4. Request and response: three arrangements

| Arrangement | Where | Layout |
|---|---|---|
| **Preview** | the exchange column beside the list (mocks 1, 2) | request **above** response, each its own pane with its own rule; heights split evenly |
| **Opened exchange** and **Recast** | `Enter` on a row, or `Ctrl+R` (Send to Recast opens a Recast tab, never sends) | request **left** │ response **right**, 50/50, the left one takes the odd cell. Below 80 cells they stack (`STACK_BELOW`, as today) |
| **Peek** | under the list, one-column form only (L8) | request and response in **one** pane, one rule, split by a dashed `┄` rule; side by side from 110 cells of peek width (L17 item 2, decided) |

- Recast keeps request left │ response right as it is today (user decision).
  At 80×24 the opened exchange and Recast get a request column of 40 cells
  and a response column of 39 (`│` between, mock 5): 36 and 35 text cells
  after the 1-cell left padding and the 3-cell line-number gutter, over 21
  content rows (24 − context line − status line − header rule).
- **Ladder [U0]:** `Enter` on a list row opens the exchange; `Esc` goes back
  to the list with the same row selected. In an editor pane the first `Esc`
  still clears a selection or closes the find bar, as today; the next goes
  back. `Esc` never does anything else in the lens shell (it never quits).
- View defaults: request `brief raw hex`, response `raw render`
  (`brief` also in the peek). **Default: `brief` in the peek, `raw` in the
  preview column and in an opened exchange** (mock 1 shows the preview as
  raw, numbered lines).

## L5. Frameless panes

**One header rule row plus content.** `tools::pane_block(title, focused,
theme)` stays the single chrome function; under the lens shell it returns
the rule only and its `block.inner(rect)` loses 1 row and 0 columns (callers
already use `inner`, so every pane follows; classic is unchanged).

```
─ Title · meta ─────────────── brief  raw  hex ─     unfocused
━ ▸ Title · meta ━━━━━━━━━━━━━ brief  raw  hex ━     focused
```

- Cells, left to right: one rule cell, a space, the title (focused: `▸ `
  first), ` · ` and the meta, a space, the fill, a space, the view switch,
  a space, one rule cell. Rule `─` in `border`; title in `text`; meta in
  `text_muted`. Focused: `━` in `border_focus`, `▸ Title` in bold accent
  (L6).
- **Content padding [U0]:** content starts 1 cell in from the column edge;
  there is no right padding (the separator or screen edge is the edge).
  Line numbers (`text_disabled`) and the change mark `▎` (`warn`, merge
  phase) sit in the gutter inside that cell budget.
- **View switch:** items separated by two spaces; each item is padded by one
  space each side and the active one is drawn with `active_subtab()`
  (bold + underline in 16 colours and `none`), the others `text_muted`.
  Every item is a hit target and a palette action (`View: raw`).
- **Decks** (G1) put their pane titles in the rule exactly as today
  (` Request · 69 B │ Response · 89 B `: **no status, [Q0]**, the same rule
  as every message rule; shown title full, `▸` and accent only
  when the slot has focus; titles shrink all-full → shown-full → bare).
  Controls that live in a top border today stay in the rule.
- **What a message rule carries [Q0, L18]: a header never repeats the bytes
  under it.** A message pane's rule reads `Request · 276 B` or `Response ·
  194 B · 2 ms`: name, size and, for a response, time. The **status** joins
  it only while the status line is not on screen (the `render` view, or a
  pane scrolled past line 1): `Response · 201 Created · 194 B · 2 ms`. The
  error and in-flight states of a send are not bytes, so they stay in the
  rule (`Response · ✗ Failed · 12 ms`, `↻ Sending · Esc cancels`).
- **Meta drop order**, from the right, when the rule is short: `time`, then
  `size`, then `reason` (`201 Created` → `201`, when the status is shown).
  The status code (when shown), the title and the view switch never drop;
  the title truncates with `…` last (not below 6 cells). The exchange
  column's context line (L7) has no size or time, so it drops `time`
  (the time of day), then `source`; `#id` never drops. **As built [U2]:** every lens rule (single titles, deck rules,
  the Findings viewer's labels) draws its title at render time, cut by
  cells with `…` and a space before the closing rule cell (or before a
  right-aligned rule title such as Recast's response status), the rule
  cell and focus marker never cut (`tools::PaneBlock`, QA-1529). Controls
  a pane draws into its rule afterwards still sit on top of the title.
- **Former bottom-border text [U1].** A line that classic drew in the
  bottom border (Proxy comment, Oracle error, selection count, notes, the
  scroll cue `↑ n above`) goes right-aligned into the longest free run of
  the header rule, with one rule cell and a space kept at each end. It never
  covers the title or a rule control. It is dropped when fewer than 3 cells
  are free, before any title or meta is cut. `N new` badges sit left of the
  right-end controls.
- **Caveat mark [U1].** Only single-title rules carry the `!` of L9. Deck
  rules do not (a deck holds several panes), and the Findings viewer marks
  none: the status line shows the focused editor's caveat. Modal forms and
  centred empty states keep symmetric padding.
- **Stacked panes** (below 80 cells, or a one-column peek in two parts) each
  keep their rule; no separator row is added. The dashed rule `┄` (`border`)
  appears only *inside* one pane or peek, between a stacked request and
  response under a shared rule.
- Empty states stay centred in the content area (§6 rules and copy are
  unchanged; the pane name in `Tool › Pane` is the rule's title).

## L6. Focus cues

Exactly **one** focus cue is on screen. Overlays (palette, help, dialogs,
Space menu, Apprentice drawer) own focus: everything underneath draws
unfocused (§3 R3, unchanged); a context menu does not dim (theme §5).

| Surface | truecolor / 256 | 16 colours | `none` |
|---|---|---|---|
| Focused pane rule | `━` in `border_focus`, `▸ Title` bold `accent` | `━`, `▸`, bold title in `c16(accent)` | `━`, `▸`, bold title |
| Unfocused pane rule | `─` in `border`, title `text` | `─` in bright black, title default | `─`, plain title |
| **Focused list**: the selected row | `selection` bg, `▸` in bold `accent`, `#` in `text` | `selected()` = reverse, bold, `▸` | reverse, bold, `▸` |
| **Unfocused list**: the selected row | `selection` bg stays, `▸` in `text_muted` | **no reverse**, `▸` only, no bold | **no reverse**, `▸` only, no bold |
| Rail: active lens | `selection` bg, bold, `▸` (`accent` only while the rail has focus, else `text_muted`) | reverse + bold + `▸` while the rail has focus; bold + `▸` otherwise | same as 16 |
| Space menu | top edge `━` in `border_focus`, ` Space ` bold accent | same, `c16` | `━`, bold ` Space ` |
| Context line | never carries focus | | |

- **The list's `none`-mode cue [U0]** (open point 2). The list has no rule,
  so its cue is the selected row. The rule: *a reverse-video bar is the focus
  cue in 16 colours and `none`.* The focused list's selected row is
  reverse + bold + `▸`; when the list is not focused the same row keeps only
  the `▸` marker (plain, no bar), so exactly one reverse bar is ever on
  screen and an exchange pane's `━` rule is then the single focus cue. The
  selection is still findable when unfocused (the `▸` and the exchange
  column showing that row). Reason: reverse is the only state modifier that
  works the same in `none`, 16 colours, light and dark; underline is
  already the sub-tab and hover cue, and a reversed row beside a thick rule
  would be two cues.
- **The brief's token table says the rail's `▸` is `accent`** always. That
  would make two accent pointers whenever the list has focus, so [U0]: it is
  `accent` only while the rail itself is focused, otherwise `text_muted`
  (the active lens still keeps its band and bold, so location stays
  readable).
- **[UX-01-07, 2026-12-02] The Traffic list selects its newest row** the
  first time rows show and nobody has moved (id sort only), so a cursor and
  the send keys have a row from the first frame with traffic; a row that
  arrives while nobody has moved keeps it on the newest (the first pages
  land one by one), and the first move by the user ends that. The preview / peek therefore
  shows the newest exchange at start. **[Playtest B3, 2026-12]** Traffic ›
  `proxy` lists newest first, so that row is the **top** row there (and in Traffic › `all`, which
  lists newest first too since 2026-12-13); the rule is
  otherwise unchanged, and follow pins the viewport to the top. Reason: with no row selected there
  was no focus cue at all and the send key said `Nothing to send`
  (`ux-loop/iter-01/roadmap.md` UX-01-07, F-KA-01, F-KB-28).
- A list with no rows has no row to carry the cue; the empty-state headline
  is drawn bold and the status line names the pane (`Traffic › 0/0`), so the
  rule "one cue" holds vacuously, and no second cue is invented.
- The lens chip and the rail's active-lens band are location marks, not
  focus cues; the one-reverse-bar rule counts focus cues only.
- The accent stays a pointer: it is the focus marker and title, the lens
  chip, `‹ ›`, accent chips, the palette prompt and `Space` in the menu
  edge, and nothing else. **[Q0]** One addition: the letter that runs a row
  in a quick menu or the Space menu (L19). It is the same kind of mark as
  the palette's matched characters, which already use `accent`: *the glyph
  that takes your next keystroke.* To keep one pointer per menu, the
  selected row's `▸` is `text` bold in these menus (the `selection` band is
  the cue), not `accent`.

## L7. Context line

One row on `surface` at row 0 **per column**. Left to right:

1. **Lens chip** ` Traffic ` drawn with `active_tab()`, **only when there is
   no rail** (the rail names the lens otherwise). **[UX-01-01, 2026-12-02]**
   It ends in `▾` (`text_muted`, outside the accent block so the hover cue
   shows on it): *anything on the context line that opens a menu ends in
   `▾`; anything that switches directly has none.* A collapsed view word
   (only the active view drawn; a click opens the view menu) carries the
   same `▾`; inline view words do not. An opened exchange's line starts
   with a clickable `‹ back` (`shell.back`, the status line's `Esc back`);
   re-selecting the lens shown (rail, Go menu, lens menu, palette) returns
   it to its top instead of doing nothing (UX-01-03,
   `ux-loop/iter-01/roadmap.md`). For a tool with no lens
   (Dashboard, Transmuter, Scry, Extensions, Settings) the chip carries
   the tool's name and is shown even with a rail.
2. **View switcher.** Today's sub-tabs become the lens's views, listed
   inline when they fit (active item `active_subtab()`, others `text_muted`,
   state markers `↻ ✗ •` as today), otherwise only the active one, which
   opens a menu of the views on click. Traffic: `all`, `proxy`, `sockets`
   (the mocks show `all`). A tool that has its own inner views (Oracle:
   Interactions, Payloads) draws them as a second group after a `│` in
   `border`, which collapses into a menu first.
3. **Crumbs**: every folded constant column, e.g. `127.0.0.1:9000` (`text`;
   separators ` · ` and `│` in `border`). A ` · ` also parts the view
   switcher from the first crumb (`all · 127.0.0.1:9000`, mock 1), in every
   colour mode, so a crumb never reads as one more view [U3 review].
4. **Filter prompt** `/ filter…` (`/` in `key`, placeholder in
   `text_disabled`), or the active filter text (`text`).
5. **Right-aligned**: quick-filter chips (`text_muted`: `2xx 3xx 4xx 5xx`,
   `static`, `scope`), then the count: `text` bold, `20`, with ` flows` when
   there is room. When a filter hides rows the count reads `12 of 20`.
   **Compact counts (playtest E4, 2026-12-13).** Below 10,000 a count is
   written exactly, as before. From 10,000 it is short: `10.0k`–`99.9k`,
   `100k`–`999k`, `1.0M`–`99.9M`, `100M`–`999M`, then `B` and `T` the same
   way; the decimal mark is a dot. The number is **cut off, never
   rounded** (99,999 is `99.9k`, 999,999 is `999k`), so a count never
   reads higher than it is and there is no `100.0k` or `1000k`. One helper
   (`ui::compact_count`) serves the context line's count (both numbers of
   `12.3k of 48.0k`), the rail's lens, bench and Apprentice counts and the
   `N new` badges. A list **position** keeps the row's own number exact
   and compacts only the total (`12345/23.4k`): that, and the `#` column,
   are where the exact numbers stay readable.
   State badges (`N new ↓`, `paused · N left out`) and command chips
   (Logger's `pause` / `clear…`) also sit on this side of the line.

**Give-way** (first to go first; each is dropped as a whole unit, never half
a word; the count never drops):

1. the ` flows` suffix; 2. the view switcher collapses to the active view
only (a menu on click; mock 3 at 80 columns shows only `all`); 3. the
three-cell gaps between groups narrow to two; 4. quick-filter chips,
rightmost first, except that Traffic's status-class chips `2xx 3xx 4xx
5xx` go as one unit **before** `static scope` (scope is state the status
chips do not carry; U5 review, mock 1); 5. the idle filter prompt (`/ filter…`; the `/` key and
the `/ filter` hint remain); 6. crumbs, rightmost first; 7. the view's inner
group. A tab strip (Recast, Ritual) is not a view switcher: it collapses
after the crumbs (Recast's line below). **A view that is the only visible
route to a tool outlasts the chips** (the Map's `scope N` and `creds`, the
only way to Scope and Credentials on screen): there step 2 comes after step
4 (`Switcher::late`; U8 review). An **active filter
text** is state, so it outlasts crumbs: it truncates with `…` to a minimum of
10 cells of text (the `/ ` key not counted) instead of dropping. The lens
chip and the count are the last two things left (final order: "As built"
below). **The ` flows` suffix and the three-cell gaps go first but take
leftover room back** [U5 review]: once a later step has made room they are
drawn again, so mock 1's 62-cell list reads `/ filter…   static scope   20
flows` while mock 3's 80-cell line still ends `static scope   20` (no room
for ` flows` there).

**Hit targets** (every one is a palette action, `nav.search` etc., and
hoverable): chip → the lens menu (`Go` rows); view item → switch view; the
active-view menu; crumb → a small menu (`Show column <name>`, `Copy
value`); filter prompt → focus the filter field; chip → toggle that quick
filter; count → `Go to id…` (U6; until then the count is plain text, not
a target).

**Exchange column's line [Q0, L18 supersedes the U0 text].** `#id · source ·
time of day`, for example `#11 · proxy · 13:46:10` (`#id` in `text` bold,
`source` the row's `ToolSource` tag in `text_muted`, the time in
`text_muted`, ` · ` in `border`). It names which exchange the two panes below
belong to and **repeats nothing in them**: no method, path, status, size or
time (the request line, the response line and the panes' own rules carry
those). A row from another day reads `11-17 13:46`. The selected row's
comment (U4) sits right-aligned in `text_muted`. Give-way: the time of day,
then the source; `#id` never drops. In the opened exchange this line is the
column's header over both panes. **[U5 review]** The time is **UTC and says
so** (`13:46:10 UTC`, another UTC day `11-17 13:46 UTC`): the history list's
time column is UTC and is headed `UTC` (its column toggle only shows or
hides it; there is no local-time setting), Oracle and the Recast template
notice are UTC too, so the header follows the one clock the app keeps
rather than mixing in local time; "today" is the frame's wall clock
(`RenderCx::now`, fixed in tests). The peek's rule (`─ #11 · proxy · …`)
uses the same form. In an opened exchange **with no rail** the line starts
with the lens chip ` Traffic ` (mock 5: ` Traffic  #11 · proxy · 13:46:10
UTC`), which never drops and opens the lens menu like the list line's
chip; with the rail it is not drawn (the rail names the lens).

**Recast's line** (replaces today's tab strip and Target bar; Phase U data):
the lens chip ` Recast ` (no rail), the Recast tab switcher (`↻ ✗ •`
markers, `+` pinned right, tab-bar window algorithm), `to <target>` (`to` in
`text_muted`, the URL in `text`), then the history position (`3/3`) at the
right edge. **The target never drops**: when short, the tab strip collapses
to the active tab, the title truncates (not below 8 cells), the history
position drops, then the URL loses its scheme, then truncates inside the
path with `…` (the host and port are always whole). Clicking the target
edits it (`recast.edit_target`, `Ctrl+L`). The attempts strip and the
` Traffic ` chip of mocks 5 and 6 belong to the later merge. **[Q0] The
attempts strip is not deferred:** with the status gone from the response rule
(L18) it is where attempts are compared, so Q2 puts it at the right edge in
place of the `3/3` history position (`recast.md` §A.5). The line keeps the
item, the target and the attempts with their statuses.

**Other tools** follow the same slots (chip, switcher, crumbs, filter,
chips, count); each tool's spec fills them in its own U2 round. Bars that
the brief does not name stay as built until their item (the intercept
toolbar stays a view-owned row under the Held line).

**As built [U2]** (`shell/context_line.rs`, names from `shell/lens.rs`).
A tool describes its line as data (`LensData::context_line`, from state);
a tool whose first row was a sub-tab strip (`LensData::strip_row`: Proxy,
Recast, Ritual, Target, Oracle when on) is handed an area that starts on
row 0 and leaves that row to the line, so its layout is the classic one.
Choices where the spec is silent:
- **Badges** (`N new ↓` in accent, Logger's `paused · N left out` in
  `warn`) sit before the count; they are state, so they give way after the
  inner group collapses and before the switcher drops. The Traffic list's
  `N new` badge and Logger's `pause` / `clear…` lived on the list rule,
  which is gone: `pause` / `clear…` are command chips (they give way with
  the chips; `p` and the palette keep them). The selected row's comment
  (classic: on the list border) is not drawn; the Comment column shows it
  (U4 adds it to the exchange column's header line, L8).
- **Gaps** [U3 review, mocks 1–3]: groups stand three cells apart, a padded
  item's own space counting as one (`sockets   / filter…`); where neither
  side is padded the gap is three blank cells (a crumb before the filter,
  a chip before the count: `127.0.0.1:9000   / filter…`, `scope   20`), and
  it narrows to two before any chip drops. Chips of one group are one cell
  apart, two between groups (`5xx  static`). An element right after the
  chip (no switcher, Held's crumb) counts the chip's own padding as one of
  two (` Held  proxy 127.0.0.1:8080`).
- **[UX-02-04, 2026-12-02] Give-way order changed:** decoration and idle
  things give way before controls, and active state never before idle
  state. After the switcher collapses and the gaps narrow: the folded
  crumbs (rightmost first; they stay reachable from the row and view
  menus), the idle prompt down to its key (`/`), the idle lasting chips
  (`scope`, `static`), the idle prompt, then the idle status chips (as one
  unit beside lasting chips), then every chip that is **on**, then `clear`.
  An active chip carries a glyph in every colour mode (`● 4xx`). The quick
  filters are never dropped while the idle prompt or a crumb is still
  drawn. Reason: at the default size (120 columns, a 62-cell list) the
  context line lost the chips a tutorial step names (`ux-loop/iter-02/roadmap.md`
  UX-02-04). The paragraph below is the order before this change, kept
  for its other steps.
- **Final give-way order** (as built, first to go first): the ` flows`
  suffix; a view switcher collapses to the active view (a menu on click;
  U3 review: before any quick filter, as in mock 3); the gaps narrow; chips
  (filter chips rightmost first, then the sticky ones: on chips, `clear`);
  the idle prompt; crumbs, rightmost first; a tab strip's overflow window,
  then the tab strip collapses to the active tab; the inner group
  collapses; an active filter text (or open
  field) is cut with `…`, its **text** keeping 10 cells (the `/ ` key is
  extra, QA-1625); badges; the inner group; the switcher; and only then an
  active filter text. At 60 columns a filter therefore always shows (chip,
  active view, ≥10 cells of filter, count); it drops only where the chip
  and the count alone are left, which are the last two things.
- **Held**: crumb `proxy <listener>` (L17 #5), count `N pending`.
- **Traffic › proxy** [U3 review]: chips `2xx 3xx 4xx 5xx  static scope`
  (mock 1); `params` and `mime:<x>` are chips only while set (an unset
  `mime:all` says nothing), reached otherwise by their palette rows
  (`history.filter.has_params`, `history.filter.mime_next`). At 80×24 the
  line reads ` Traffic  proxy · 127.0.0.1:9000  / filter…   2xx 3xx 4xx
  5xx  static scope  20`: mock 3's line with `proxy` for `all`, whose two
  extra cells narrow the gaps to two (`all` gives mock 3 cell for cell).
  **Playtest B8 (2026-12-12):** while `[proxy] history_hide` has a class
  (the default) an `assets` chip stands after `scope`
  (`2xx 3xx 4xx 5xx  static scope ● assets`) and is on when the view opens,
  so the count reads `N of M` from the start (no `clear` for the list
  alone); being on, it outlasts the idle chips (`proxy-history.md` §13).
- **Traffic › all** (Logger): the source, status and toggle chips as in
  its filter bar; chips that are on and `clear` give way last. The source
  chips follow a muted `from` (`text_disabled`, not a target, QA-1624),
  which goes with the last source chip.
- **Map** (Target): Site map and Services move their filter and chips to
  the line (their panes lose the filter row, keep their rules); counts are
  hosts, scope rules, credentials. The scope quick filter reads `in scope`
  (the line also lists the `scope` view); classic's filter bar keeps
  `scope`.
- **Signals › oracle**: Interactions and Payloads (with their counts) are
  the inner group; the server state of the classic strip is a crumb whose
  click runs the strip's button action. **Signals › canary**: the count of
  canaries.
- **Ritual**: chip, then the attack tabs as Recast's (markers `↻ ✗ • ⏸ ?`,
  `+`, window algorithm); the view strip with Start / Pause / Cancel stays
  a view-owned row. While a tab is renamed the strip's field owns row 0.
- **Recast**: the history position moves from the Request rule to the
  line's right edge (QA-1529: `draft (from 1` was cut there); a click on it
  is `recast.history_prev`. Editing the target puts the field (and caret)
  in the line; the field stays the target's hit region (M3).
- **Findings, Jobs, Scanner**: chip and count only (Scanner, a bench tool,
  shows its name). Dashboard, Transmuter, Scry, Extensions, Settings:
  the chip only.
- **Count**: plain text, not a hit target and not hoverable. `Go to id…`
  (its click, a palette row) arrives with the Space menu's Find `g` (U6);
  until then no `shell.go_to_id` action exists, so nothing lists it.
- **Palette rows**: `Go to Traffic` / `Held` / `Map` / `Signals` / `Jobs`
  (`lens.<id>`), `Open lens menu` (`shell.lens_menu`, the chip), `Open view
  menu` (`shell.view_menu`, a collapsed switcher). Go to Findings is the
  existing `findings.show` (one title, one action). No default chords.
  View items reuse the existing view actions (`proxy.show_history`,
  `tab.select.9` for `all`, `target.show_*`, `oast.show`, `canary.show`);
  chips their filter toggles; the prompt `nav.search`.
- **Lens menu**: the lenses (the shown one checked), a separator, then the
  tools with no lens (Recast, Ritual, Scanner, Transmuter, Scry,
  Dashboard, Extensions, Settings). Every tool stays reachable by mouse.
- **Status line**: a tool with a lens shows its position (`11/20`) or,
  without one, its pane's name, unless that name is a word of the
  intercept state beside it (`Intercept`, Oracle's `Off`): then the lens
  title from the lens table (`Held │ Intercept off`, `Signals │ …`). The
  listener and `N logged` are never shown under the lens shell (L12).
  Tool-name hint verbs are lowercase under the lens only (`^R recast`,
  `^I ritual`, `transmuter`, `services`); classic keeps `^R Recast`.

## L8. Traffic list, peek and brief view (U3, U4: summary)

The brief (§5, §6) is normative; this is the shell-level contract.

- **Columns:** marker (2), `#`, Method (6), Path (flexible), Status (3),
  Size (5), then optional, shed from the right: size bar (4), Type (4),
  Time (5). Path takes all leftover width and never drops below 32 cells
  while an optional column remains. Constant columns fold into crumbs
  (derived from the active filter and cached, off-thread store facets;
  never from visible rows and never in `render`). Title, TLS, UTC, Tool,
  Comment stay on the existing column toggle.
- **Size bar** 4 cells × 8 steps: `█` plus one of `▏▎▍▌▋▊▉` (L15), linear in
  bytes against the largest value in the filtered set, at least one step;
  `text_disabled`, `text_muted` on the selected row.
- **Minimap:** the last column, only when the list is clipped; each cell is
  `▀` (fg = upper slice, bg = lower slice): `danger` for a 5xx, `warn` for a
  4xx, else `text_muted` inside the viewport and `border` outside it.
  **Low-colour rules [U0]:** in 16 colours `text_muted`, `text_disabled` and
  `border` are all bright black (dark variant), so inside the viewport the
  slice uses `text` instead (default foreground), outside `border`, and
  `danger`/`warn` keep their colours. With `color = "none"` the minimap is
  not drawn (colour is its only encoding).
- **Peek (one-column form only):** `v` toggles it under the list (`p` in the
  mocks; see keybindings §3.9). Height: at 24 rows, 10 content rows (list
  keeps 10); in general the list keeps at least 4 rows under its column
  header and the peek takes `min(10, rows available − 5 − 1)` content rows
  (the peek shrinks first; 8 at 60×16); with fewer than 3 it does not open
  and says `Too short for a peek` (toast). The list scrolls so the selected
  row is on screen when the peek opens, on every move and when the window
  shrinks under it [U4 review]. **[Q0, L18]** Its single
  rule reads `#11 · proxy · 13:46:10 ──── 193 B · 0 ms   brief  raw`: the
  exchange header on the left, the response's size and time on the right,
  before the view switch. The peek's body starts with the request line, so
  no method, path or status sits in the rule. The status joins the right
  side only while the response's line 1 is not visible (`render` view, or
  the peek scrolled).
  Chrome at 80×24: 5 rows open (context, header, peek rule, dashed rule,
  status), 3 closed.
- **Brief view:** start line, headers not on the noise list, one fold line
  `+N name · name · …` (`+N` `text_muted` bold, names `text_disabled`), then
  the body. A read-only display view over the raw bytes (architecture rule
  2): never an editable buffer, never mutates bytes. The noise list is a
  config key (default along Host, User-Agent, Accept*, Connection,
  Proxy-Connection, Content-Length, Date, Server, Sec-*), validated and
  hot-reloaded (U4).
- **Comment [U4] (QA-1623):** The selected row's comment is not drawn in
  the list under lens; U4 shows it as a muted right-aligned item on the
  exchange column's header line (and in the peek's rule), and the
  `c comment` hint stays.
- **List focus cue and selection:** L6. Row styling: Method `text` bold,
  Path `text` with the query part `text_muted`, Status
  `http.status_1xx…5xx` bold, `#` `text_muted` (selected: `text`).

**As built [U3]** (`tools/proxy/lens_list.rs`, shared by Proxy history and
the Logger; facets in `hexe_core::history::facets`). Choices where the spec
is silent:
- **Cells.** The list starts at the column edge (marker in cell 0, as in the
  mocks) and keeps one free cell at the right; a drawn minimap costs a gap
  and its cell (Path 40 → 38 at 80 columns). The marker's second cell is the
  highlight `●`, else the comment `*`. `#` is at least 3 cells, sized from
  the highest counted id (stable while scrolling). Headers right-align over
  number columns and may reach left over free cells (`Status` over 3 cells).
  **Sort arrow:** the sorted header carries `▲` (ascending) or `▼`
  (descending), bold `text`; only an **ascending default order** draws
  none (the mocks). Traffic › `proxy` opens `#` descending (newest first,
  playtest B3) and shows it: `#▼` from the start, `#▲` when reversed
  (playtest review, 2026-12-12: an order that is not the usual one must be
  visible). Traffic › `all` (the Logger) opens the same way since
  2026-12-13: `#▼`, and `#▲` when reversed.
- **Host** (and the Logger's **Tool**) is a core column that is drawn only
  while it is not constant, so multi-host traffic keeps its hosts. Foldable:
  Host, Method, Status, Size (the bar folds with it), Type, TLS, Tool.
  Crumbs read `127.0.0.1:9000`, `GET`, `200`, `266 B`, `json`, `TLS`,
  `Recast`; a column whose value is "no response" folds without a crumb.
  Host and Tool come back as columns the moment a second value arrives: a
  live row joins the cached facets at once (QA-1662), no pass needed. A
  column the user turns on with the column toggle (an extra such as TLS, or
  Proxy's Tool) is always drawn, even when constant (QA-1661).
- **Facets** come from one off-thread pass over the filtered set in the
  table's sort (`EngineHandle::history_facets` → `EngineNotice::HistoryFacets`),
  capped at 200 000 rows (past the cap nothing folds; bars and marks use the
  rows read), asked only while the lens list is drawn and again after a
  filter or sort change. A file store reads them on a **separate query-only
  connection**, so page, count and record reads never wait behind a pass
  (QA-1660). Under live traffic the refresh waits **max(1 s, 4 × the last
  pass), capped at 15 s** (QA-1664). A new filter or sort **cancels** the
  pass still running for the old one (the engine keeps one per table; the
  pass checks a flag between row batches and from SQLite's progress
  handler, so a body-text scan stops within milliseconds) and asks at once
  (QA-1666); a pass for the same filter is waited for. An answer for an
  older filter is dropped; until a new one lands the last picture stays.
  Before the first answer nothing folds and the bar cells are blank. The
  in-memory store (no project) has one connection for everything, so its
  pass reads 256 ids per batch (the filter's text subqueries windowed to
  the batch), releases the lock between batches and sorts the marks itself:
  an insert waits for one batch, not the pass (QA-1665).
- **Minimap marks** come from at most 1024 per-bucket worst-status marks in
  the facets; a slice is a lookup, never a scan. **A minimap cell is a
  control** (QA-1667): a click scrolls the list so the middle row of the
  cell's two slices sits mid-view, the selection unchanged (it used to land
  on the row beside the cell and select it). The cell's hover region is its
  own; its colours are its encoding, so hover does not recolour it.
- **Crumb click** opens a small menu at that crumb: `Show column <name>`
  (palette `Show or fold history column: <name>`, toggles) and `Copy
  <value>` (`history.copy_folded.*`); `history.crumb_menu` opens it from
  the palette or a key at the first crumb.
- **Column toggle** under the lens: Title, TLS, UTC, Tool and Comment are
  extras, off by default; Size, Type and Time hide as in classic (one shared
  hidden set). Optional and extra columns shed from the right.
- **Status** shows `ERR` / `DRP` / `—` without a response; **Time** is 5
  cells (`2 ms`, `120ms`, `1.2 s`); **Type** labels are ≤ 4 cells (`js`,
  `part`, `img`, `av`, `bin`, `-` for an empty body).

**As built [U4]** (`tools/peek.rs`, `tools/brief.rs`, core
`hexe_core::http::brief`; Proxy history, the Logger and Traffic ›
`sockets`). Choices where the spec is silent, and what U5 still owns:
- **Pre-U5 layout.** Under the lens the history list takes the whole body
  (3 rows of chrome at 80×24, room for 21 rows so all 20 mock rows fit, Path 40); the peek replaces the
  request │ response panes that sat under it. `Enter` (or a double click)
  opens the exchange over the **whole body** at every width (request │
  response, stacked below 80; the list is not drawn); `Esc` goes back to
  the list with the same row and the peek as it was. The width levels, the
  exchange column beside the list from 100 cells (where `v` focuses it) and
  the rail are U5; until then the peek works at every width, so its
  side-by-side form (from 110 cells of peek width, `peek::side_by_side`) is
  already reached at 120×40.
- **Opening** centres the selected row in the shorter list (mock 4: #11 is
  the sixth of ten); the list keeps focus and keeps navigating; the peek
  shows the loaded record, the previous row's until the new one arrives
  (asked off the UI thread as before). A click in the peek moves no focus;
  the wheel over its request or response part scrolls that part (brief:
  lines; raw: the editor). The peek is not resizable (no gutter).
- **Rule.** `#id · source · HH:MM:SS` (UTC, as the list's UTC column) on
  the left; on the right the response size and time, the status only while
  its line 1 is off screen, then `  brief  raw ─` (two spaces before the
  switch, each item padded by a space). The comment (QA-1623) goes into the
  rule's free run, muted, cut with `…`, dropped under 3 cells. With no
  record: `─ Peek ─` and `Loading #id…` / `No request selected`.
- **Parts.** Stacked: each part gets the rows it needs while both fit,
  else the shorter one stays whole and the other takes the rest; the dashed
  rule runs from the content edge to one cell before the right edge.
- **Brief view.** No line numbers and no blank line before the body (mock
  4). Folded continuation lines of a kept header are shown as their own
  lines; kept headers past 1000 read `… N more headers (raw shows them)`;
  the fold line lists at most 64 names (`· …` after them; `+N` stays
  exact). Body and headers are drawn through the core display model
  (`\xNN`, `\u{…}`), coloured by the editor's own syntax runs. Copy in a
  focused brief takes the raw bytes it shows (start line, kept header lines
  and the blank line with their own terminators, the body). The fold line
  is a button: it switches to `raw`; `Enter` in a focused brief does too.
  Review fixes (QA-1722..1724): `Host`, `Content-Length` and
  `Transfer-Encoding` are never folded when they could matter (a repeated
  name, whitespace before the colon or no colon, `Content-Length` beside a
  `Transfer-Encoding`); with no fold line an empty row parts the headers
  from a body; insertion mode (F9) shows `raw` first and switching to
  `brief` leaves it, so no point is ever hot but invisible.
- **Brief in an editable pane (Recast's request).** A read-only view: any
  key or action that would edit (typing, paste, cut, undo/redo, convert,
  fix length) switches the pane to `raw` with the toast `Brief is read-only
  · switched to raw` and is **not** applied; arrows and pages scroll the
  brief. **Structural [U4 review, QA-1725]:** the request editor itself is
  read-only while the pane shows brief, so every edit, present or future
  (the external editor's result included), is refused by the editor, and
  that one refusal is what switches to raw; there is no list of edit
  actions. **Bounded scrolling [QA-1727]:** the brief's line count is
  cached per shown message and fold list (cleared when the bytes change),
  so a wheel step or a scroll key never walks a large body again. **Draw
  order [U4 review]:** the peek's rule is drawn before its content, so the
  fold line (`+N` `text_muted` bold, names `text_disabled`), the dashed rule
  (`border`) and the syntax runs of the brief and raw views keep their
  colours. While a peek is open its `v close peek` hint is kept like `^P
  palette` (it outlasts the other tool hints at 60 columns). Hex is the editor's read-only hex mode. Intercept's message pane
  keeps its classic view (no switch yet; a follow-up).
- **View switches.** Request `brief  raw  hex` (`view.brief` / `view.raw` /
  `view.hex`, palette `View: …`), response `raw  hex  render` (`render`
  is the R2 `render.show`, shown while rendering is enabled), peek
  `brief  raw`. [UA2] In Traffic › proxy (the peek and the opened
  exchange) the `view.*` actions switch the focused message pane (from
  the list, the request); `brief` on a response toasts `Brief is for the
  request · raw or hex here`; raw or hex on a rendered response leaves
  the Render view. There a chip switches the pane it sits on and focuses
  it (the response's chips are `view.response_raw` / `view.response_hex`,
  so they are told apart from the request's). Traffic › all (the Logger)
  and Recast still switch the request only, and their response has no
  `hex` chip yet (a follow-up). Defaults: brief in the peek, raw in an opened exchange and
  Recast. Under the classic shell the actions only toast (and help leaves
  them out).
- **The noise list** is `[ui] brief_fold_headers` (a comma-separated string
  as Settings writes it, or an array; ASCII case-insensitive, `*` suffix for
  a prefix; a bad entry is a warning and means the default; hot-reloaded;
  Settings › Display `Brief folds`). Default: `Host, User-Agent, Accept*,
  Connection, Proxy-Connection, Content-Length, Date, Server, Sec-*`.
- **Sockets.** A WebSocket message has no brief view: `v` (or `Enter`)
  shows the message pane as a peek-sized pane under the table, `Esc`
  closes it.

## L9. Editor status has one home: the status line [U0]

Open point 1. Today every editor draws `Ln 1, Col 1 · 0/275 B` and
`read-only · JSON · ascii` (plus a warn caveat) in its pane's **bottom
border**; frameless panes have none. Decision:

- **The status line carries it, for the focused editor only.** One segment,
  `EditorStatus::line(width, theme)` (the existing fitter: position never
  drops, then the caveat in `warn`, then detection; its narrowing order is
  unchanged, `editor.md` §6), placed after the middle segment and before the
  hints. Only the focused editor has a caret, so one home is enough.
- **The rule's meta stays about the message**, not the caret: `Title · size`
  (size drops before the switch, L5). When the pane's editor has a caveat
  (binary, encoded, chunked, too large, a Content-Length mismatch) and the
  pane is **not** focused, the rule shows a `!` in `warn` right after the
  title (`Request ! · 275 B`) so a hidden caveat is never invisible; focusing
  the pane (click on the `!`, Tab) shows the full text in the status line.
- **Give-way:** the editor segment is fitted into the room left after the
  left segment, the middle segment and the pinned tail (`^P palette`,
  `Space menu`). **[U5 review, as built]** It gives way first: down to its
  shortest form, `1:1` plus the caveat when there is one (a caveat such as
  `! Length 1048576≠2097152 · M-K` is more actionable than a generic hint,
  so it is kept, capped at 40 cells), before any hint drops, `M-M menu`
  included; only `^Q quit` takes leftover room after it. Detection
  (`read-only · JSON · ascii · CRLF`) is not a caveat and goes first. Below
  the shortest form the tool hints give way.
- **Why not the rule:** at 80×24 Recast's rules are about 36 cells
  (mock 5), already holding title, size and the three-item view switch, and
  the meta drops from the right by design. **Why not the left segment:** it
  names where you are, and only the focused pane can be where the caret is.

## L10. Rail and bench (three-column form, `W` ≥ 150)

17 cells plus the separator, full height, on `bg`.

```
 ◆ temporary           row 0: the project (text_muted), click: Open project…
                       (a hidden-character-safe name, at most 15 cells)
▸ Traffic     20       lenses; counts right-aligned (0 in text_disabled)
  Held         0
  Map          1
  Findings     0
  Signals      0
  Jobs         0
                       blank
  Bench                section label (text_muted)
  Recast       0       one row per Bench tool, its item count right-aligned
  Ritual       0       (0 in text_disabled)
  Scanner      0
                       fill
  Proxy                label (text_muted)
  ● 127.0.0.1          `●` in `ok`
    :8080
  Intercept off        `Intercept on · N` in warn bold
```

- **Active row** = `selection` background, bold, `▸` (focus rules in L6);
  exactly one row is active: the lens, or, with Recast, Ritual or Scanner
  on screen, that tool's Bench row. **Arrow keys move the active row and open it at
  once [U0]** (a lens switch is cheap and cannot be destructive), so the rail
  never shows a cursor distinct from the active row; `Enter` or `Tab` moves
  focus to the list.
- **Bench** (as built, `docs/design/lens-shell-bench-statsbar.md` Part 1;
  replaces the per-item list): exactly one row per Bench tool, in this
  order: Recast, Ritual, Scanner. Row: the tool's name, then its item count
  (`0` in `text_disabled`). A row opens its tool and does nothing else: it
  never creates an item. The items stay in the tool (its switcher on the
  context line, the Scanner's task list). A tool with no item shows the
  shared empty state in the body: `<Tool> is empty`, one line saying what
  goes there, and up to three clickable key hints for the actions that
  create the first item (Recast and Ritual: the new-item key; Scanner has
  none, its line names the way in). Typing, a plain paste and Edit target
  in an empty tool create nothing and say the create key; a pasted request
  or curl command still opens in Recast.
- **Give-way** (height): the spacer rows, the `Proxy` label, then
  the address wraps as in the mock (`● 127.0.0.1` / `:8080`), then the
  proxy block shrinks to `● Intercept off` (one row). The lens rows never
  drop.
- **Mouse and palette:** every row is a hit target. Lens row → `Go to
  <lens>`; Bench row → open that tool; project → Open project…; the proxy
  block → Go to Held (**not** the intercept toggle: a stray click must not
  start holding requests). Tab order: rail, list, exchange. A palette
  action `shell.rail_toggle` (`Show / hide rail`, no default chord, also in
  the Space menu's App group) hides it; the state is per session (a
  `[ui]` key is U5's call).
- No rail below 150: the lens chip (L7), the Space menu's Go group (counts
  live) and the status line carry what it would show.

**As built [U5]** (`shell/levels.rs`, `shell/rail.rs`, `shell/app_rail.rs`,
`shell/exchange_line.rs`; Traffic's `proxy` and `all` views in
`tools/peek.rs` `TrafficLens::rects`). Choices where the spec is silent:
- **Which lenses get the columns.** Traffic › `proxy` (Proxy history) and
  Traffic › `all` (Logger) lay out list │ exchange column from 100 cells
  and the opened exchange as L4 says. Every other tool keeps its own pane
  arrangement inside the body (Map's five views, Findings, Signals, Jobs,
  Recast, Ritual, Scanner, `sockets`, Held); from 150 they all sit right
  of the rail, which is app chrome, not a tool.
- **The level** comes from the terminal width (`Level::of`), handed to the
  tools in `RenderCx::level` and, for event handling, `LensData::set_level`
  before each layout feedback. With the rail hidden at ≥ 150 the list stays
  62 (the exchange gets the room).
- **Columns' lines.** A tool notes its list column (`levels::LINE_SLOT`) and
  its exchange column (`levels::EXCHANGE_SLOT`); the app draws the tool's
  context line over the first and the exchange header (`ToolView::
  exchange_line`) over the second, and the `│` across row 0. An opened
  exchange notes only the exchange column, so its header runs over both
  panes and the list's line is not drawn. Before a record has loaded the
  header reads the bare `#id`; the comment is cut with `…` and drops below
  3 cells before the time of day goes. The time is `HH:MM:SS UTC`,
  another UTC day `11-17 13:46 UTC` (L7; U5 review), "today" from
  `RenderCx::now`.
- **Preview.** The exchange column shows the last record loaded until the
  new one lands (the load is asked off the UI thread as before); request
  height ⌊h/2⌋, response the rest; both panes are focusable, read-only
  editors in their own view (`raw` by default; the request's `brief raw
  hex` switch works there too). Under the lens a raw message view numbers
  its lines (mocks 1, 2, 5) and its gutter replaces the 1-cell padding, so
  an opened exchange at 80×24 keeps 36/35 text cells.
- **The ladder.** `Esc` from an exchange-column pane goes back to the list
  as from an opened exchange; the first `Esc` in an editor with a
  selection only clears it (the editor itself ignores `Esc`). Crossing
  under 100 with an exchange-column pane focused opens the exchange (the
  focused kind of pane stays); crossing up keeps an opened exchange open.
  At ≥ 100 the peek key toggles focus list ⇄ exchange column; the peek's
  open state is kept and comes back under 100.
- **The splitter.** Boundary 0 is the list/exchange `│` beside the
  column (vertical); the list ratio is the third value of Proxy's and the
  Logger's `[layout.<tool>]` ratio (`[history%, req%, list%]`, written only
  once resized; `0` or a missing third value is the level's default). The
  preview's request/response split is not resizable (heights even).
- **Counts** [U5 review]: every lens row carries one; `0` and `–` (not
  counted yet, e.g. Findings before its first page arrives) are both
  `text_disabled`.
- **Minimap at 60×16**: the `▀` at the right edge of every list row is the
  minimap (L8): drawn only while the list is clipped (20 rows in 13 at
  60×16; none at 80×24, where they fit), rows scrolled away in `border`,
  rows in view `text_muted`, 4xx `warn`, 5xx `danger`.
- **Rail.** Rows are `Button`s (palette actions: `Go to <lens>`,
  `bench.open.N`, `Open project…`, `Go to Held`); the Space menu's
  `b bench` row is a jump, not a list: with the rail it focuses the rail,
  without it opens the navigation menu. Give-way when
  short: the two spacer rows (to one), the top spacer, the `Proxy` label,
  the last spacer, the proxy block to `● Intercept off`, the `Bench`
  label; lens rows never drop and the three Bench rows stay whole.
  `Intercept on · N` drops its indent before it would be cut. The wheel
  over the rail does nothing (every row is on screen; focus unchanged); a
  press outside it takes focus away. While the
  rail has focus the key chain is `[list]` (arrows, Home/End open at once,
  Enter / Esc hand focus to the list); any other key hands focus back and
  goes on. Actions: `shell.rail_toggle` (`Show / hide rail`, session only,
  toasts the new state) and `shell.rail_focus` (`Focus the rail`); no
  default chords (keybindings §3.11).
- **Bench model** (`AppState::bench`, shared with the navigation menu's
  `1`–`9`): Recast tabs, Ritual attacks, Scanner tasks (`#N check`, `↻`
  running, `✗` rejected, else the requests sent; opening one selects that
  task in Scanner — Jobs › `scans` is Q5's later home). The active item is
  the shown tool's own tab (`Marks::bench_active`).
- **Status line.** With the rail: `Traffic › 11/20` (lens bold accent) and
  no project item (the rail's row 0 names it); the intercept state stays.

## L11. Space menu (U6; mock 7)

- **What it is [U0].** A visible, modal overlay anchored above the status
  line on `surface`, width `min(W, 100)` at column 0. Its top edge is `━`
  in `border_focus` with ` Space ` in bold accent (the focus vocabulary:
  the menu owns focus, the screen underneath dims like under any modal
  overlay and draws unfocused). Four equal columns (at 60 cells: 15 each):
  **Go** (lenses with live counts from state: Traffic 20, Held pending,
  Map hosts, Findings, Signals unseen, Jobs running; `N+` when capped),
  **Act on `<selection>`** (`Act on #11`; `Act` with disabled rows and the
  reason `nothing selected` when there is none), **Find**, **App**.
  Height is 1 edge + 1 group titles + at most 6 rows = 8 rows.
- **Keys.** One letter runs a row and closes the menu; `Esc`, `Space`
  (when it opened it) or the opening chord closes it; any other key is
  ignored (no fall-through to the tool underneath; global chords such as
  `Ctrl+Q` and the palette still work). Letters live in the `[leader]` keymap
  context, are rebindable, listed in help and the palette. Group titles
  `text_muted`, labels `text`, counts `text_muted`; a disabled row is
  `text_disabled` with its reason where the count would be (`none`: the
  reason text is the cue). **[Q0, L24] The letter is no longer a `key`-coloured
  cell beside the name: it is the highlighted letter inside the name
  (`accent`, bold, underlined), drawn exactly as in the quick menus.**
- **Every row is an `Action`** (an existing id such as `recast.send_to`,
  `ritual.send_to`, `settings.show`, `app.help`, `app.quit`, or a new one
  such as `lens.traffic`, `shell.rail_toggle`, chosen in U6), so mouse
  parity is automatic: a click runs the row, hover uses `hovered()`, a click
  outside closes and is swallowed (it never reaches the pane below), and
  every row is in the palette with its letter shown as `Space t`.
- **Default letters** (mock 7; rebindable). Go: `t` Traffic, `h` Held, `m`
  Map, `f` Findings, `o` Signals, `j` Jobs. Act on: `r` recast, `i` ritual,
  `s` scan points…, `d` compare with…, `x` transmute…, `y` copy as…. Find:
  `/` filter, `;` search bodies, `.` pivot, `g` go to id…. App: `b` bench,
  `,` settings, `?` keys, `q` quit. Two free App rows fit for the tools the
  brief files under App (event log = Dashboard, Extensions); the palette
  remains the route to everything unbound.
- **Classic shell [QA-2105].** The menu names classic's own places: Go lists
  the tabs (as the navigation menu's `Tabs` column, L20) and App has no
  `bench` (classic has none) and no `event log` (Dashboard is a Go row).
  No lens name reaches the classic shell (see "As built (U6)").
- **Opening it [Q0: `F8` moved to the mode menu, L21].** `Space` in
  non-text-entry contexts; `Alt+;` everywhere, including text-entry
  contexts (`F8` was the U0 choice and is now the mode menu's, L25 item 1);
  the status line's `Space menu`
  hint (clickable). Not available while another overlay is open, or in
  insertion-reveal mode (a modal of its own). Exact rules, the contexts
  where a local `Space` binding wins, and the chord rationale:
  `keybindings.md` §3.9.
- Status line while open: `Space │ Intercept off        letter run · Esc close`.
- **[U6 review]** With something selected the cursor opens on the Act
  group's first enabled verb (opening on `Traffic` read as "you are
  here"); with nothing selected, on the first row. A Go row whose count is
  not known yet shows no count and is drawn `text_muted` (it still runs;
  a known zero reads `0`), and opening the menu asks for the Findings
  count when the tool has none yet. An Act verb the selection's menu does
  not offer says why in the menu's terms: `not for a host` (`… a service`,
  `… a finding`, by the selected node's kind), `needs a request` when the
  selection is no graph node, `not here` on a request row; a column too
  narrow for the reason shows `not here` (`Enter` toasts the full one).
  *(CQ-17)* A selection verb (`cast a check…`, `pipe to shell…`) on a
  request row reads `open the message first` (short: `on text`), and a
  disabled row's name takes its short form, then its shortest
  (`space_shortest_name`: `cast…`, `compare…`, `transmute`, `finding`),
  before the reason is left out (`cast check  on text`; at 80 columns
  `cast…  on text`). Name and reason are always two cells apart.
  `needs a request` shortens to `pick one`; `not here` remains for `not
  for a host`. With a message pane focused Quick Cast on a response
  reads `requests only`. The row's letter toasts the whole reason.
  In a column under 18 cells (60 columns) a row ends one cell before the
  edge and a name that does not fit takes a short form with its letter
  inside (`Apprent.`, `scan points`, `compare…`, `make finding`, `in
  bodies`; `ui::quick_menu`, `space_short_name`).
- This answers the audit's structural finding (every `Ctrl+Shift+letter` is
  spent): a rare action gets a leader letter, not a new chord.

- **[UX-01-02 / UX-01-05, 2026-12-02] Added rows.** Go ends with
  `views…` (the shown lens's view menu, `shell.view_menu`; disabled `one
  view here` when the lens has one view); App starts with `modes…` (the
  mode menu, `shell.mode_menu`), so the Mode menu is two actions away at
  80 columns where its status hint drops; App ends, under the shown tool's
  name, with that tool's palette-only rows (no letters): Scry `mark
  response as A` / `compare with A` in Traffic and Recast, `scan with
  nmap…` / `import scan…` in the Map, `recipe details…` / `share
  string…` / `import recipe…` / `export recipe…` in Transmuter's recipe
  view. Every letter is taken, so `views…` and `modes…` wait for a free
  letter like `variables…` (`keybindings.md` §3.11). Reason: no
  action reachable from the palette only (`ux-loop/iter-01/roadmap.md`
  UX-01-05).
  **[UX-03-02/08, 2026-12-06]** Under the lens App gains `projects…` (Open, New, Save
  as, Recent in one menu; Save as disabled with its reason in the
  example project) before `keys`; the tool rows are Traffic/Logger
  `peek` (`close peek`) and, while a message view is open, `view: brief
  · raw · hex`, and Recast `tab…` (the tab menu, `recast.tab_menu`),
  all letter-less; at most six tool rows. Reason: the peek and the
  project actions had no mouse route at 80x24
  (`ux-loop/iter-03/roadmap.md` UX-03-02, UX-03-08).

## L12. Status line

- **Left: where you are.** With a rail: `Traffic › 11/20` (lens in bold
  accent, then the position). Without a rail the lens name is already in the
  context line's chip, so the left is the position: `11/20`; modal or tool
  states name themselves (`Space`, `Recast`, `Ritual #1`, a Map node).
  A tool with no position shows its state name (`Held`, `Recast`), never
  the same word as the intercept state.
  A tool with no lens shows `Tool › Pane` as in classic.
- **Middle:** `│ Intercept off` (`text_muted`) or `Intercept on · N pending`
  (`warn`, bold). These two and `N pending` never drop (rule 5 of §4). The
  listener is **not** shown (mocks 2, 3, 5 omit it; the rail shows it from
  150). `N pending` is a hit target (Go to Held). The Oracle indicator (K5)
  and project item keep their classic meaning and give-way (§4, V0).
- **Editor segment:** L9, after the middle segment.
- **Right: hints**, key in `key`, verb in `text`, ` · ` in `border`, each a
  hit target. Rules 1–6 of §4 apply unchanged (order per pane, kitty-only
  chords hidden, first deliverable chord of the chain, ≥2 blank cells before
  the first hint, per-state hints). Differences: **the pinned tail is
  `^P palette · Space menu`, `Space menu` rightmost [U0, pending decision 1]**;
  the `Space menu` hint shows the first deliverable *unshadowed* chord of
  the focused chain, so it reads `M-; menu` (was `F8 menu` in U0, L25 item 1)
  in an editor, a text field and in the panes where a local `Space` binding
  wins; tool-name hints are lowercase
  verbs as in the mocks (`^R recast`, `^I ritual`); and the peek hint is
  `v peek` / `v close peek`.
- **Order drawn [decided at the U6 merge, 2026-11-19]:** the pane's
  **primary action** (its first deliverable hint), `^G go to · F8 mode`,
  the pane's other hints in their order, `^Q quit`, then the pinned tail
  `^P palette · Space menu` (additions mock 3: `^Space cast · ^G go to ·
  F8 mode · F9 points · Esc back · Space menu`). The lens line has no `M-M
  menu`: the Space menu's Act group is that menu's verbs.
- **Give-way, first to go first** (each hint keeps its place while the
  others drop):
  1. the editor segment's detection, then the rest of it down to `1:1`
     plus a caveat (L9);
  2. `Lens ›` (the left becomes the position), and a tool with no lens its
     `› Pane`. A pane crumb always yields to a pinned hint: a place such
     as a plugin tab reads `◇ <Title>` without `› <Pane>` wherever the
     row cannot keep the crumb beside `^P palette · Space menu` (TV3
     review item 4; at 80 cells a plugin tab's line is `◇ <Title>`);
  3. `^Q quit` (leftover room only);
  4. the pane's hints from the lowest up to its third;
  5. `F8 mode`, then `^G go to`;
  6. the pane's second hint;
  7. **[U6 review] a hint is never drawn as a bare key** (a chord without
     its verb says nothing). When the row is then still too narrow for the
     primary action, a kept hint and the tail in full, the editor segment
     goes whole and the left segment shortens to its barest form (`›
     Pane` gone; a long position such as `Recast › login flow · 3 of 3`
     becomes the bare tool name `Recast`, a lens's state name the lens's,
     `Site map` → `Map`); the row is then the tail, any
     kept hint and the primary action only;
  8. `^P palette`, whole;
  9. the menu hint (`Space menu` / `M-; menu`), whole;
  10. a kept hint;
  11. the primary action, last of all.

  Never dropped: the position (or state name), the intercept state, `N
  pending`. Never shortened: a hint's verb. Kept hints: `v close peek`,
  and `Esc back` while an exchange pane has focus, opened or beside the
  list (mock 6, `nav.cancel` with its live chord; U5 review). **A peek
  hint is kept where the peek is the only way to read what it shows** (the
  Map under 100 cells: `v peek` outlasts `^P palette`; U8 review). **A
  pane may rank its own verbs with its primary action** (`Hint::lead`): they
  outlast `^G go to · F8 mode` (the Map's `a include` and `r run`; U8
  review). Built in
  `ui::status_bar::{hints, fit_hints, editor_segment, choose_layout}`
  (`ShownHint::{primary, kept, rank}`); the table test
  `the_status_line_gives_way_in_one_order` records the line at
  60/80/100/120/160 for the Traffic list, an opened exchange, a Recast
  request, Scope (a local `space`), a text field, Mark rows, the Apprentice
  window and the Apprentice lens, and asserts that no hint is bare. At 60
  cells, for example, Recast reads `Recast │ Intercept off  ^Space cast ·
  M-; menu` and an opened exchange `2/20 │ Intercept off  ^R recast · Esc
  back · M-; menu`.
- **Mode bars.** In a mode the mode's verb is the primary action and drops
  last. Mark rows (L22) reads `Space mark · Enter act · a all · c clear ·
  M-; menu · Esc leave` (the Space menu acts on the marked set; `space`
  marks there, so the menu hint names the alternate); `act`, `all` and
  `clear` give way from the right, then the label shortens (`Mark rows · 0
  marked` → `Mark rows · 0`), then `M-; menu` drops whole; `Space mark` and
  `Esc leave` stay. At 60 cells: `Mark rows · 0 │ Intercept off  Space mark
  · Esc leave`.
  Resize panes is unchanged. The Apprentice window's line is its own keys
  (apprentice.md §10), with no pinned tail; under the lens shell it ends
  `M-; menu` (unpinned, ranked last: it gives way before any of the
  window's keys, AP3 merge); `Alt+;` opens the Space menu over it.
- A toast replaces the hints, as in §5 (budget 44 cells measured against the
  new left segment; re-measure in U1). **[UX-01-06, 2026-12-02]** Under the
  lens shell a toast no longer replaces the three **anchor hints** (`^G go
  to · ^P palette · Space menu`): they stay, right-aligned and clickable,
  and the toast keeps its whole text (up to 48 cells, the width every
  built-in toast fits in) to their left; the other hints still
  give way to it, and below the room for both `Space menu` drops first.
  Reason: mouse reach, the anchors vanished exactly when a pointer user
  needed them (`ux-loop/iter-01/roadmap.md` UX-01-06).
  **[UX-02-03, 2026-12-02]** The anchors are a **fixed cluster in every
  non-modal state**, not only beside a toast: `^G go to · ^P palette ·
  Space menu`, right-aligned to the same cells whatever the left text,
  the tool hints, a toast, `A set`, `‹ back`, the progress indicator or
  the Apprentice window (where Space is text the slot reads `M-; menu`,
  padded to the same width). Everything else (tool hints, a window's own
  keys, a toast) is drawn to its left and gives way first; `F8 mode` ranks
  with the pane's highest hints from 80 columns (a kept hint such as `Esc
  back` still outlasts it). Below 64 columns the cluster is `^G go to`
  alone. A tool's own modal (Import scope rules, Rerun scan), a quick menu
  (Go to, Mode, Space) and the Go to id prompt keep their own keys and no
  cluster; under 64 columns the Apprentice window's keys have the row, and
  under 160 so do a waiting send's (`y approve · n deny · Esc hide = deny`:
  the fail-closed decision outranks the anchors). A toast
  keeps its whole text (UX-01-06): where it would be cut beside the full
  cluster, `Space menu` gives way, then `^P palette` (`^G go to` stays),
  only while that toast shows. At 80–99 columns the kept `Esc back` / `v close peek`
  give way to the cluster (the exchange line's `‹ back` stays clickable). `halt` in the status line is text only; the
  Apprentice window's `[ Halt ]` button on its edge is the click. Progress
  (`Recording the example session…`) is a muted indicator after the left
  segment, not a toast; `Scanning…` goes when the scan ends; a lens change
  drops a stale (non-error) toast; a toast that names where to go
  (`{findings.show} goes there`, `{recast.switch_to} shows it`) is a link
  that runs that action. Reason: a habitual click on the old palette cell
  halted the Apprentice, and hints vanished for seconds
  (`ux-loop/iter-02/roadmap.md` UX-02-03).
  **[UX-03-01, 2026-12-06]** A toast never moves an anchor: at 64
  columns and up the whole cluster keeps its cells under any toast, and the
  toast is **ellipsized** to the room the cluster leaves (at least 20
  cells; the middle segment gives way first), a link toast keeping its
  last clause (`· Alt+Shift+F goes there`) and ending in `↗`; a link whose
  key is unbound names the place in words (`goes to Ritual`). This replaces
  the UX-02-03 give-way and UX-01-06's whole-text rule above. A status-line
  button that took the cells of another key shown for at least 100 ms is
  dead for 600 ms (a press there runs nothing, no toast); the first frame,
  and keys on cells nothing clickable had, are live at once. Start-up notes
  (`Temporary · …`, `Example project · changes are not kept`) are a muted
  note on the left for 5 s, like progress, never a toast. Reason: a wrong
  action costs more than a cut toast (it sent rows to Recast and Ritual)
  (`ux-loop/iter-03/roadmap.md` UX-03-01).

## L13. Phase U: lens → today's tool

Nothing is merged yet and every `ToolId` stays reachable (rail, Space menu,
palette `Go to <Tool>`, `tab.next`/`tab.prev` in `ToolId::ALL` order, and the
existing go-to chords, which now resolve through this table).

| Lens or place | Phase U opens today's | Views |
|---|---|---|
| Traffic | Proxy › HTTP history; Logger; Proxy › WebSockets | `proxy`, `all`, `sockets` (one peek key in all three, keybindings §3.9) |
| Held | Proxy › Intercept (count = pending queue) | none |
| Map | Target | `sitemap`, `services`, `scope`, `creds`, `graph` (merge into one tree plus card is U8/U9) |
| Findings | Findings | its own |
| Signals | Oracle, Canary | `oracle`, `canary` (+ Oracle's own inner views) |
| Jobs | Tools | its own |
| Apprentice **[AP3]** | Apprentice (`ToolId::Apprentice`, appended last; placement `Bottom`: the rail's block above Proxy, not the Space menu's Go group) | `inbox`, `thread`, `activity`, `cage` (`apprentice.md` §7, §7.1) |
| Bench | Recast tabs, Ritual attacks, Scanner tasks | an item opens that tool on that tab |
| Space ▸ Act | Transmuter (`x`), Scry (`d`) | Phase U opens the tool; later they become sheets on a selection |
| Space ▸ App | Dashboard (event log), Extensions, Settings | |

`proxy.show_intercept` = Go to Held; `proxy.show_history` = Traffic ›
`proxy`; `proxy.show_websockets` = Traffic › `sockets`; `findings.show`,
`oast.show`, `canary.show`, `jobs.show`, `scanner.show`, `recast.switch_to`,
`settings.show` keep their chords. The Traffic rail count is the count of the
view in use (`proxy` 20, `all` 23 once casts are rows). A tool with no lens
(Dashboard, Transmuter, Scry, Extensions, Settings) has no active rail
row; its chip is shown (L7). **Reachability gaps** (Scanner issues with no
task on the bench; Recast/Ritual with an empty bench; the Dashboard task
pane) are listed under L17 item 3 (decided).

## L14. Sizes to check, and degrading

Every lens snapshot and the qa pass use these four, plus the minimum:

| Size | Form | What must hold |
|---|---|---|
| 60×16 | one column | usable; peek opens with a shortened body (`min(10, avail−5)`); Space menu 8 rows fits; below it the too-small state (§9) |
| 80×24 | one column | chrome 3 rows (5 with the peek); 21 rows closed (24 − 3: the acceptance's 20 history rows all fit, QA-1922), 10 with the peek; Recast 36/35 cells × 21 rows |
| 120×40 | two columns, list 57, exchange 62 | mock 2; preview request above response |
| 160×45 | three columns, rail 17, list 62, exchange 79 | mock 1; path ≥ 32 cells; no drawn column repeats one value |
| 200×60 | three columns, exchange 119 | list stays 62; the exchange gets the room; also `color = "none"` and 16 colours for every new surface |

## L15. Glyph table (new to the vocabulary)

| Glyph | Meaning | Plain fallback |
|---|---|---|
| `━` focused rule | a focused pane's header rule (existing thick vocabulary) | n/a |
| `┄` | dashed rule between a stacked request and response inside one pane | `-` |
| `▀` | the minimap cell, two list slices (upper = fg, lower = bg) | minimap not drawn |
| `▏▎▍▌▋▊▉█` | size-bar steps (8 per cell, 4 cells = 32 steps) | `#`, one per started eighth-run of a cell (bar of 4 cells = up to `####`) |
| `▄` | the Map's status bar, one cell per status class (reserved for U8) | the worst class in text (`4xx`) |
| `▎` | change mark (later merge), `warn` | `*` |

Single-width in common fonts, no emoji, no Nerd Font icons. **Fallback
trigger** (Linux console `TERM=linux` has no eighth blocks or `┄`; a non-UTF-8
locale has none of them): see L17 item 4 (decided). **Built [U3]:**
`[ui] glyphs = "auto" | "unicode" | "plain"` (`shell/glyphs.rs` holds the
glyphs and their fallbacks; resolved onto the theme like the shell). `auto`
reads `TERM` and the first set of `LC_ALL`, `LC_CTYPE`, `LANG`; no locale set
counts as UTF-8.

## L16. The Map (proposed, not specified)

The Map lens (brief §12, mocks 9 to 12; U8/U9) merges Site map, Services and
Graph into one tree plus a node card, with `Req`/`Status`/`Sev.` columns, the
minimap and unseen rows. It is **a proposal the user is still reviewing**;
it is gated on the user's go after U7 and is not specified here. Until then
the Map lens opens Target's five views as listed in L13. Reserved: the `▄`
glyph and the `Map:` rows of the brief's token table.

## L17. Decisions [U0] and open items

Settled by U0 (each also tagged where it appears):

1. **Editor status:** the status line, focused editor only; the rule's meta
   stays size plus a `!` for an unfocused caveat (L9).
2. **List focus cue in 16 colours and `none`:** a reverse bar is the focus
   cue; an unfocused list's selected row keeps only `▸` (L6). The rail's `▸`
   is `accent` only while the rail has focus.
3. **Space menu chord in text-entry contexts:** ~~`F8` (fallback `Alt+;`)~~
   **[Q0: `F8` is now the mode menu; `Alt+;` is the chord, L25 item 1]**;
   bare `Space` in non-text contexts; the `Space menu` hint shows the first
   unshadowed chord (L11, `keybindings.md` §3.9).
4. **Peek key (user-confirmed):** `v`, not `p` (`logger.pause_toggle`, `oast.filter.payload`
   and `target.urls.prev_new` keep `p`); the same chord in `proxy`, `all` and
   `sockets` (`keybindings.md` §3.9). The mocks' `p peek` reads `v peek`.
5. The separator is the splitter; rail arrows open at once; the proxy block
   opens Held, never toggles intercept; the listener leaves the status
   line; the minimap low-colour rules; the context-line give-way order.

### Decided by the user (2026-11-18)

The user confirmed the peek key `v` and every recommendation below; each
*Recommendation* is now the decision. `[ui] glyphs` (item 4) lands with U3,
when the first glyphs that need a fallback are drawn (U1 was already under
way).

1. **Pinned hint tail.** The brief pins `Space menu` last and says the
   palette "keeps its chord"; the mocks show no `^P palette` hint, but §4
   rule 1 pins it and it is the only route to unbound actions.
   *Recommendation:* pin both, `^P palette · Space menu`, and add a Find row
   `p palette` to the menu (the leader context is separate from `p` peek).
   L12 is written that way.
2. **Peek at 100 columns and up.** From 100 cells the exchange column
   already previews, yet the brief says the peek's request and response sit
   side by side from 110 cells, which no one-column peek can reach.
   *Recommendation:* the peek exists in the one-column form only and the
   side-by-side rule is kept as a function of the peek's own width (dormant
   until a layout makes it reachable); at 100+ `v` focuses the exchange
   column.
3. **Reachability.** Scanner issues have no lens (Scanner is bench items
   only, so with no scan task there is no row to click); Recast and Ritual
   have none with an empty bench; the Dashboard's task pane is not in the
   brief's App row. All stay reachable by palette and chords.
   *Recommendation:* Jobs gets a view `scans` (Scanner tasks and issues)
   next to `tools`; Space ▸ Go gets two quiet rows `c` recast, `n` ritual
   (a blank tab); App gets `l` events (opens Dashboard whole).
4. **Plain-glyph trigger.** No glyph fallback exists today. *Recommendation:*
   `[ui] glyphs = "auto" | "unicode" | "plain"` (auto = plain on
   `TERM=linux` or a non-UTF-8 locale), added in U1 with the shell key.
5. **Listener address** is shown nowhere under 150 columns (the brief's mocks
   drop it). *Recommendation:* accept; the Held lens's context line shows
   `proxy 127.0.0.1:8080` and the walkthrough and empty states still name it.
6. **Read-only editors count as text-entry** today, so bare `Space` does not
   open the menu from a focused response or brief pane (`Alt+;` does, Q0).
   *Recommendation:* accept for U6; reconsider with `?` and `/`, which share
   the same stop, as one separate change.

---

# Part 1b: Phase Q additions (user brief `docs/design/lens-shell-additions.md`, 2026-11-18) [Q0]

Spec only; nothing here is built. The brief is authoritative, including its
mocks (the exact grids; this part names what the grids cannot show: the
highlighted letters, the states, the keys). Recast's action bar, groups and
Cast Settings are in `recast.md` §A–§D (Phase Q); the scanner rerun is `menu-layout.md`
§5.1; the tour is `tour.md`; the keys and collisions are `keybindings.md`
§3.10 and C34 onwards. Quick menus and the two modes work in **both**
shells; the action bar, Cast Settings and attempts strip are lens-shell only
(they need frameless panes and the context line).

## L18. The header correction: a header never repeats the bytes under it [Q0]

The shell brief's mocks drew `Response · 200 OK · …` over a first line that
reads `HTTP/1.1 200 OK`. The rule, normative from now on:

1. **A message pane's rule** carries its name, the message size and, for a
   response, the time: `Request · 276 B`, `Response · 194 B · 2 ms`.
2. **Status in the rule only while the status line is not on screen**: the
   `render` view always; the `raw`, `brief` and `hex` views only while the
   pane is scrolled past line 1. Then `Response · 201 Created · 194 B ·
   2 ms` (status in its `http.status_*` colour, bold; reason drops first,
   L5). The moment line 1 is visible again the status leaves the rule.
3. **Things that are not bytes stay in the rule**: `✗ Failed`, `✗ Timed
   out`, `↻ Sending · Esc cancels`, `truncated`, `N redirects`
   (Recast, as built).
4. **The exchange header** (the exchange column's context line, the peek's
   rule, the Map card's preview rule) is `#id · source · time of day`, e.g.
   `#11 · proxy · 13:46:10`. Size and time of the response sit on the
   **right of the peek's rule**, or on the response rule; the exchange
   column's line has neither (L7).
5. **Recast's context line keeps** the item, the target and the **attempts
   with their statuses** (the strip compares attempts, so it stays).
6. The classic shell is untouched: its titles keep today's text until U7.

**What the built code draws differently today, and who fixes it** (checked
at `c20511d0`; lens only, because classic must not change):

| Surface | Draws today | Reads after | Fixed by |
|---|---|---|---|
| Recast response rule (`tools/recast/render.rs` `status_line`, right-aligned in the rule) | `Response ─── 200 OK · 97 B · 87 ms` | `Response · 97 B · 87 ms`; status only in `render` / scrolled; `✗ Failed`, `↻ Sending`, `truncated`, `N redirects` stay | **U4** (rules) |
| Proxy message rule (`tools/proxy/render.rs` `message_title`) | `Response · 200 · 101 B · 45ms` | `Response · 101 B · 45 ms` | **U4** |
| Logger and Target message rules (same function shape) | same | same | **U4** |
| Deck pane titles (`tools/deck.rs`: Findings, Target) | `Request · 69 B │ Response · 200 · 89 B` | `… Response · 89 B` | **U4** |
| Recast context line, right edge (U2) | the history position `3/3` | the attempts strip `attempts 1 200  2 200  3 201`; `3/3` is its active item | **Q2** (the status leaves the rule in U4 but stays on line 1, so nothing is lost in between) |
| Peek rule (L8, not built) | spec text `#11 POST … ── 201 Created · 193 B · 0 ms` | `#11 · proxy · 13:46:10 ─── 193 B · 0 ms` | **U4** (built to this) |
| Exchange column line (L7, not built) | spec text `#id METHOD path … status reason · size · time` | `#id · source · time of day` | **U5** (built to this) |
| Map card preview rule (U9) | brief §12 | same exchange header | **U9** |
| Status line left segment, list `Status` column, request line | unchanged | unchanged | n/a |

**Built [U4]** (lens only; classic titles unchanged): the Proxy and Logger
message rules (`tools::peek::rule_titles` / `message_rule`, the status
painted in its class colour by `paint_status`), Target's site-map message
titles and their deck titles, Recast's response rule (a settled response:
`Response · 97 B · 87 ms`, `truncated` and `N redirects` kept, the status in
`render` or scrolled; sending and failure still right-aligned as before),
and the peek rule. Findings deck titles carried no status already.

Where the status is still seen: line 1 of the response (raw, brief, hex),
the list's `Status` column, the attempts strip, and the rule while it is
off screen. A snapshot per view (`raw` top, `raw` scrolled, `render`,
`brief`) pins the rule.

## L19. Quick menus: the component [Q0]

A **quick menu** is an overlay for "go somewhere, then act with one more
key". Three use it: the navigation menu (L20), the mode menu (L21) and the
Space menu (L24); the tutorial map (`tour.md` §5.6) is a card of the same family.

- **Anatomy.** `surface` ground; a thick frame `┏━┓┃┗┛` in `border_focus`;
  the title in the top edge, bold `accent` (` Go to `, ` Mode `, ` Space `);
  one row per item: a name, an optional muted description, a live count or
  state right-aligned, the direct chord (muted) at the far right. The
  screen underneath dims and draws unfocused, as under any modal overlay
  (§3 R3). Size: the widest row plus 2 cells of padding each side and the
  frame, at least 40, at most `W − 4`. Placement: centred horizontally,
  vertical centre at row `⌊0.42·H⌋` (mock 1: 12 rows from row 4; mock 2: 9
  rows from row 6, at 24 rows), clamped to rows 1..H−2. Rows that do not
  fit scroll, selection first.
- **One highlighted letter per row**, inside the name: `accent`, bold,
  underlined (so it survives `color = "none"`: bold + underline; 16
  colours: `c16(accent)` bold underline). Which occurrence: in the first
  word that holds the key (earlier words first, so the cue sits at the
  name's head: `Recast, new item` → the `r` of `Recast`), that word's first
  letter when it equals the key, else the key's first occurrence in it; the
  match is case-insensitive [Q1 review]. **A key that is not a letter of the name**
  (a symbol, or a rebound letter) is drawn *before* the name as its own
  cell, same style (`, Settings`, `/ Filter`), so a rebind never leaves a
  row with no visible key. A row with no key draws no highlight.
- **Keys.** The row's letter (or digit) runs it at once and closes the menu;
  `↑ ↓ Tab Shift+Tab Home End` move the selection (in two columns `← →`
  jump columns; `Tab` reads column 1 then column 2); `Enter` runs the
  selected row; `Esc` closes; the opening chord closes it too; another quick
  menu's chord swaps to that menu. Vim keys are **not** movement here
  (`h` is Held, `j` is Jobs). Any key bound to nothing is ignored (no
  fall-through to the pane underneath); deliberate global chords (`Ctrl+Q`,
  the palette, help) still work and replace the menu.
- **Mouse.** A click runs a row (press, as menu rows). Hover is `hovered()`
  (underline in 16 colours and `none`). A click outside closes and is
  swallowed. Right-click closes. The wheel moves the selection.
- **Selection cue.** The selected row is `selected()` (`selection`
  background, bold) with `▸` in `text` bold, not `accent` (the letter is
  the menu's only accent mark; L6). 16 colours and `none`: reverse + bold +
  `▸`. A disabled row is `text_disabled`, its letter plain-underlined, its
  reason replacing the description (`none`: the reason is the cue); Enter
  or a click on it toasts the reason and closes nothing.
- **Opens in every context, text entry included** (that is what bare `Space`
  cannot do): the chords pass the text-entry stop like any global chord.
  The editor under the menu keeps its caret and selection and changes no
  byte; `Esc` returns focus where it was. Not available while the palette,
  help, a dialog, the walkthrough or the project picker is open. Over the
  Apprentice window they stack above it like the palette does
  (`apprentice.md` §3.3: nothing hides or denies until a row *navigates
  away*; a row that leaves the window hides it with its usual `Window
  hidden · 1 pending send denied` toast; `a` Apprentice does not).
- **Every row is an `Action`** (palette-listed). Letters live in the menu's
  **own keymap context** (`[go_menu]`, `[mode_menu]`, `[leader]`): the row's
  action id bound to a letter inside that context, so a letter is
  rebindable in `keymap.toml`, appears in help (a `Go to menu` section) and
  in the palette's chord column as `^G t`. Letters are unique inside a menu
  (a test lints it; a user duplicate warns and the later row loses its
  letter).
- **Status line while open:** `Go to │ Intercept off      letter go · Enter go
  · Esc close` (mock 1); `Mode │ Intercept off      letter enter · Esc close`
  (mock 2); Space: `Space │ …  letter run · Esc close`. The left segment
  names the menu; `Esc close` is clickable. Under the lens shell the left
  segment names the lens first, as under every other overlay (QA-2100's
  rule): `Traffic › Go to │ …`, `Traffic › Mode │ …`, `Traffic › Space │ …`
  (where only one name fits, the menu's; the classic shell keeps the forms
  above).
- **Tokens (brief §7, all exist):** `surface`, `border_focus`, `accent`,
  `text`, `text_muted`, `text_disabled`, `selection`/`selection_fg` via
  `selected()`, `hover` via `hovered()`. No new colour. Contrast of
  `accent` on `selection` is 4.4 dark (theme §5.1); the letter is bold and
  underlined, so it is not colour-only; a snapshot pins light and dark.

**Second-level letters (user request 2026-11-20).** A place a quick menu
leads to may continue with **visible letters of its own**: after ` Go to `
› Settings the focus lands on the Sections list and each section's letter is
drawn there exactly as a quick-menu row's (inside the name, `accent` bold
underlined, a key that is not a letter of the name drawn before it, the same
drawing function), so `ctrl+g e m` opens Settings › Mouse with its settings
focused. Rules: the letters live in the place's own keymap context
(`[settings_sections]`, one action per row, palette-listed, rebindable, in
help); they are drawn **only while they are live** (the list focused; in the
fields, a text field or under an overlay they are plain, so a visible letter
never lies); the place's own keys win (`j k g G / .` of `[list]`, so no
section takes them, and a user letter shadowed by them draws nothing); and
this is **never an invisible sequence**: every key of the chain is drawn on
screen before it is pressed. Settings is the first such place; another needs
its own spec line.

## L20. The navigation menu (` Go to `) [Q0]

`shell.go_menu` (palette: `Open navigation menu`): **`ctrl+g` and
`ctrl+shift+g`**, `[global]`. Two columns, as mock 1.

| Left column: `Lenses` | Key | Right column: `Tools and pages` | Key |
|---|---|---|---|
| Traffic `23` | `t` | Recast | `r` |
| Held `0` | `h` | Ritual **[Q0 addition]** | `i` |
| Map `1` | `m` | Transmuter | `u` |
| Findings `0` | `f` | Scry | `c` |
| Signals `0` | `s` | Settings | `e` |
| Jobs `0` | `j` | Extensions | `x` |
| Apprentice `2` | `a` | **Bench** (heading), items `1`–`9` | `1`–`9` |

- **Rows are existing or new `Action`s:** `lens.traffic`, `lens.held`,
  `lens.map`, `findings.show` (Findings keeps its one palette title; it
  **loses its `ctrl+shift+g` chord**, `keybindings.md` §3.10, and its letter
  is `f`), `lens.signals`, `lens.jobs`, `apprentice.show`, `recast.switch_to`
  and Ritual's `tab.select.4` (go to the tool and keep its tabs, active tab,
  cursor and view; with no tab it shows its empty state, which names
  `{recast.tab_new}` / `{ritual.tab_new}`; a blank item is only ever made by
  those or the palette's `recast.go_new` / `ritual.go_new`, user decision
  2026-11-27; **nothing is
  sent**), the existing `Go to <tool>` actions for Transmuter, Scry,
  Extensions, `settings.show`, and `bench.open.1`…`bench.open.9` (rebindable
  like `tab.select.N`, palette `Go to bench item 1`). Every letter is inside
  its name (first occurrence: `Transmuter` → `u`, `Settings` → `e`,
  `Extensions` → `x`).
- **`v HEXE's browser` (playtest B4).** One more row in the right column,
  before Settings: `browser.launch` (its confirm dialog follows;
  `browser.md`). It is **the one lettered row of the Tools column whose
  letter is not inside its name**: the action has no chord of its own
  (`keybindings.md` §3.11 leaves it to the user's keymap pass), so the menu
  is its visible way in, and `v` is provisional and draws as a leading key
  cell (L19) like the `Learn` rows below. Every other row of that column
  keeps the "letter inside the name" rule above.
- **Counts** are live from state and read in `render` from values the rail
  already keeps (no query): Traffic = the count of the Traffic view in use,
  Held = pending, Map = hosts, Findings = findings, Signals = unseen hits,
  Jobs = running jobs and scans, Apprentice = handoffs waiting for the
  user. `N+` when capped. A zero is `text_disabled`; names `text`. A count
  not known yet (no project, the first count in flight) reads `–` in
  `text_disabled`, never blank [Q1 review].
- **Bench rows** (L10 order: Recast, Ritual, Scanner) list under the
  `Bench` heading: a digit first (the digit is the highlighted key, same
  style), the tool's name, its item count as on the rail. `1`–`3` open the
  three tools and create nothing; `4`–`9` keep their ids and keys and
  answer `No bench item N`. The Scanner row opens **Jobs › `scans`**
  (L25 item 3).
- **The `Learn` block [Q6-spec, 2026-11-18].** Below the lens rows (left column,
  after a blank row and a muted `Learn` heading), three rows, each an `Action`
  that is also in the palette: `Start the tutorial` (`tutorial.start`; opens the
  tutorial map when progress exists), `Practice tasks` (`tutorial.practice`) and
  `Open example project` (`project.example`, which starts the demo shop;
  `tour.md` §4.1). They exist in both shells and are hidden by nothing but the
  classic-shell rule of `tour.md` §3.3. Their menu letters are **not chosen
  here**: they are part of the keymap layout the user decides in one pass
  (`keybindings.md` §3.11); until then a row draws as a leading key cell like any
  letter that is not inside its name (L19), and the uniqueness lint (guard test 8)
  covers it. At 60×16 the block gives way first (it is the menu's last rows).
- **Classic shell: the same menu lists the tools** in the left column
  (`Tabs`; not `Tools`, which is one of its rows [Q1 review]): Dashboard `d`, Proxy `p`, Logger `g`, Target `t`, Scanner `s`,
  Findings `f`, Oracle `o`, Canary `n`, Tools `l` (each its `Go to <Tool>`
  action, with a count where there is one). The right column is unchanged
  except that the `Bench` block is absent (classic has no bench). Letters
  are unique in the menu (a test lints it) and live in the same `[go_menu]`
  context; a row whose action does not exist in a shell is not drawn there.
- **Opening it.** From a list, from inside a request editor and from the
  Apprentice prompt (acceptance 1). Without the kitty protocol a terminal
  delivers `ctrl+shift+g` as `ctrl+g`, which is bound to the **same**
  action, so nothing wrong can happen (L25 item 4 records the history of the
  chord). `ctrl+g` is listed first so the status hint reads `^G go to` on
  every terminal; help lists both.
- **Hint.** `^G go to` joins the status-line hints right after the pane's two
  highest hints (it teaches the menu; `^P palette` and `Space menu` stay
  pinned); it gives way before them, after the tool hints below it.

## L21. The mode menu (` Mode `) [Q0]

`shell.mode_menu` (`Open mode menu`): **`f8`**, `[global]` (L25 item 1).
One column: a name, a few words saying what the mode does, the direct chord
at the right (mock 2).

| Row | Key | Description | Direct chord | Disabled when |
|---|---|---|---|---|
| Insertion points | `i` | show where a payload can go | `F9` | no request pane or request row selected (`select a request first`) |
| Mark rows | `m` | pick several, act on all | none | the list takes no marks (`this list has no marks`, L22) |
| Resize panes | `r` | arrows move the split | none | one pane only (`one pane here`) |
| Intercept | `t` | hold requests · now off / on | `^T` | never (it is a switch, not a mode) |

- Actions: `insertion.toggle` (existing), `mode.mark_rows` and `mode.resize`
  (new; palette `Mode: mark rows`, `Mode: resize panes`),
  `proxy.intercept_toggle` (existing; the description shows the live state,
  `warn` + bold when on). The foot of the menu reads `Esc leaves any mode`.
- **A mode names itself in the status line while active** (left segment):
  `Insertion points · 4 found`, `Mark rows · 3 marked`, `Resize panes ·
  list ↔ exchange`; bold `accent` like a lens name (a mode is not a
  warning); a click on it opens the mode menu. **`Esc` leaves any mode**
  (after the ordinary ladder: a dropdown or menu above the mode closes
  first).
- **One mode at a time.** Choosing another mode's row leaves the current
  one first; choosing the active one's row leaves it. The active mode's row
  is marked `● on` (`none`: the word `on`). `f9` still goes straight to
  insertion points (toggle).
- A mode swaps its own keymap context in innermost (`[insertion]` today,
  `[mark_rows]`, `[resize]`), exactly as `AppState::chain()` does for
  insertion: text-entry contexts are swapped out so bare keys drive the mode;
  chords, `?` and the quick menus still work. The Space menu is refused in
  insertion and resize modes (a modal of their own) and allowed in Mark rows
  (L22).

## L22. Mark rows (mode) [Q0]

A list mode: `space` marks rows; an action then applies to all of them.

- **Which lists take marks first:** (1) **Traffic** (`proxy` and `all`;
  rows are requests), (2) the **Recast bench** (rows are items; marking is
  how a group is made, `recast.md` §B), (3) **scan tasks** (Jobs › `scans`
  and the bench's scan rows). Any other list refuses: the mode row is
  disabled with `this list has no marks`; `Target › urls` keeps its own
  `space` mark (`target.urls.mark`) and is not part of the mode.
- **Keys** (`[mark_rows]`, innermost; not text-entry): `space` toggles the
  row under the cursor (the cursor then moves down one, so a run of rows is
  `space space space`), `a` marks every row shown (cap 500, over it a
  toast), `c` clears marks, `Enter` / `.` open **Act on N marked** (the
  list's context menu with the marked set as its target), `Esc` leaves
  (marks are dropped). Movement keys fall through to the list. The local
  `space` bindings (`target.rule.toggle`, `target.urls.mark`,
  `settings.toggle`, `canary.toggle_active`) are not reached because those
  lists never enter the mode. **The Space menu inside the mode** is
  `Alt+;` or its status hint; its `Act on` group then reads `Act on 3
  marked` (rows that cannot take several are disabled `acts on one row`).
- **Mouse.** A click toggles the row's mark (and moves the cursor);
  `Shift+click` marks the range from the last marked row; the status line's
  `Mark rows · 3 marked` opens `Act on 3 marked`; its `Esc leave` hint
  leaves. Hover as any list row.
- **Acting.** While marks exist the list's actions apply to the marked set,
  not the cursor row, and say so in their labels and confirms (`Delete 12
  requests?`, `Send 3 to Recast`). First set: Traffic: Send to Recast
  (opens N tabs, **sends nothing**; over 9 it asks first), Send to
  Scry (exactly 2), Delete (confirm, Cancel default), Highlight, Copy
  as URLs. Bench: `Group…` (new group or add to one, in bench order), Close
  (the unsent-edits confirm lists them). Scan tasks: Rerun (one scope check
  per task, a confirm `Rerun 3 scans?`), Cancel running, Clear finished. An
  action that cannot take many is disabled with `acts on one row`. When an
  action runs, the mode ends and the marks go. **A confirm waits [Q1
  review, QA-1721]:** the marks stay while its dialog is open; Cancel
  leaves the mode and the marked set exactly as they were, a confirm uses
  them. **Marks under a changed filter [QA-1726]:** a filter change keeps
  every mark, also on rows the new filter hides; the Delete dialog says so
  in its title (`Delete 5 requests? · 2 are hidden by the filter`, exact
  when the whole filtered set is loaded, else `· 2 may be hidden by the
  filter`: marks made under another filter that are not among the rows
  loaded now) and deletes every marked row, the number in the title.
- **How marked rows look.** A `+` in the marker's second cell (where the
  highlight `●` / comment `*` goes; those return when the mode ends), the
  `#` bold. truecolor / 256: `+` in `info`, bold. 16 colours: `+` bold in
  the default foreground. **`none`**: `+` bold. The glyph is the cue in
  every mode (the same `+` as a marked insertion point); the status line
  carries the count. Marked rows never use the `selection` band (it is the
  cursor's).

## L23. Resize panes (mode) [Q0]

The transient mode the design audit proposed (enter, arrows resize the
focused split, `Esc` leaves).

- **Keys** (`[resize]`): `← → ↑ ↓` (and `h l k j`) move the **active
  gutter** by 2 cells (`Shift` + arrow: 8); only the active gutter's axis
  acts; `Tab` / `Shift+Tab` pick the next boundary when the tool has more
  than one (Proxy: list↔detail, request↔response); `o` turns the split (the
  same as `layout.split_toggle`); `0` resets the active boundary to its
  default; `Esc` leaves. The first active gutter is the one beside the
  focused pane (trailing side first).
- **What it shows.** The active gutter is drawn heavy (`┃` vertical, `━`
  horizontal) in `border_focus`; the others as usual (the heavy glyph is
  the non-colour cue). Status: `Resize panes · list ↔ exchange 48/52 %`,
  hint `←→ move · Tab next split · O turn · 0 reset · Esc done`. At the
  minimum (L2: list ≥ 44, exchange ≥ 36; `MIN_PANE_COLS/ROWS`) the status
  adds `at minimum`; nothing else happens. As built [U5 review]: a move
  that leaves the split's ratio unchanged sets it (`Resize panes · 44/56 %
  · at minimum`); the next move that changes it, or another key, clears
  it.
- **Persistence.** The ratio is applied live; one `[layout.<tool>]` write
  (the J5 writer) happens when the mode ends, not per keypress.
- **Mouse.** Dragging a gutter always works (mode or not); inside the mode a
  click on a gutter makes it the active one; the status line's `Esc done`
  hint leaves.
- **The chords stay.** `Shift+F11` / `Ctrl+F11` / `Ctrl+Shift+F11` keep
  working as direct shortcuts on the same `resize_focused_split` /
  `toggle_split` hooks; the mode is the discoverable route (mode menu,
  palette). The audit's open product call is answered "both"; no chord
  moves.

## L24. The Space menu, redrawn the same way [Q0]

The Space menu (L11) stays the full map: four groups (Go, Act on, Find,
App), `[leader]` context, anchored above the status line. It now **draws its
rows as the quick menus do**: the letter highlighted *inside the name*
(`accent`, bold, underline), not a `key` cell beside it; the symbol keys
(`/ ; . ,` `?` `:`) sit before the name (L19 rule); `▸` is `text` bold; group
titles `text_muted`; counts `text_muted` (a zero `text_disabled`). Frame,
title, dimming and keys as L19; it still opens above the status line at
`min(W, 100)`.

Letters (rebindable in `[leader]`) are **unchanged from L11 / L17**, plus
`a` Apprentice (`apprentice.show`) under Go and `l` events under App. The
two menus differ on purpose in these places:

| Destination | Navigation menu | Space menu | Why |
|---|---|---|---|
| Signals | `s` | `o` | Space's Act `s` is "scan points…"; its Go letters are mock 7's |
| Settings | `e` | `,` | `,` is the settings convention; `e` is a letter of the name |
| Recast | `r` Recast (Go) | `r` Send to Recast (Act) | different actions on purpose |
| Transmuter | `u` (Go) | `x` transmute… (Act) | Act `x` acts on the selection |
| Scry | `c` (Go) | `d` compare with… (Act) | same |

A user who wants one vocabulary rebinds either context; the defaults stay as
the two briefs gave them (L25 item 2).

## L25. Decisions [Q0] and open items

Settled by Q0 (one line, reason):

1. **`F8` is the mode menu; the Space menu keeps bare `Space` and `Alt+;`.**
   The brief's acceptance 4 (`f8` then `i`) is explicit and newer than U0's
   `F8` for the Space menu; `Ctrl+G` now covers the "go anywhere from a text
   field" need that justified `F8`, and `Alt+;` (U0's own fallback) keeps the
   full map reachable in text entry, plus the clickable `Space menu` hint.
   The pinned hint in an editor reads `M-; menu`; mock 3's status line shows
   the non-text form `Space menu`. `docs/ux/cauldron.md` still proposes `F8`
   for `cauldron.view_cycle` and must move it (`shift+f8`) before the
   N-items build (C35). **This contradicts a U0 decision the user
   confirmed; it is listed in the Q0 report as needing the user.**
2. **Letters differ between the two menus** (table in L24): each menu stays
   consistent with its own brief; rebinding unifies them.
3. **Mock 4's `Bench  scans · 3 tasks` reads `Jobs  tools  scans · 3 tasks`.**
   The user confirmed (L17 decided item 3) that scan tasks and issues are a
   Jobs view `scans`; `Bench` is not a lens. The chip is ` Jobs `, the
   switcher `tools  scans` (the mock draws only the active view, the
   collapsed form), the crumb `3 tasks`, `1 running` right-aligned; the rail's
   bench still lists the tasks and opens this view.
4. **`ctrl+g`.** The 2026-11-08 "no leader" removal took out a `Ctrl+G`
   *sequence prefix* (the old `[keymap] leader = "ctrl+g"` option is still
   read and ignored). The user now asks for `ctrl+g` as one visible chord
   (not a prefix: the menu shows every letter). It is also the legacy
   collapse of `ctrl+shift+g`, i.e. of the **same** action, so the rule that a
   collapse must not land on another action (C3, C16) holds; `alt+g` stays
   `insertion.toggle`'s fallback. Zellij takes `Ctrl+G` (its lock key) and
   some IDE terminals may: `ctrl+shift+g`, the palette and rebinding remain.
5. **`[ + New ]` and the context line's `+` both stay** (`recast.tab_new`):
   the bar's rightmost button gives way first, and the `+` keeps a mouse path
   when it has gone.
6. **`space` in Mark rows marks.** The mode exists only on lists that take
   marks, none of which binds `space` locally, so no local binding is lost;
   the Space menu inside the mode is `Alt+;`.
7. **Keys** for Cast Settings, Edit decoded, Transmute…, Copy decoded, Rerun
   and the group cast: `keybindings.md` §3.10.
8. **Brief vs code:** the brief says `f8` is free (U0 reserved it, unbound
   in the keymap); task rows keep the request **bytes** with the history id
   when there is one (`docs/design/scan-tasks.md` §2), not "by history id"
   alone; the Ritual row in the navigation table is **added** (Ritual has no
   other route with an empty bench, L17 item 3).

Open (the spec assumes the recommendation): the Q0 report's "Needs the
user's decision": the `F8` change, keeping `ctrl+shift+r` at U7, and the
palette row `tour.start` while `[tutorial] enabled = false` (`tour.md`).
**[Q6-spec, 2026-11-18] Superseded:** the action is `tutorial.start`, the
setting is `[tutorial] mode = "full" | "tips" | "off"`, and the palette row is
**never disabled**: `off` removes only what appears by itself (`tour.md` §3.3).
The default chords of every action named in L18–L25 are provisional, awaiting
the user's keymap layout decision (`keybindings.md` §3.11).

**As built (Q1).** Ids and provisional keys exactly as L20–L23 and
`keybindings.md` §3.10 (`shell.go_menu` `ctrl+g`/`ctrl+shift+g`,
`shell.mode_menu` `f8`, `[go_menu]`, `[mode_menu]`, `[mark_rows]`,
`[resize]`; `resize.*_far` are the `Shift` + arrow steps, `quick_menu.column_*`
the `←` `→` column jumps). Differences: the Apprentice row ran
`apprentice.toggle` (the window) until AP3; since the AP3 merge it runs
`apprentice.show` (Go to Apprentice, the lens) in both the navigation menu and
the Space menu (`a` in `[go_menu]` and `[leader]`), and from over the window it
zooms to the lens; the window stays on `apprentice.toggle`; the bench lists Recast tabs then Ritual attacks
(scan tasks join with the U5 bench); the `Learn` block is not drawn until Q6/Q7
build its actions; the navigation menu's lens counts read the tools' own
counts (Traffic = rows logged, Held = pending, Map = requested hosts, Findings,
Signals = unseen OAST hits, Jobs = queued or running jobs, Apprentice = handoffs
waiting) rather than the rail (U5); Mark rows is on Proxy HTTP history (the
Logger, the Recast bench and scan tasks follow with their own items; `Shift` +
click range marking is not built); Act on N marked offers Highlight, Copy N
URLs and Delete; Resize panes shows `split k of n · 48/52 %` (the split's
position in the tool's area) without pane names. **Under the lens since U4**
the Traffic list (Proxy history, the Logger) fills the body and the peek
keeps its size, so neither is a split: the mode row is disabled (`one pane
here · open the exchange`, with the peek open `the peek keeps its size ·
open the exchange`; the palette route toasts the same) and Mark rows stays
on; in an opened exchange Resize panes moves request │ response, laid out
over the whole body, and the hidden list/detail ratio never moves (the
`Shift+F11` chords neither). The `^G go to` / `F8 mode`
status hints of L20 and §3.10.5 are not added yet (they would re-record every
status line; U7 re-records the snapshots); insertion mode keeps its own status
row.

**As built (U6).** The Space menu is `QuickKind::Space` on the Q1 component
(`[leader]`, `Context::Leader`, help section `Space menu`), opened by
`leader.open` (palette `Open Space menu`; the id of keybindings §3.9). It
opens in **both shells** (under classic only the alternate and bare `space`
open it, no hint). **[QA-2105, 2026-11-20]** The rows follow the shell
like the navigation menu's (L20 "Classic shell"): under classic the Go group
lists the tabs (Dashboard `l`, Proxy `o`, Logger `u`, Target `t`, Scanner
`s`, Findings `f`, Oracle `a`, Canary `n`, Tools `j`; provisional, a letter
shared only with a lens-only row) and App has no `bench` and no `event log`
(the Go group has the Dashboard); Act and Find are the same in both shells.
No lens name and no lens-only row is drawn under classic. Drawn as mock 7: column 0, `min(W, 100)`
wide, a top edge `━ Space ━…` only (no side or bottom frame, as the mock;
L24's "frame as L19" read as the edge), `surface`, the screen dimmed, four
equal columns (content at `2, 22, 42, 62` at 80 cells; the mock's hand-drawn
grid has `2, 21, 42, 63`), counts end two cells before the column edge, a
disabled row's reason where the count goes (ellipsized, dropped below four
cells; `Enter` or a click toasts it). Rows and **provisional** letters:
Go `t h m f s j a` (the navigation menu's, orchestrator decision; Apprentice
opens the window until AP3; so Signals is `s`, not mock 7's `o`); Act `r`
recast, `i` ritual, `c` scan points… (`insertion.toggle`, was `s`), `d`
compare with…, `x` transmute…, `y` copy as… (`act.copy_as`: the copy rows
of the selection's menu as a small menu), `k` make a finding
(`findings.create_from`); Find `/` filter, `;` search bodies
(`find.search_bodies`: the Traffic filter with `HistoryQuery::search_bodies`,
the prompt reads `/ bodies: …`), `.` pivot, `g` go to id… (`find.go_to_id`),
`p` palette (L17 item 1); App `b` bench (`shell.bench`: focuses the rail's
bench, below 150 cells the navigation menu), `l` event log (Dashboard), `e`
extensions, `,` settings, `?` keys, `q` quit. Height 1 + 1 + 7 rows. The L17
quiet rows `c` recast / `n` ritual are **not** drawn (re-checked at the U6
merge): the navigation menu already has them (`Recast` /
`Ritual`, `^G r` / `^G i`), `c` is scan points here, and the Go
column is full at seven rows: two more would make the menu 11 rows, past
the 8 L14 allows at 60×16. **Act on** is derived, not listed twice: each
verb is looked up in the focused pane's context menu (`AppState::selection_menu`,
the same builder as the context menu minus the pivots and plugin rows, plus
the V3 finding rows), so it is enabled exactly when that menu's row is and
shows the same reason; a verb the menu lacks reads `not here`, no menu
`nothing selected`; in Mark rows the marked set's menu is the source
(`Act on 3 marked`, others `acts on one row`). The title names the selection
from `graph_node()` (`Act on #11`, a host, `finding …`), else `Act on
selection`, else `Act · nothing selected`. **Keys:** `alt+;` in `[global]`;
bare `space` is bound in the list-like contexts **that lack a local space**
(`[history]`, `[websockets]`, `[sitemap]`, `[services]`, `[credentials]`,
`[interactions]`, `[payloads]`, `[results]`, `[finding_list]`,
`[finding_detail]`, `[jobs]` (its tools, `scans` and refused-hosts lists
too), `[extensions]`,
`[canary_hits]`, `[scanner]` (scan tasks and issues), `[scry]`,
`[cast_settings]`, and since the U6 merge `[rail]`, a new context behind
`[list]` while the rail has focus (`list > rail`; its lenses and bench
rows); not `[settings_sections]`, beside the fields whose `space` toggles;
the Held queue, Ritual's attack list and Target's contents and Graph panes
have no context of their own below the tool and read `M-;`), **not** in `[list]` as §3.9
wrote: `[list]` is the innermost level of the scope, settings-fields and
canary chains (`list > scope > target`), so a `[list]` binding would have
shadowed `target.rule.toggle`, `settings.toggle` and `canary.toggle_active`
(guard test `local_space_bindings_win_and_text_entry_never_opens_it`; it
decides every context in an exhaustive `match`, so a new context does not
compile until its `space` rule is chosen, and checks every known chain). In
the menu `space` (and `alt+;`) closes it. **go to id…** is an overlay field
above the status line (`━ Go to id ━`, `# ` and the id; status
`Go to id │ … Enter go · Esc cancel`): `#11`/` 11 ` accepted; a non-number,
`0`, an id past `i64` and an empty field stay with their reason; a row in
the loaded window is selected, a whole loaded set without it says `#N is not
in the current filter`; beyond the window the row is loaded and the store's
count places it (or the old selection comes back and the toast says it is not
in the filter, once; a missing id toasts `No request #N`; tested in
`go_to_id_beyond_the_window_and_hidden_by_the_filter`). Refused in insertion and resize modes (a toast), allowed in
Mark rows, never over a dialog; over the Apprentice window it stacks (chain
`[leader]` alone, so no window key reaches it). **Status line (lens only):**
the tail is `^P palette · Space menu` (`M-; menu` in editors, fields and the
contexts whose `space` wins), `^G go to · F8 mode` are drawn after the
pane's primary action and give way after its second hint (L12, as decided
at the U6 merge); the lens line drops the `M-m menu` hint (two `menu` verbs
would read alike; the Space menu's Act group is that menu's verbs). Classic
status lines are unchanged. **Owed to Q6 (tutorial ch. 3 Space step):** the
anchors exist as hit targets — `hint(leader.open)` (the status-line hint),
each row as `button(<row action>)` (e.g. `button(lens.map)`,
`button(find.go_to_id)`), the `Esc close` hint; Q6 must add a named region
`region(space menu)` (today the overlay rect is an unnamed `Overlay` hit) and
the step `row(selected)` · `{leader.open}` lists what you can do ·
`leader.open` then no overlay, plus a Do check "Space menu closed by a row".

## L26. The default flip [U7]

**As built (U7).** `[ui] shell` defaults to `"lens"`: `UiConfig::default`,
`config.default.toml` (and so `--print-default-config`), the loader (an
unknown value warns `…; using lens` and means lens), Settings › Display ›
Shell (`classic  [lens]` with no key). `shell = "classic"` is honoured as
before and hot-reloads both ways. The classic shell is not removed: Part 2
renders as before. A bare `AppState::new` and `ThemeInputs::default()` still
build the classic `Theme::default()` (no config read yet); only
`AppState::from_config` applies the lens default. The testkit's
`App::new`/`App::sized` pin classic explicitly (`App::lens()` and
`App::classic()` switch), and the pty harness writes `shell = "classic"`
unless a test asks for `default_shell()`.

**The one-time note.** A user whose `config.toml` names no shell and whose
statement was acknowledged on an earlier start (`[startup] walkthrough_seen`)
gets one dialog at start (`shell::default_note`): title `The lens shell is
now the default`, two paragraphs (what changed; `Settings › Display › Shell`
or `[ui] shell = "classic"` in `config.toml`), buttons `[ Use classic ]`
and `[ Keep lens ]`, **`Keep lens` selected** (Enter and Esc keep lens; `Y`
or the button uses classic, which switches at once and writes the key
through the J5 queue, held until the engine is up). Never shown to a new
user (their first start is the lens first-start flow), to a config that sets
the key either way, in `--temp` or example runs, or over another start
overlay (then it waits for the next start). Remembered in the machine-local
`<state dir>/tutorial.toml` (`shell_default_noted`, kept by
`tutorial.reset`), never in `config.toml`.

**"Until U7" items.** Applied: the default, the docs (`KEYBINDINGS.md`
"Getting around", `CONFIG.md` `[ui] shell`, `README.md`, the wiki). **Not
applied, waiting for the user:** unbinding the eight go-to chords
(`proxy.show_intercept`/`show_history`/`show_websockets`, `oast.show`,
`canary.show`, `scanner.show`, `jobs.show`, plus `findings.show`'s
`alt+shift+f`; `recast.switch_to` stays either way) — keybindings §3.10.2 is
silent on the classic shell, the keymap has no per-shell layer, and
unbinding them globally changes classic (its tab-hint and toast texts name
them, e.g. `Alt+Shift+C shows it`, `Alt+Shift+H HTTP history`), so they stay
bound until the user says whether classic keeps them. Already built before
U7: the `^G go to · F8 mode` status hints (U6 merge).

**Tutorial checklist (U7).** `none`: U7 adds no interactive surface a
tutorial step should teach. The one-time note is a plain two-button dialog
shown once to existing users only (a new user, the tutorial's audience,
never sees it), and the flip makes the lens shell the tutorial already
teaches (Q6–Q8) the default, so the tutorial now runs without a
`[ui] shell = "lens"` step; the headless tutorial runs (keyboard and
mouse-only) stay green.

---

# Part 2: the classic shell (`[ui] shell = "classic"`), as built

Everything in §1–§4 below is the shell as it renders today and **must not
change** (U7 kept it byte for byte). Since U7 it is the alternative behind
`shell = "classic"`; lens is the default. §5–§12 after it are shared by both
shells.

## 1. Screen grid (classic)

```
row 0        tab bar (1 row, `surface`)
rows 1..h-2  body: the active tool's panes
row h-1      status bar (1 row, `surface`)
```

- Panes sit directly next to each other. A pane's border is its gutter, so
  there are no blank columns between panes. Content inside a border gets
  1 cell of horizontal padding. Placeholder empty states are centred, so
  they already have it.
- Pane order is reading order (left to right, then top to bottom), which
  is also the Tab order.
- Splits are percentages per tool (`Split::Rows` / `Split::Cols`). As built:
  Target `Cols` 40/60, Extensions `Cols` 45/55, Recast `Cols` 50/50,
  Proxy `Rows` 55/45 with the lower half `Cols` 50/50 (B7,
  `proxy-history.md` §2).
  Tools is stacked `Rows` 40/60. Its lists are short and its copy has to
  fit at 80×24 (accepted A4 deviation). Settings (J5) is Sections at
  `clamp(18, 24 %, 26)` cells beside Settings, one deck slot below 80
  columns (`settings.md` §3).
  **[change R10]** When the body is narrower than 80 columns, a `Cols`
  split falls back to `Rows` with the same percentages and order. Between
  60 and 79 columns, two side-by-side panes would each be about 28 cells,
  which is too narrow for a request line.
- Splitters are not draggable yet. When they are (C3/D1), they get a static
  grip glyph in `border` colour. **[E5]** Controls get a hover highlight
  (interaction §6); a splitter does once it is a hit region.
- **Minimum size 60×16 (decided, unchanged).** At 60×16 the body is 14 rows,
  so two stacked panes keep 5 content rows each, and the status bar holds
  the tool, the intercept state and two hints. 80×24 is the design target.
  Every snapshot is checked at 80×24 and must also hold at 200×60.
- **Decks (G1 review).** A `PaneSet` slot may hold several panes and show
  one at a time, with every pane's title in the slot's top border as a
  click target (` Request · 69 B │ Response · 200 `; the shown one in the
  title style, the others `text_muted`). Focus order is unchanged: Tab
  still visits every pane, and the slot shows the focused one (else the
  last focused). Use a deck instead of stacking when a stacked pane would
  get fewer than 4 content rows. Target uses it first (`target.md` §2);
  Proxy and Oracle adopt it later. This replaces the "tabbed
  Request/Response below 80 columns" question left open for D1.
  Built in `tools/deck.rs` (signed off with G1): the focus marker `▸` and
  the accent go on the shown title only when the slot has focus; titles
  shrink in steps (all full, then the shown one full and the others
  bare, then all bare) before the border cuts them.

## 2. Tab bar (classic)

- One label per tool, padded by 1 cell on each side (` Proxy `). The active
  tool is `accent` background, `accent_fg` foreground and bold. Inactive
  tools are `text_muted` on `surface`. In 16-colour and no-colour mode the
  active tool is reverse plus bold (`theme.md` §5).
- **[change R8]** Remove the extra 1-cell gap between padded labels. Names
  are then separated by 2 spaces, and all 13 tools fit from 117 columns
  (today the bar needs 129 and overflows at 120).
- **Overflow (decided: keep as built).** The visible window always contains
  the active tool and grows around it, alternating left and right, so both
  neighbours are visible. `‹` / `›` sit in fixed 2-cell slots at the edges,
  in `accent` (they are controls). They are drawn only when tools are
  hidden on that side. Clicking `‹` / `›` runs Previous / Next tool. Hidden
  tools are also reachable with the palette (`Go to <Tool>`) and Next /
  Previous tool. `Alt+1…9` are not bound by default (user decision
  2026-11-08); `tab.select.1…9` can be bound in `keymap.toml`.
  The window is a pure function of (widths, active, width): no stored
  scroll offset and no surprises after a resize.
- Mouse: press on a label selects that tool. The wheel anywhere on the tab
  bar row (a label, the gaps, `‹` / `›`, the project label) runs Next tool
  (down/right) / Previous tool (up/left), one tool per notch and at most one
  per 100 ms, so a trackpad flick moves a few tools and stops; notches in
  between are dropped, not queued. Not while an overlay is open (its
  backdrop takes the wheel). Below the bar the wheel scrolls panes as
  before. Dragging tabs to reorder them is not planned.
- Tool order is `ToolId::ALL` (Dashboard, Proxy, Recast, Ritual, Target,
  Scanner, Transmuter, Scry, Logger, Findings, Tools, Oracle, Canary,
  Extensions, Settings: 15 tools **[U0 stale-fact fix]**). `tab.select.N` (`Go to <Tool> (tool N)`) numbers follow this
  order, so it is frozen. Changing it breaks users' own `tab.select.N`
  bindings.
- **(K5)** The `OAST` tool is titled `Oracle` (see
  `oracle.md` §1). All 13 tools now fit from 125 columns (was 117);
  below that the overflow window applies. `Alt+Shift+C` goes there.
- **(V2)** `Findings` sits after Logger (the organizer slot), so
  `tab.select.1…9` are unchanged; it is tool 10 and `Alt+Shift+F` goes there
  (`findings.md` §2). All 14 tools fit from 138 columns. Below 80
  columns Findings puts Detail and Viewer in one deck slot under the
  list, so no stacked pane drops under 5 content rows at 60×16
  (`findings.md` §3, V2/V3 review).
- **(V0)** The open project's name sits at the right end of the tab bar as
  ` ◆ acme ` in `text_muted` (at most 24 cells, hidden characters drawn as
  `·`), drawn only when every tool label fits beside it: tools never give
  way to it. A click opens Open project… (V0 review; built: Recent
  projects). Narrower than that, the name moves to the status bar's
  leftover room and is always in the terminal title. The pickers, the
  `Switch project?` dialog (§8 rules: Cancel by default when something
  is held), copy and empty states are specified in `projects.md`.

### 2.1 Sub-tab strips (classic; B3-UI/D-UI review)

Tools with several views or tabs (Proxy: `Intercept N` / `HTTP history`;
Recast tabs; later Ritual attacks) draw a one-row strip as the first
body row. Every strip uses the same style:
- Active sub-tab: `selection_fg` on `selection`, bold (16 colours and
  `none`: bold + underline). This is one level below the tool tab
  (`accent`), so two accent bars never stack (`theme.md` §5).
- Inactive: `text_muted`. Badges (`Intercept 3`) are `warn` bold when not
  active.
- State markers after a title, one cell each: `↻` sending (`accent`),
  `✗` failed (`danger`), `•` unsent edits (`warn`). `•` is also the edited
  marker in list rows (intercept Pending).
- Overflow uses the tool bar's `‹ `/` ›` slots and window algorithm. A
  `+` (new) button is pinned at the right edge.
- A one-row bar directly under the strip (intercept toolbar, Recast
  target bar) belongs to the view. It is not a pane and takes no focus.
  Everything in it is also a palette action.

## 3. Focus (classic; overlays rule shared)

- Exactly one focused pane: **thick border in `border_focus`, plus `▸ ` and
  a bold accent title**. Unfocused panes have a plain border in `border` and
  a title in `text`. The glyph change (┏━ vs ┌─) and the `▸` marker carry
  focus without colour, so focus survives 16-colour, no-colour and
  light-terminal setups. Colour is the third, redundant signal.
- **[change R3]** While an overlay (palette, dialog, later menus and help) is
  open, the overlay owns focus. The panes underneath render **unfocused**:
  plain border, no `▸`. Today the dimmed pane keeps its thick border and
  marker, so two thick frames compete. Focus returns to the same pane when
  the overlay closes (already built).
- Shadowed navigation never dead-ends **[change R6]**. If a tool-local
  binding shadows a global one (`Alt+.` is Next Recast tab inside
  Recast) and the local action has nowhere to go, it carries on as the
  global action (Next tool).
- Click focuses and acts in the same press. Tab / Shift+Tab cycle panes.
  Wheel scrolling never moves focus (built per interaction §6–7).

## 4. Status bar (classic; hint rules shared)

```
 Proxy › HTTP history │ 127.0.0.1:8080 · Intercept off      / filter · ^R Recast · ^T intercept · ^P palette
 └ tool (accent, bold) └ pane (muted)  └ proxy state                                     hints or toast (right-aligned) ┘
```

- **[change R4] Left: `Tool › Pane title`**, not the context chain. The
  chain (`proxy > list`) is keymap jargon. It moves to the help overlay
  header (J1) and to the `--debug` log. With an overlay open the pane part
  reads `Command palette` or the dialog title.
- Middle: `│ <listener> · Intercept on|off`. The listener appears from 100
  columns up. `Intercept on` is `warn` and bold, `Intercept off` is
  `text_muted`.
- Right: quick-action hints in compact labels (`^R`, `M-.`), each one
  clickable (fires its Action on press).
- **Hint rules (decided):**
  1. Order is fixed per pane (table below). When space runs short, the
     lowest-priority hints are dropped first. `^P palette` is pinned (never
     dropped) and always rightmost. `^Q quit` has the lowest priority and
     shows only when there is room.
  2. **Kitty-only chords are hidden, not dimmed** (as built). A hint shows
     the first deliverable chord in the current chain. If none is
     deliverable, the hint is omitted. One row has no room for `(kitty)`
     suffixes. The palette and help do the dimming.
  3. `Tab next pane` is dropped (Tab is universal and the mouse focuses).
     `? help` is shown only where `?` is not typing, which is already true
     because `bindings_for` applies the text-entry stop.
  4. **(B3-UI review)** At least 2 blank cells separate the middle segment
     from the first hint. Drop a hint rather than let them touch. As
     built, `1 pending ^F forward` has a single space.
  5. **(B3-UI review)** Before the highest-priority tool hint is dropped,
     the left segment shrinks from `Tool › Pane` to `Tool`. The intercept
     state and `N pending` are never dropped. At 60×16 with 1 pending,
     `^F forward` must still show (built).
     **Widened at the B7/B3-UI/D-UI sign-off (fold into A6):** shrink
     before *any* tool hint is dropped, not only the first. Give way in
     this order: the pane name, then the wide-only `N in history` count
     (it repeats the history title), then the listener, then tool hints
     from the lowest priority up. The focused pane names itself in its
     thick title, so `› Pane` is the cheapest thing on the row. Today
     Intercept at 80×24 loses `^D drop`, and HTTP history at 120×40
     loses `^T intercept` to the history count.
     **Built at `8cef100` (A6 sign-off), with one refinement:** the row
     gives way only as far as that shows more hints. When even the
     barest row (tool, intercept state, `N pending`, an Oracle
     problem or unseen hits) cannot hold every tool hint, the richest
     row that shows as many hints as the barest one is drawn, so
     `› Pane` is not given up for nothing. Unseen Oracle hits
     outlast the count and the listener (K5).
     **Decided at the A6 sign-off: `M-M menu` is not a tool hint for
     this rule.** Like `^Q quit` it only takes the room left once the
     left and middle segments are settled (menu before quit). As built
     it counts, so HTTP history at 120×40 drops the listener whenever a
     row is selected and shows it again when none is; the middle segment
     must not change with the selection (`theme.md` §10, folded into J1).
     *Built in J1: `is_tool_hint` excludes `M-M menu`.*
     **J1 review (approved):** I checked the 12 status rows that changed
     in `3c7f651` one by one, and each is better or neutral. HTTP
     history, Intercept and Recast at 120×40 get the listener back
     and keep it (the middle segment no longer depends on the
     selection). Ritual Options and Payloads at 80×24 and Target Scope
     at 120×40 get `› Pane` back. In each case they give up only `M-M
     menu` / `^Q quit`. `M-M menu` now rarely shows below about 130
     columns. That is accepted: right click opens the menu, and the
     palette and the help list `Open context menu`.
     **V0 decision (QA-68, `projects.md` §7):** the status-bar project
     item `│ ◆ acme` is the last part of the middle segment and is
     settled with it. Full give-way order, first to go first: `› Pane`,
     `N in history`, the listener, `◆ name`, then tool hints from the
     lowest priority up. `M-M menu`, then `^Q quit`, take only the room
     left after that. They never make the name give way (as built at
     `a013a95` they do, so the selection flips the listener: request
     17 there). The intercept state, `N pending`, `Proxy stopped`,
     an Oracle problem and unseen hits never give way. The name
     outranks the listener so that growing the window never removes it:
     the listener only exists from 100 columns, and below it the name
     would come and go.
     *Built in the V0 polish round: `project_item` measures the name
     against the tool hints and `^P palette` only.*
  6. Hints follow state (`ToolView::hints()`): a hint whose action would
     only toast "nothing to do" is not shown. Example: `^F forward` with
     nothing pending, or `^Space cast` with no Recast tab.
- **(B3-UI review)** The `N pending` part of the middle segment is a mouse
  target for `Go to Proxy intercept`.
- **(K5)** The Oracle indicator (`OAST ✓`, `OAST ✗ unreachable`) is a
  mouse target for `Go to Oracle` (inside Oracle: `Show
  Oracle status`). It gains an unseen-hit count (`OAST ✓ 3`), kept
  longer than the listener (`oracle.md` §11).
- **[change R5] Per-pane hints**, replacing the single global `HINTS` list.
  Verbs are 1–2 words, lowercase. Keys use the compact notation of
  `interaction.md` §5: an ASCII letter in upper case after the modifier
  (`M-I`), and named keys spelled out (`M-Right`, not `M-→`), because the
  compact form stays ASCII. Rows marked (item) are built with that item:

| Tool › pane | Hints, highest priority first |
|---|---|
| Dashboard › Tasks, Event log | `? help` |
| Proxy › HTTP history | `/ filter` · `^R Recast` · `^T intercept` · `h highlight` · `c comment` (B7 review) |
| Proxy › HTTP history, field open | `Esc cancel` (filter and comment; Enter is a typing key in `[text_input]`, `proxy-history.md` §4) |
| Proxy › Request, Response | `^R Recast` · `M-I Ritual` · `^T intercept` |
| Proxy › Intercept, message loaded | `^F forward` · `^D drop` · `^R Recast` · `^T intercept` (`intercept.md` §8) |
| Proxy › Intercept, nothing pending | `^T intercept` |
| Proxy › Pending, items | `^F forward` · `^D drop` · `Enter edit` · `^T intercept` |
| Proxy › Pending, empty | `^T intercept` |
| Recast › Request | `^Space cast` · `M-Right history` · `M-. next tab` · `^N new tab` (`recast.md` §8) |
| Recast › Response | `^Space cast` · `M-Right history` · `M-. next tab` |
| Recast, no tab | `^N new tab` |
| Recast, sending | `Esc cancel` · `M-. next tab` |
| Recast, target bar editing | `Esc cancel` (the bar prints `Enter sets · Esc cancels` itself) |
| any editor with a selection (C3 #8) | `M-Up expand` first |
| Ritual › Template, Positions | `M-A add point` · `F4 start` · `M-Right view` · `^N new tab` (`ritual.md` §9.1; `F4` reads `^Enter` with kitty) |
| Ritual › Payloads, Options | `F4 start` · `M-Right view` · `^N new tab` |
| Ritual › Results, Request, Response | `s sort` · `^R Recast` · `M-Right view` |
| Ritual, attack running | the pane's own hints without `F4 start` (Pause and Cancel live in the view strip) |
| Ritual, no tab | `^N new tab` |
| Ritual, target, rename or form field open | `Esc cancel` |
| Target › Site map | `/ filter` · `a include` · `u undo` (only with something to undo) · `e exclude` (`target.md` §7, G1 review) |
| Target › Contents | `/ filter` · `^R Recast` · `M-I Ritual` |
| Target › Services | `/ filter` · `s site map` (only on an HTTP service) · `i import` (`target.md` §15) |
| Target › Scope | `a include` · `e exclude` · `Space toggle` · `Del remove` (both only with a selected rule) · `u undo` |
| Scanner › Scan tasks / Issues | `/ filter` |
| Transmuter › Input / Output | `M-S smart` · `M-D decode` · `M-E encode` · `M-H hash`; with a selection `M-Up expand` first; on a JWT `M-T view` first; empty panel: none (`transmuter.md` §5) |
| Scry › Item 1 / Item 2 | `M-W words` · `M-B bytes` (two items or more; `scry.md` §6) |
| Scry › Item 1 diff / Item 2 diff | `M-Right next` · `M-Left prev` · `M-T view` (`scry.md` §6) |
| Logger › Log | `/ filter` · `^R Recast` · `p pause` (`p resume` while paused, `logger.md` §10 #4) · `h highlight` |
| Oracle › Interactions | `M-C copy payload` · `F5 poll` · `p by payload` · `x clear` (`oracle.md` §10, which has every state) |
| Oracle › Interaction | `M-Right response` (HTTP) · `M-C copy payload` · `^R Recast` |
| Oracle › Payloads | `Enter interactions` · `M-C new payload` · `n custom data` · `c note` |
| Findings › Findings, Detail, Viewer | per state, `findings.md` §9 |
| Tools, Extensions, Settings | `/ filter` in lists |
| any pane with a context menu (E3) | `M-M menu`, last before the pinned items, only when the menu has an enabled row (built at `3a7a646`); it never makes the left or middle segment give way (rule 5) |
| palette open | `Enter run` · `Esc close` (no pinned `^P palette`, R15) |
| help open (J1) | `Esc close`, then the pinned `^P palette` (it switches to the palette) |
| project picker open (V0) | `Enter pick` · `Esc close` (`projects.md` §4) |
| dialog open, including tool-drawn modals (Recast rename/paste) | none (the dialog prints its own keys) |

  Then the pinned tail: `^P palette` (always), `^Q quit` (if room).

---

# Part 3: shared by both shells

Under the lens shell these sections apply as written, with these readings
**[U0]**: toasts and the empty-state copy table (§6) are unchanged (`Tool ›
pane` names the rule's title); the palette (§7) gains the lens rows (`Go to
Traffic`, `Show / hide rail`, `Open Space menu`, `View: raw`, each
context-line and rail element) and lists Space-menu letters as `Space t`;
the help overlay (§7.1) covers the rows between the context line and the
status line; dialogs (§8) and the too-small state (§9) are identical.

## 5. Toasts

- One toast at a time. The newest one replaces the hints until it expires.
- **Wording (decided):** `What happened · next step`. Sentence case, no
  trailing period, keys as full labels (`Alt+Shift+R`), **at most 44
  cells** (was 48) **measured with the longest label the key can have**
  (`Ctrl+Shift+R` under kitty). At 80 columns the left segment
  `Proxy │ Intercept on · 12 pending` leaves 44 cells. 48 was cut in the
  pty run (`Sent to Recast #1 · Ctrl+Shift+R to go the…`). Name the object and the number where there is one:
  `Sent to Recast #3 · Alt+Shift+R shows it`. Placeholders for unbuilt
  features say so honestly: `Cast request: not available yet`.
- **Coalescing (B3-UI review):** a toast about a stream of events
  (`Request intercepted`) is updated in place with a count
  (`3 requests intercepted · …`) while it is showing. Its timer is not
  restarted per event, so a burst cannot pin it to the bar.
- **Durations (decided):** Info and Success 4 s, Warn 6 s, Error 8 s
  **[change, fold into A6]**. Any Error toast is also written to the
  Dashboard event log (fold into the Dashboard item) so it can be reread.
  Durations are not configurable in v1.
- **[change R4]** While a toast shows, the left segment shrinks to the tool
  name and the listener is hidden, so the toast gets the room. Today
  `Intercept on · the proxy engine is not connected yet` is cut to
  `…not con…` at 80 columns.
- **[change, A6]** Level glyphs give a non-colour signal: Success `✓ `,
  Warn `! `, Error `✗ `, Info none.
- **[E2]** Clipboard toasts (all ≤ 44 cells; `<what>` is `selection`,
  `URL`, `curl command`, `HTTP request`, `payload`, …; `<verb>` is
  `Copied` or `Cut`):

  | When | Toast | Level |
  |---|---|---|
  | reached the native clipboard (it was written) | `<verb> <what>` | Success |
  | **first** copy of the session whose only system sink is OSC 52 | `<verb> <what> · via terminal (OSC 52)` | Info |
  | later OSC 52-only copies | `<verb> <what>` | Success |
  | `backend = "internal"` | `<verb> <what> · hexe clipboard only` | Success |
  | over `osc52_max_bytes`, no native | `<verb> to hexe only · too big for OSC 52` | Warn |
  | `backend = "native"` with none | `No native clipboard · copied to hexe only` | Warn |
  | Copy of a non-UTF-8 selection | `Copied · non-UTF-8 bytes became U+FFFD` | Warn |
  | Cut of a non-UTF-8 selection (refused) | `Binary selection · Cut would lose its bytes` | Warn |
  | Copy with nothing selected | `Nothing selected · Ctrl+Q quits` | Info |
  | Paste with nothing to paste | `Nothing to paste · use your terminal's paste` | Info |

  OSC 52 has no acknowledgement: a terminal without it (or tmux without
  `set-clipboard on`) drops the sequence silently, so `Copied` can be
  untrue. The first OSC 52-only copy says how the text travelled, once
  per session, so a user whose paste comes up empty knows where to look
  (CONFIG.md `[clipboard]`, `?` help). It is Info (no `✓`) because hexe
  cannot confirm it. Later copies stay short.
  **[E2, built at `feafa01`]** When `<verb> <what> · <how>` would pass
  44 cells, `<what>` drops out: `Copied via terminal (OSC 52)`,
  `Copied to hexe clipboard only`. This hits three Oracle copies
  whose `<what>` is long; accepted, because the user just chose what to
  copy and the note is shown once. A warning that wins the first
  OSC 52-only copy (non-UTF-8) hands the note to the next copy.

## 6. Empty states

Rules (decided):
1. **Headline** (bold `text`): the state, not an instruction. Use
   `No <things> yet` for panes that fill from activity and
   `No <thing> selected` for detail panes. Sentence case, no period.
2. **Teaching lines** (`text_muted`, at most 2): the next step, with the
   live key (`{action.id}`) or live value (`{proxy.listener}`,
   `{config.dir}`). No trailing period. Nothing is hard-coded: today
   `127.0.0.1:8080` is literal text in Proxy and Dashboard **[change R7]**.
3. Only mention paths that exist today. No `Alt+M menu` until E3.
4. Each line fits its pane's inner width at 80×24, or wraps at a word
   boundary. A key label is never the only word on a wrapped line. Lines
   after the second are dropped first when the pane is short.
5. Key labels inside teaching lines are styled with the `key` token (A6).

Copy table **[change R7]** (as-built text is replaced):

| Tool › pane | Headline | Teaching lines |
|---|---|---|
| Dashboard › Tasks | No tasks yet | Scans, attacks and tool runs report here |
| Dashboard › Event log | Welcome to hexe | Proxy listening on {proxy.listener} / {app.palette} lists every action · {app.help} shows keys / Hold Shift to use your terminal's own selection |
| Proxy › HTTP history | No traffic yet | Point your browser at {proxy.listener} / Get the CA certificate at {proxy.cert_url} / {proxy.intercept_toggle} toggles intercept (B7: a third line is allowed here; it is dropped first when the pane is short). **Proxy stopped (CQ-3):** `Proxy stopped · <reason>` / `hexe is not listening on <address>` / `Settings › Proxy › Listen address changes the port` / `Port 0 picks a free port` / `palette: Restart proxy retries`; no address to point a browser at, and `{proxy.listener}` / `{proxy.cert_url}` read `the proxy (stopped)` / `the proxy once it runs` in every other empty state |
| Proxy › HTTP history, no match | No matching items | {n} items hidden by the filter / {nav.search} edit · {history.filter.clear} clear filters |
| Proxy › Request | No request selected | Select one in HTTP history / {recast.send_to} Recast · {ritual.send_to} Ritual |
| Proxy › Response | No response selected | Select one in HTTP history |
| Recast › Request | No request yet | {recast.send_to} on any message sends it here / Or paste a request or curl command (D-UI, as built) |
| Recast › Response | No response yet | Appears after you send the request |
| Ritual › Positions | No attack yet | Select text in any message, press {ritual.send_to} / The selection becomes a payload position |
| Ritual › Results | No results yet | Each payload's status, length and time appear here |
| Target › Site map | No hosts yet | Browse through {proxy.listener} / Hosts and paths appear here (G1 review; was `Site map is empty` / `Fills from proxied traffic`) |
| Target › Contents | No item selected | Select a host or path in Site map |
| Target › Services | No scanned hosts yet | Scan with nmap · {target.services.scan} / Import scan… · {target.services.import} / Hosts, ports and banners appear here / `nmap -sV -oX scan.xml <targets>` (muted), then `[ Scan with nmap… ]  [ Import scan… ]` (S2, L9; stacked when the pane is narrow) |
| Target › Scope | No scope rules | The proxy, intercept, filters and Recast take every host / Ritual, Quick Cast and tools ask before each run / Scanner checks and the Apprentice need an include rule / {target.rule.add_include} adds one · or use Add to scope in Site map |
| Scanner › Scan tasks | No scans yet | Passive checks run on proxied traffic / Start an active scan from any message |
| Scanner › Issues | No issues yet | Issues appear with severity, confidence and evidence |
| Transmuter › Input | Nothing to decode yet | Type or paste text here / {transmuter.send_to} sends a selection from any message (G2) |
| Transmuter › Output | per state: failed, waiting, working, empty result | `transmuter.md` §4 |
| Scry › Item 1 | Nothing to compare yet | Use Send to Scry on two messages / Or paste text here (H3) |
| Scry › Item 2, diffs | per state | `scry.md` §4 |
| Logger › Log | Nothing logged yet | Requests from Proxy, Recast and Ritual appear here / Browse through {proxy.listener} or send one from Recast / {logger.pause_toggle} pauses logging · {nav.search} filters (cleared, paused and no-match states: `logger.md` §6) |
| Logger › Request | No request selected | Select one in Logger / {recast.send_to} Recast · {ritual.send_to} Ritual |
| Tools › Tools | No tool runs yet | nmap, ffuf and subfinder, in scope only / You confirm each command before it runs |
| Tools › Output | No output yet | Live output of the running tool appears here |
| Oracle › Interactions | per state: off, starting, no payloads, no hits, unreachable, stopped, no match | `oracle.md` §6 |
| Oracle › Interaction | No interaction selected | Select one in Interactions |
| Oracle › Payloads | No payloads yet | {oast.copy_payload} copies one · {oast.insert_payload} inserts one in an editor |
| Findings › Findings, Detail, Viewer | per pane | `findings.md` §10 |
| Extensions › Extensions | No extensions loaded | Loaded extensions appear here |
| Extensions › Details | No extension selected | Select one to see what it registered |
| Settings › Sections, Settings | per section (J5) | `settings.md` §12; the placeholder copy is retired |

The `/` in the table separates lines. Tone is plain, second person and
calm. There are no exclamation marks and no "simply".

## 7. Command palette

- Opens with `^P` (`Ctrl+Shift+P` with kitty). It is centred, at most 88 ×
  (3 + 16) cells, with the title `Command palette` and a footer
  `Enter run · Esc close`.
- Rows read `Category: Title` with up to 2 chords right-aligned. Chords that
  need kitty are dimmed with `(kitty)` when it was not negotiated, and the
  deliverable alternate is listed first (built).
- Ranking: fuzzy score, navigation primitives last (built).
  **[change R2]** With an empty query the order is: the active tool's
  category, then Message, then Navigation (tool switches), then the other
  tool categories, then Application, with `Quit hexe` last among the
  non-primitives. Today the first row, and so the default selection, is
  `Application: Quit hexe`.
- **[change R2]** The selected row also gets a `▸` in its leading cell, the
  same marker vocabulary as focus. Today selection is a background colour
  only, which disappears in 16-colour mode.
- **Mouse (decision 1: the "no hover" rule wins).** Press on a row selects
  it, release on the same row runs it, the wheel moves the selection, and a
  click on the backdrop closes the palette. **Hover does not select
  [change R1].** Trackpad jitter would otherwise silently change what Enter
  runs after the user has typed a query and arrowed to a row. The pointer
  must never override the keyboard's choice. Remove `Action::Hover` and
  `HitTarget::tracks_hover`.
- Fold into J1: show bindings from other contexts, dimmed, as
  `Ctrl+Space in Recast`, ranked after the in-context rows. Merge
  `Go to Recast (tool 3)` and `Go to Recast` into one row with all
  their chords. Anchor the palette at body row 2 so its border never lands
  on a pane border (at 120×40 today it draws `┗━━━┗`).
  *Built in J1: the dimmed `Ctrl+Space in Recast` label (first binding
  in another context, display order); rows with no key in the pane's
  chain rank after the bound rows of their group; `Go to Recast (tool 3)` carries `Go to Recast`'s
  chords (up to 3 shown); the top border sits on screen row 3.*
  **J1 review:** the label, the merged row and the anchor are approved.
  The ranking is not done yet (request J1-1). With a query the score
  still beats "bound here", and "rows of their group" only applies within
  a score tie. So in Proxy, `rep` lists ten `… in Recast` rows and four
  unbound ones before `Message: Send to Recast  Ctrl+R` (row 16, the
  last visible row at 80×24) and `Go to Recast` (row 15)
  (`palette_filter_*`). The decided order with a query is: match tier
  (the query found as a run at a word start, e.g. `rep` in `Recast`,
  beats a scattered subsequence), then **bound in this pane** before
  **bound elsewhere** before **unbound**, then score, then palette order.
  With an empty query the per-group order stays as built.

## 7.1 Help overlay (J1, as built)

```
┏ Keyboard shortcuts ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃› Type to filter keys and actions                                        ┃
┃  Here: global > recast > editor                                       ┃
┃ Editor                                                                  ┃
┃   Cut ······························································ Ctrl+X ┃
┃ Recast                                                                ┃
┃   Cast request ······································· Ctrl+Space  F5 ┃
┃ Global · Navigation                                                     ┃
┃   Next tool ············································ Ctrl+PgDn ┃
┃   ↳ Alt+. Ctrl+. (in Recast: Next Recast tab)                       ┃
┗ 1–20 of 260 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ Esc close ━┛
```

- `?` / `F1` (and the palette's `Show keyboard shortcuts`) open it over
  the body rows (tab bar and status bar stay visible), at most 100 wide;
  below 60×16 it takes the whole screen; with fewer than 6 inner rows the
  `Here:` line goes.
- Generated from the live keymap for the focused pane's chain (the chain
  that left the status bar in R4 lives here). Groups: the chain's
  contexts innermost first with the built-ins that apply (`Editor
  (built-in)`, `HTTP history (mouse)`, `Site map legend`), then
  `Global · <Category>`, then `Mouse` and `Terminal` notes, then an
  `Elsewhere · not active in this pane` divider and every other context.
- Rows: title, a `·` leader in `border`, keys in the `key` token,
  deliverable first; kitty-only chords dimmed with `(kitty)` when not
  negotiated. Keys drop from the right before the title is cut. A
  shadowed or typed chord gets a dimmed `↳` line under its row
  (`interaction.md` §4 phrasing).
- Notes: what `(kitty)` means (or that kitty is on), that `↳` keys do
  something else here, Shift for the terminal's own selection, macOS
  Option-as-Meta (only when `TERM_PROGRAM` says Terminal.app or iTerm2),
  `NO_COLOR` / `[ui] color = "none"` when colours are off (`theme.md` §9
  #3), and where unbound actions are (the palette key).
- With a project open, a `Project acme · ~/…/projects/acme` line (path
  cut from the left) sits above `Here:` when the box has 8+ inner rows
  (`projects.md` §7).
- Also built with J1 from `projects.md` §10: picker hints `Enter pick ·
  Esc close` (#9); the status-bar `│ ◆ name` item (≤ 16 cells, leftover
  room only, before `^Q quit`, never with the tab-bar label, click →
  Open project…) (#10); the picker shares the palette anchor (#13);
  palette keywords `switch` / `workspace` → Open project… (#14).
- Keys via `[palette]`: typing filters (every word in title, key labels
  or heading), arrows/PgUp/PgDn/Home/End and the wheel scroll, `Esc`,
  `?`, `F1` or a click outside close, `Ctrl+P` switches to the palette.
  Status bar: `Keyboard shortcuts` as the pane, hints `Esc close ·
  ^P palette`. Bottom border: `↑ n above · ↓ n more` when it scrolls
  (§7.2; was `a–b of n`).

### 7.2 J1 review decisions

Checked from the J1 snapshots (`help_history_80x24`, `help_history_120x40`,
`help_filtered_recast_120x40`, `help_too_small_50x12`, the palette ones
and the 12 status rows changed in `3c7f651`) and from the code. There was
no pty run, because the build could not use the shared `/tmp`.

Approved as built: the filter line, the `Here:` chain, the `·` leaders
in `border`, keys in the `key` token, dimmed `(kitty)`, the `↳` asides
(`↳ Alt+. Ctrl+. (in Recast: Next Recast tab)` reads well), the
`Elsewhere` divider, the stable box size while filtering (it does not
jump), the 100-cell cap, full screen below 60×16, and the status bar
`Keyboard shortcuts · Esc close · ^P palette`.

- **Order inside Here (request J1-2, fix now).** Most specific *to the
  tool* comes first, not innermost first. The groups go in this order:
  1. the tool's own contexts (`HTTP history`, `Recast`, `Intercept`,
     `Site map`, …), innermost first;
  2. their built-ins (`HTTP history (mouse)`, `Site map legend`);
  3. the generic widget contexts (`List`, `Editor`, `Text input`);
  4. `Editor (built-in)` last.

  As built, Recast opens with `Editor` and the eight caret rows of
  `Editor (built-in)`. At 80×24 (18 body rows), `Cast request` is below
  the fold, and so is everything else that makes the pane Recast.
  HTTP history opens with `List` (Move up / down, the same in every
  list) above its own sort/highlight/comment keys. The `Here:` line
  keeps its outer-to-inner breadcrumb order. Update
  `groups_follow_the_chain_innermost_first_then_global` and add a
  Recast 80×24 snapshot that shows `Cast request` on the first screen.
- Header rhythm (fold): one blank row after `Here:` (or after the
  project line when `Here:` is gone), so the header does not read as
  the first group. Indent `Here:` / `Project` like the group headings
  (column 1), not column 2.
- Scroll position (fold): `1–18 of 210` counts display lines, including
  blanks, headings and asides, so it reads as "210 shortcuts". Show
  `↓ 192 more` (and `↑ n above` when scrolled), or count rows only.
- No-match state (fold): `No keys match "<q>" · Backspace edits · ^P
  searches every action`. The palette also finds unbound actions, which
  the help does not list.
- Bottom border (fold): at 120×40 the help's bottom border sits on the
  panes' bottom border row (`└─ Ln 1, C┗━━…┛───┘`). Give it the
  palette's rule: end one row higher when the last row would be a pane
  border.
- Row click runs the action (fold, as planned). Until then, a click on
  a row does nothing and does not close the overlay. Keep it that way:
  it must not close.
- Status bar while help is open (§4 table) is approved.

*Built in the J1 QA pass: all of the above (J1-1 palette ranking, J1-2
Here order, header rhythm, `↓ n more` cue, the no-match line, the bottom
border rule, the project snapshots, and row clicks that keep the help
open), with tests and snapshots (`help_recast_80x24`,
`help_header_project_80x24`, `project_status_dashboard_*`).*

**J1 re-check (78df7ed / b35c2f7, hands-on 25c85e2): signed off.**
Checked against `palette_filter_80x24`/`_120x40`, `help_recast_80x24`,
`help_history_80x24`/`_120x40`, `help_header_project_80x24`,
`help_filtered_recast_120x40`, `project_status_*` and the tests.

- J1-1 palette ranking: done. `rep` in Proxy shows `Go to Recast (tool
  3)` and `▸ Message: Send to Recast  Ctrl+R` first, then the `… in
  Recast` rows, then the unbound ones.
- J1-2 Here order: done. `help_recast_80x24` has `Cast request` on row
  1 of the list and the whole `Recast` group above the fold. `Editor`
  comes after it.
- Header: done. Column 1, one blank row after `Here:`, and after the
  `Project` line when there is one.
- Scroll cue: done (`↓ 198 more`). No-match line: done. Clicks inside the
  help keep it open: done (verified hands-on).
- Bottom border: done for the cases in the snapshots. At 120×40 the help
  ends on a `│` row above the panes' `└──┘`. Remaining cases: QA-80.
- Project snapshots: deviation accepted. `project_status_history_80x24`
  is the case where `◆ acme` is hidden, because the hints fill the status
  bar. Dashboard at 80×24 has room for it, so it cannot show the hidden
  case. `project_status_dashboard_100x30` shows the item.

Hands-on issues from 25c85e2:

- **QA-83 (fix now, one string).** The `Terminal` note says "Keys in
  brackets under a row …", but the overlay draws `↳` lines. The help
  must describe itself correctly. Use `Keys after ↳ under a row do
  something else in this pane` (`help.rs`), and add a test that the note
  contains `↳`. This lands with the commit that ticks the box. It does
  not need another UX review.
- **QA-80 (fold).** The border rule only checks the rows it was tested
  against. It misses the viewer bottom border when a history row is
  selected (Proxy, 120×40+), and it misses the top border in
  Scry/Logger. Generalise it: avoid every horizontal pane-border row
  recorded during render, for the top and the bottom edge, for help,
  palette and picker alike. Fold this into the next shell or overlay
  item.
- **QA-81 (fold).** The palette at exactly 60×16 goes full screen while
  the help keeps the tab bar and status bar. This is an off-by-one in the
  shared threshold. Both overlays use "full screen below 60×16".
- **QA-82 (fold, keymap/config warnings).** Escape hidden characters in
  config warnings the same way the J1 labels do (`U+200B`, `U+202E`).
  Do not strip them. Cap runs of combining marks. The warning must name
  the chord the user actually wrote.

## 8. Quit dialog (decision 6)

```
┏ Quit hexe? ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃                                                        ┃
┃        The proxy on 127.0.0.1:8080 will stop           ┃   ← consequence, `text`
┃          Enter or Ctrl+Q quits · Esc stays             ┃   ← keys, `text_muted`
┃                                                        ┃
┃                [ Quit ]   [ Cancel ]                   ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- **Always confirm.** Comparable tools do too, and an accidental `Ctrl+Q` throws away
  in-memory history. `Ctrl+Q Ctrl+Q` is the fast path (built).
- **Body = consequences, most severe first**, one line each (up to 4, then
  `and N more`). Examples: `3 intercepted requests will be dropped`,
  `Ritual attack 2 is still running`,
  `1,204 requests in the temporary project will be lost`. If nothing is
  held, the line is `The proxy on {listener} will stop`.
  **[change R9]** Replace `Nothing is running and there is nothing to save.`
  As built: `Dialog::quit(held, listener, keys)`. The listener and the
  live key labels come from state, so the copy follows the keymap. `held`
  is filled by B3/B4/F4/H1/G4.
- **Buttons: verb-labelled, affirmative first, `Cancel` last** (decided,
  as built). This is the conventional order, matches the reading order of the key
  line, and will be the same in every later dialog (`Drop`, `Delete`,
  `Start attack`). The danger colour is used only when the body lists
  something that will be lost (`destructive`). Otherwise use the accent.
- **Default selection (amended in the B3-UI/D-UI review, decision 4):**
  - **Non-destructive** (quit with nothing held, `Start attack`): the
    affirmative button, because the user asked for the action explicitly.
  - **Destructive** (quit with something held, delete history items,
    close a Recast tab with unsent edits): **`Cancel`**. Our dialogs
    open over text-entry panes, where Enter is the most common next
    keystroke. A readline user who hits Ctrl+W meaning "delete word" and
    then Enter would lose the tab. The B7 QA recommendation (Cancel for
    irreversible deletes) wins over the A4 rule. Conventional defaults do
    not settle it, because such dialogs do not pop up over a caret.
  - The deliberate fast path stays one keystroke: **the triggering chord
    again** (`Ctrl+Q Ctrl+Q`, `Del Del`, `Ctrl+W Ctrl+W`) or `y`.
    Tab/←/→ then Enter, and a click on the button, also confirm.
  - Key line for destructive dialogs: `<trigger> or Y <verb> · Esc
    <keeps>`, e.g. `Ctrl+Q or Y quits · Esc stays`,
    `Del or Y deletes · Esc keeps it`,
    `Ctrl+W or Y closes it · Esc keeps it`. **Amended at the B7
    sign-off:** the line names the action's bound chord even when the
    dialog was opened from the palette or by mouse, because the dialog
    arms that chord as Confirm whatever opened it. So the line is true,
    and it teaches the binding. Only an action with no deliverable chord
    gets `Y deletes · Esc keeps it`.
    Non-destructive dialogs keep `Enter or Ctrl+Q quits · Esc stays`.
  - `y`/`n` are now advertised in destructive dialogs. A dialog opened by
    a chord binds that chord as Confirm while it is open.
- Keys: Enter activates the selection, Esc cancels, ←/→ and Tab move.
  Mouse: buttons fire on release inside the button (built).

### 8.1 A checkbox in a dialog (S3 review, `target.md` §15.11)

First used by the service-action first-run dialog (`[ ] Don't ask again
for this action in this project`). Approved as a pattern with these rules:

- At most one per dialog, never ticked by default, and never in a
  destructive-style dialog (a remembered "yes" must not hide behind
  Cancel-default friction).
- It sits after the body, with a blank row before it, directly above the
  key line. `[ ]` / `[x]` in `key` colour, label in `text`.
- Space toggles it, whichever button is selected. Enter only activates
  the selected button. Space is swallowed during the grace period like
  any other non-Cancel action. A click anywhere on the row (box or
  label) toggles it.
- The key line names it: `Enter runs · Space ticks the box · Esc cancels`.
- Whatever it remembers must have a visible way back (a palette action
  or a setting), named in the spec of the dialog that uses it.
- Toggle rows (L11, `target.md` §15.30) differ from the checkbox: a toggle
  row is answered by its letter key (`[ ] Send my session … · S`) or a
  click, and the dialog is shown again with the change applied. The
  checkbox alone uses Space. A checkbox an option takes off offer stays
  greyed, with the reason in parentheses.

## 9. Terminal too small (below 60×16)

Centred: `Terminal too small` (warn, bold), then `50×12 · hexe needs at least
60×16`, `Enlarge the window or reduce the font size.` and `Ctrl+Q quits`.
Overlays still draw on top, so quit works. Approved as built.

## 10. A3 follow-ups deferred to A4 (status at `b2007d1`)

| A3 # | Item | Status |
|---|---|---|
| 4 | `Category::Message` | done |
| 5 | `tab.select.N` titled by tool | done (`Go to Proxy (tool 2)`) |
| 6 | palette ranks nav.* last | done |
| 7 | overlays trap Tab / Shift+Tab | done (palette moves the selection, dialog moves between buttons) |
| 8 | toasts for empty copy and send-to-Recast | done |
| 9 | wheel → hovered pane; click focuses and acts; destructive buttons on release | done |
| 10 | label renderer, `needs_enhanced_keyboard`, `(kitty)` dimming, `[ui] key_labels` | done |
| 13 | `[mouse] double_click_ms` / `scroll_lines`; quit dialog | done (dialog copy: R9) |

## 11. Decisions log (A4 review)

1. Palette hover-select: **removed**; "no hover affordances in v1" stands.
2. Status hints: per pane, fixed order, `^P palette` pinned, kitty-only chords
   hidden.
3. Empty states: the headline/teaching rules and copy table in §6.
4. Tab overflow: keep the centred window and the `‹`/`›` slots; drop the gap
   so all 13 tools fit from 117 columns.
5. Focus: thick border plus `▸` plus colour; panes under an overlay render
   unfocused.
6. Quit: always confirm; the body lists consequences; buttons are
   affirmative first. Amended (B3-UI/D-UI): destructive dialogs select
   `Cancel` by default; the trigger chord again or `y` confirms.
7. Toasts: `what · next step`, ≤ 48 cells; 4/6/8 s; glyphs in A6.
8. Minimum 60×16 stays; `Cols` stacks below 80 columns.
9. (B3-UI/D-UI) One sub-tab strip style (§2.1); hint rules 4–6; toasts
   ≤ 44 cells with kitty labels and coalesced; Ctrl+T/F/D global, with
   F/D acting only in Proxy (`intercept.md` §7).

## 12. Change requests (from the A4 review)

Fix in A4 now:
- **R1** Palette: remove hover-select (`Action::Hover`, `tracks_hover`).
  Pointer motion never changes state.
- **R2** Palette: empty-query order per §7 (Quit is never the default
  row), and a `▸` marker on the selected row.
- **R3** Panes under an open overlay render unfocused (§3).
- **R4** Status bar left segment is `Tool › Pane`. While a toast shows,
  only the tool name stays and the listener is hidden (§4, §5).
- **R5** Per-pane hint lists with `^P palette` pinned. Drop
  `Tab next pane` (§4).
- **R6** No dead end on `Alt+.` / `Alt+,`: in Recast, Next/Previous
  Recast tab with no Recast tab to go to (today: always) runs
  Next/Previous tool. Today a keyboard user cycling tools gets stuck in
  Recast with `Next Recast tab: not available yet`. D4 keeps the
  rule: past the last or first Recast tab, move to the next or
  previous tool.
- **R7** Empty-state copy per §6, with `{proxy.listener}` and
  `{config.dir}` value placeholders and no literal address.
- **R8** Tab bar: no gap between padded labels (§2).
- **R9** Quit dialog copy, `Dialog::quit(held)`, and danger colour only when
  something is held (§8).
- **R10** `Cols` split stacks to `Rows` when the body is below 80 columns (§1).
- **R11** Snapshots: all 13 tools at 80×24, Recast at 200×60, Proxy with a
  toast at 80×24, the palette with kitty negotiated, and the too-small
  boundary (59×16 and 60×15 too small, 60×16 full layout).

Fold into later items (status hints not built yet, deviation (d), land with
B3 for the intercept pane, F4 for start attack, E3 for `M-M menu` (built) and C3 for
`/ search`):
- **R12 → A6** Implement `theme.md`, including the `key` token for key
  labels in hints and empty states, toast level glyphs, the 8 s Error
  toast, and no-colour mode. *Built; the widened hint rule 5 is not
  (`theme.md` §9 request 1).*
- **R13 → J1** Palette bindings from other contexts (`in Recast`),
  merged duplicate `Go to Recast` rows, palette anchored at body row 2.
- **R14 → A6** First paint must not wait for the keyboard-enhancement
  probe. A terminal that never answers shows a blank screen for 2.0–2.4 s
  today (measured in a pty with no reply). A6 adds an OSC 11 background
  query, so probe both asynchronously: paint first, re-render when the
  answers arrive. *Built (`a6bf816`): 1 s cap, type-ahead replayed
  (`theme.md` §2); input live during the probe, late replies filtered (A6 follow-up).*
- **R15 → J1** While the palette is open, the pinned `^P palette` hint
  should read `^P close`, or be dropped, since it duplicates `Esc close`.
  *Built in J1: dropped (the palette's hints are `Enter run · Esc close`).*

---

## Tutorial checklist
Covers the lens shell (L1–L17), quick menus and modes (L18–L25). Keys are action ids, never chords (`tour.md` §6.3). Chapter numbers are those of `tour.md` §7.
- Main tutorial:  ch. 1 (Look around): `region(context line)` and `region(status line)` · the top line says where you are, the bottom line shows the keys that work now · `tutorial.next`; `region(list)` · move with the arrows or the wheel · `selection is moved`; ch. 2: `context(filter prompt)`, `context(chip 5xx)`, `region(fold line)`, `context(view switch › raw)` (the context line's hit targets, L7); ch. 3: `hint(shell.go_menu)` · `{shell.go_menu}` goes anywhere · `shell.go_menu`; `button(lens.map)` · each name has one bright letter · `lens.map`; `row(selected)` · `{leader.open}` lists what you can do · `leader.open` then no overlay; `hint(app.palette)` · `{app.palette}` finds any action · `app.palette` then no overlay; ch. 7: `hint(shell.go_menu)` then `button(settings.show)`. The shell must record `region(context line)`, `region(status line)`, `region(list)`, `region(fold line)`, `region(help overlay)` and `region(scan activity)` (the rail's bench row from 150 columns, a status-line running-scan chip below it).
- First visit:    Traffic (the first row exists): `{nav.confirm}` opens the exchange, `{nav.cancel}` goes back to the same row (the ladder, L4) · the focus order is rail → list → exchange, `{focus.next}` moves along it (L2; the rail from 150 columns) (look only); Bench (the second item is pinned): what lands here · groups · casting a group (look only); Held (the first request is held): what holding means · forward and drop (look only) · edit before forwarding; Map (the first host exists): the tree · the card and `{nav.confirm}` · scope (look only) · what `unseen` means (U8/U9 own the Map's steps)
- Live tip:       the rail hides because the window narrowed below 150 columns → The rail hides when it is narrow. `{shell.go_menu}` still goes anywhere.; the first time intercept is switched on → Requests now wait in Held until you forward them.; a scan finishes while the user is elsewhere → The scan is done. The navigation menu, then the bench.; three keys in a row that do nothing → `{app.help}` lists the keys for this place.
- Practice:       Find the request that redirects · hint: a redirect answers with 3xx · done when: a 3xx request is open (`view is traffic › exchange` on that row)
- Last card/help: `shell.go_menu` — go anywhere; `leader.open` — every verb; `traffic.peek` — peek; `shell.mode_menu` — modes (all as placeholders, the last card builds the table from the live keymap)
- Data and test:  the steps are in the tutorial data and the tutorial test passes

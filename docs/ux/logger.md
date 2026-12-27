# Logger spec (G3)

Owner: ux-engineer. Status: **reviewed at `fe77b1a`: UX CHANGES
REQUESTED [G3]** (§10; fix-now items #1 to #6). This file records the
Logger as built by the implementation engineer, plus the review decisions. Shared rules live in
`interaction.md`, `shell.md`, `editor.md` and `theme.md`. The table,
filter field, comments, follow mode and message panes are Proxy history's
(`proxy-history.md`); this file records only what differs.

Evidence: snapshots `crates/hexe-tui/src/tools/logger/snapshots/`
(`logger_table_80x24`, `logger_table_200x60`, `logger_paused_filtered_80x24`,
`logger_empty_80x24`) and the engine test
`a_recast_send_is_logged_as_recast`.

## 1. What it is

The Logger: every HTTP request **from every tool** (Proxy, Recast,
Ritual, Scanner; extensions once they exist), newest first (playtest B3,
the user's answer of 2026-12-13: like Proxy history), with a
Tool column, searchable, with the selected message below. Proxy history
shows the proxy's requests only.

**One store, many views (decision 1).** The proxy, Recast and Ritual
already record every exchange in the project's history store, each row
tagged with its tool. The Logger is a *view* over that store, not a second
copy:

- Proxy history is the view over `source = proxy` rows.
- The Logger is the view over every row, minus what it paused or cleared.
- Each view's total ("N of M", the empty state) counts its own rows (a
  `HistoryBase` on its queries).

So the Logger costs no extra disk, and nothing is logged twice.

**Ritual (decision 2): logged in full, no sampling.** Ritual already
stores every request it sends, because its results table opens the full
request and response from the store. Logging them costs nothing more. A
300k-request attack does make the store large; that is Ritual's own
storage question (open question 1), not the Logger's. In the Logger, the
`ritual` chip (or `source:ritual`) shows only Ritual rows, the other
source chips leave them out, and Pause keeps an attack out of the log
entirely.

**Not logged (decision 3):** Oracle polling (it is hexe talking to
its OAST server, not testing traffic; the Oracle tab has the
interactions) and tool-runner subprocesses such as ffuf (they do their own
HTTP outside hexe). Whatever the proxy records is logged.

## 2. Layout

The Logger is the **Traffic › all** view of the lens shell (`shell.md` L8):
the context line carries the source and status chips and `pause`, the list
fills the body, and an exchange opens or peeks as on Traffic › proxy
(`proxy-history.md`). The status line reads `N/M │ …` with the row's
position. The list pane is titled **`Logger`** (user decision 2026-12-13;
it was `Log`): the status line's left segment reads `Logger │ …` where no
position shows, and the help and the palette name it so. Proxy history's
pane keeps `HTTP history`.

```
 Traffic ▾ all ▾       from proxy recast ritual ffuf  2xx 3xx 4xx 5xx pause  24
   #▲ Tool    Method Host             Path                       Status  Size
    1 Recast  GET    api.shop.test    /login                        302   501
▸   2 Ritual  GET    shop.test        /api/users/42                 404   502
```

## 3. Table

### 3.1 Columns (decision 4)

The Logger column order: `# Time Tool Method Host URL Status Length MIME Took
Title TLS Comment`. **Tool is required**: it never drops at narrow widths
(it is the point of the Logger). Required: `#`, Tool, Method, Host, URL,
Status. Optional, highest priority first: Time, Length, MIME, Took, Title,
TLS, Comment. At 80 columns the table shows `# UTC Tool Method Host URL
Status`. External tools show their own name (`ffuf`).

Prefix, highlight dot, comment marker, selection and the hidden-column
menu are Proxy history's (§3.1 there).

### 3.2 Rows and live traffic

Proxy history's model unchanged (`proxy-history.md` §3.2 and §6),
newest-first order included (playtest B3; the user's answer of 2026-12-13
extended it to the Logger): the table opens `#` descending, the newest row
is the top row, follow pins the viewport there, new rows never move the
selection, `N new ↑` badge; `Reverse history sort order` gives `#`
ascending for the session. Pause and Clear are id ranges, so they do not
depend on the order: Clear empties the list and the next request is the
top row; rows recorded while paused stay out wherever they would sort. While no filter is active new rows are placed without a query;
with a filter, a burst coalesces into one refresh per 250 ms. Tested at
10,000 rows per burst.

### 3.3 Row actions

Everything Proxy history offers, from the keyboard and the row menu:
send to Recast / Ritual / **Transmuter** / Scry (request or
response), copy URL / as curl / as HTTP, highlight, comment and delete.
Delete removes the request from the **project** (Proxy history too for a
proxy row); the dialog says which tool's request it is. Send to Transmuter
from the table sends the whole request; from a message pane the app sends
the selection, as everywhere.

## 4. Filter bar (decision 5)

Since playtest E9 the field reads the one filter language of
`proxy-history.md` §15 (terms, `-` / `NOT`, quotes, ranges, `since:`,
`last:`); the source chips write one `source:a,b` term.

The field plus chips, as Proxy history, with:

- **Source chips** first: `proxy recast ritual ffuf`; `scanner` and `ext`
  join them once the Logger has seen a row of that tool this session (a
  live row or a row of a loaded page; QA-2910: a quick scan's probes are
  rows like any other), or while the chip is on. Rows of such a tool that
  sit only in a part of the history never loaded do not bring the chip;
  `source:scanner` in the filter reaches them all the same. None on
  means every tool; each one on adds its tool (union).
- **Status chips** `2xx 3xx 4xx 5xx` after a two-space gap.
- The palette-only quick toggles, while on, as chips after another
  two-space gap: `hide:static params scope mime:<preset>`, clickable as
  in Proxy history.
- `clear` follows while any filter is active and is never dropped.
  **A chip that is on is never dropped** either; chips that are off drop
  from the end when the field would get fewer than 18 cells. While the
  field is open and empty they give way until the whole placeholder
  fits, and come back with the first typed character.
- **Structured terms** in the text (the Logger only; Proxy history
  searches its text literally):

| Term | Meaning |
|---|---|
| `host:shop.test` | exact host, case-insensitive (last one wins) |
| `method:post` | exact method, uppercased (last one wins) |
| `status:404`, `status:4xx`, `status:200-204` | any of them; adds to the status chips |
| `source:recast`, `tool:ext`, `source:ffuf` | any of them; adds to the source chips |
| anything else | searched as one case-insensitive substring over URL, host and headers (trigram index) |

A term with an empty or unreadable value (`status:x`, `host:`) stays a
search word, so nothing typed is dropped silently. The placeholder reads
`text, host: method: status: source:`.

Quick toggles without a chip of their own (hide static, params, scope,
MIME) are the shared history palette actions and work here too. The help
overlay over the Logger lists the terms (`Logger filter terms`).

**From 100 columns (TRAFFIC-A)** the source and status chips stand on Traffic's
page on the left bar (`From`, `Status`, `Marks`, `Hide`, `Hosts` with counts;
`proxy-history.md` §19); `clear`, `pause` and `clear…` stay on this line.

## 5. Pause and Clear (decision 6)

Both change what the **Logger** shows, never what the project keeps:
Proxy history and Ritual results still need their rows.

- **Pause** (`p`, the `pause` button in the top border, the row menu):
  requests recorded from now on are left out of the Logger.
  The title reads `· paused · N left out` (`paused` in `warn`; where the
  border buttons do not fit, the title drops `· N left out`, then the
  count, before `resume` drops); the button becomes `resume` in the
  warning colour, the status-bar hint becomes `p resume`, and the
  Logger's tab label turns `warn` on other tabs. `alt+p` pauses and
  resumes too, from any Logger pane (Ritual's pause chord).
  **Resume**: logging continues; the requests recorded while paused
  **stay out** (the toast says how many and names Show cleared and
  paused requests). That is the usual meaning of pause and the way to keep
  an attack out of the log. The span's ends are the store's watermarks
  at the click (a count probe), not the last notice seen, so a row whose
  notice is late or dropped lands on the side of the click it was
  recorded on.
- **Clear the log…** (`clear…` button, menu, palette): asks first (a
  destructive dialog, Cancel default, `y` clears). Everything logged so
  far leaves the Logger; new requests appear as they come. The dialog says
  the other tools keep theirs.
- **Show cleared and paused requests** (menu, palette): brings back
  everything Clear and Pause left out. Disabled while nothing is.

Both are id ranges in the Logger's base, so the store filters them and all
counts stay exact. **Session only** as built: a restart shows everything
again. Decided (§10 Q3, fold): Clear and finished pauses are saved in
the project; an active pause is not. At most 32 paused spans are kept; past that, Pause asks
for a Clear or Show all first (each span is one SQL condition).

## 6. Empty states (shell.md §6)

| State | Lines |
|---|---|
| Nothing logged | **Nothing logged yet** · Requests from Proxy, Recast and Ritual appear here · Browse through `<listener>` or send one from Recast · `p` pauses logging · `/` filters |
| Cleared | **Log cleared** · New requests from every tool appear here · Right-click › Show cleared and paused requests |
| Paused, nothing shown | **Logging paused** · N requests left out so far · `p` resumes |
| Filter matches nothing | **No matching requests** · N requests hidden by the filter · `x` clears filters |

## 7. Keys and palette

Chains: the table is `global > logger > history > list` (the filter field
adds `text_input`), the message panes `global > logger > editor`.
`[logger]`: `logger.pause_toggle` = `p`. Unbound (palette, menu, mouse):
`logger.clear`, `logger.show_all`, `logger.filter.{proxy, recast,
ritual, scanner, extension}`. Palette category **Logger** (first while
the Logger is active). `[history]` keys apply in the table.

## 8. Mouse

Click a row to select (double click opens its request), click a header to
sort (again reverses), right-click a header for sort and columns, click a
chip to toggle it, click the filter text to edit, `pause`/`resume` and
`clear…` in the top border, the `N new` badge jumps to the newest, the
wheel scrolls the hovered pane, right-click a row or a message for its
menu.

### 8.1 Tree schema [ST5, built]

Traffic › all is the same tree as Traffic › proxy (`proxy-history.md` §17,
builder `tools/traffic_view.rs`): the Lens is `= "all"` with `ctx=logger`, the
table is `"Log"` with the Tool column, and the response's view switch is raw /
decoded / hex (no Render). Pinned by the chain-and-resolve test in
`tools/logger/tests.rs` and the `tree__traffic__all-logger.txt` capture.

## 9. Open questions

1. Ritual's storage of very large attacks (a per-attack "don't store
   responses" option, or a size cap) belongs to Ritual (F-items).
2. Persist Pause/Clear in the project (`logger.json`)? **Decided in §10
   (Q3)**: yes for Clear and finished pauses, no for an active pause.
3. A logger may also list app events ("event log"); the spec line
   "unified event/traffic log" may want the app's messages merged in. Not
   built: errors and warnings are in the Messages panel (`no-dashboard.md`).

## 10. Review at `fe77b1a`: UX CHANGES REQUESTED [G3]

**Status (re-check at `3ac38ac`, fixes `8b43a31` merged in `5660688`):
UX SIGN-OFF [G3].** All six fix-now requests landed; see "Re-check" at
the end of this section.

Evidence: the four committed snapshots, plus a throwaway render test (in
a scratch worktree, not committed) driving the real `App` at 60×16,
72×24, 80×24 and 120×40: the table, paused + filtered, the filter field
open and typed, `?` help, the row menu, the palette and the 59×15
too-small screen. No tmux on the box, so no live-binary pass; the QA
tester covers that.

### Checklist

1. **Obvious what it is / what next?** Yes. The empty state names the
   tools, the listener and the two keys; cleared and paused states say how
   to undo. Title counts are exact. Weak spot: the filter terms (Q5).
2. **Keyboard and mouse parity?** Yes: border buttons, chips, header sort,
   badge, row menu (with Pause, Clear, Show all), palette. At 60 columns
   the border buttons drop while paused (title too long), so resume is
   menu/palette/`p` only (#9).
3. **Anything hidden?** Two things. Palette-only quick toggles (hide
   static, params, scope, MIME) have no chip in the Logger, so an active
   one is invisible apart from `N of M` (#3); a chip dropped for width is
   invisible even when on (#3). The filter terms are only in the
   placeholder, which 80 columns cuts to `text, host: met` (#2).
4. **Consistent?** Mostly: it is Proxy history's table, keys and panes.
   Deviations: the help group says "HTTP history" (#5); `p` here vs
   `Alt+P` for Ritual's pause (#7); palette labels `Logger: Filter:
   Proxy requests` vs Proxy history's `Toggle history filter: 2xx
   responses` (#8). Column order differs from Proxy history (`# UTC Tool
   Method Host URL` vs `# Host Method URL … UTC`); that is a conventional
   difference between the two tables and is kept.
5. **80×24, 200×60, below minimum?** 80×24 and 200×60 are good. 72×24
   stacks cleanly. **60×16 clips the Status column to two cells** (`30`
   for 302, header `St`), a required column (#1); Proxy history at 60×16
   shows it in full. 59×15 shows the shared too-small screen.

### Decisions on the implementer's questions

- **Q1 Proxy history proxy-only: yes.** Comparable tools separate them the same way,
  and a Proxy history that mixes in a 300k-row Ritual attack is not
  usable. The Logger is the one place for every tool, and Recast and
  Ritual have their own histories. The cost is a surprise for users
  who learned the old behaviour; #10 points them to the Logger. No
  setting to restore the old mix. The title showing no count while the
  proxy-only count loads is right (better no number than a wrong one).
- **Q2 Target Contents proxy-only: not alone.** Contents lists the rows
  under a tree node, and the tree is built from every source. Making only
  Contents proxy-only would make a node's tree counts disagree with its
  Contents. The real question is what feeds the **site map**: the conventional
  default is a live passive crawl from the Proxy, and a Ritual attack
  on a path position would flood the tree with junk nodes today. Decision
  (fold, G1 follow-up, #11): one site-map source set, applied to the tree
  and Contents together; default `proxy` + `recast` (Scanner once it
  exists), Ritual opt-in. The conventional default is the Proxy alone; Recast
  sends are deliberate single requests worth mapping, so hexe includes
  them. Recorded in `target.md` §11.
- **Q3 Persist Pause and Clear: yes, partly (fold, #12).** Clear is
  "I am done with this", and pausing to keep an attack out of the log is
  the same intent; both should survive a restart, or the attack comes
  back next morning. Save the gaps (closed id ranges) in the project.
  **Do not save an active pause**: on load, an open pause is closed at
  the last id (its rows stay out) and logging resumes. A Logger that
  silently starts paused is worse than one that shows too much. Show
  cleared and paused requests stays the way back, and it is saved too.
- **Q4 Pause semantics: keep the conventional one** (rows recorded while paused stay
  out after resume). **Copy: "not logged" is wrong for hexe**: the
  request *was* recorded (Proxy history has it, Show all brings it back),
  so "not logged" reads as data loss. Use the spec's own word, *left
  out*, everywhere (#4). The resume toast also needs the way back, since
  that is the moment a user wonders where the rows went.
- **Q5 Filter terms discoverable: not yet.** They exist only in the
  placeholder, shown only while the field is open and empty, and cut off
  at 80 columns. Requests #2 (placeholder readable) and #6 (help note).
  `KEYBINDINGS.md` already lists them.
- **Q6 `[history]` group title: rename** to **History table** (#5). It
  matches the `[history]` table in `keymap.toml`, so help maps to config,
  and it is true in both tools. Same for `HTTP history (mouse)` →
  `History table (mouse)`. The action labels ("history item") can stay:
  the rows are project history in both tools.
- **Q7 Layout:** 80×24 good (Tool, Method, Host, URL, Status, Length,
  UTC fit; Host truncates before URL, acceptable). 60×16 needs #1 and #9.

### Requests

1. **fix now.** 60×16: the Status column is clipped to two cells (`St`,
   `30`, `40`). Required columns must fit whole; shrink Host and URL
   first, as Proxy history does at 60×16. Add a `logger_table_60x16`
   snapshot.
2. **fix now.** The filter placeholder must be readable at 80×24 when the
   field opens. Today it reads `Filter: text, host: met` because the
   chips keep their room. While the field is open and empty, drop chips
   from the end until the placeholder fits (the existing `MIN_TEXT` rule
   with the placeholder's width), and bring them back on the first typed
   character. Snapshot `logger_filter_open_80x24`.
3. **fix now.** An active filter is always visible. (a) A chip that is on
   is never dropped for width; drop chips that are off first. (b) The
   palette-only quick toggles (hide static, params, scope, MIME), when
   on, appear as chips (`hide:static`, `params`, `scope`, `mime:<x>`)
   before `clear`, clickable to turn off, as in Proxy history.
4. **fix now.** Pause copy and state. Title `· paused · N left out`, with
   `paused` in `warn` (the state must read from the title when the
   buttons drop). Empty state `N requests left out so far`. Resume toast
   `Logging resumed · N requests left out · Show cleared and paused
   requests brings them back`. Status-bar hint `p resume` while paused
   (a second `&'static [Hint]`, as Recast does for its states).
5. **fix now.** Rename the `history` context label to `History table`
   and the help group `HTTP history (mouse)` to `History table (mouse)`;
   update the help snapshots and `proxy-history.md`/`KEYBINDINGS.md`
   mentions.
6. **fix now.** Help overlay: while the Logger is active, a `Logger
   filter terms` note group: `host:shop.test` exact host, `method:post`,
   `status:404 / 4xx / 200-204`, `source:recast` (or `tool:`), other
   words search URL, host and headers. Also add the Logger's mouse paths
   to the mouse group: `pause` / `resume` and `clear…` in the top border.
7. **fold.** Add `alt+p` as an alternate for `logger.pause_toggle`
   (Ritual's pause is `alt+p`), so the same chord pauses in both tools
   and works from the Logger's message panes, where `p` is inert.
8. **fold.** Palette labels: `Toggle log filter: Proxy requests` (…
   `Extension requests`, capitalised) to match `Toggle history filter:
   2xx responses`; the category prefix then reads `Logger: Toggle log
   filter: …` without a double `Filter:`.
9. **fold.** When the border buttons do not fit, shorten the title before
   dropping them: drop `· N left out`, then the count, and keep
   `resume` (the control matters more than the number). At 60 columns
   the paused title is 40 cells and both buttons go today.
10. **fold.** Proxy history's empty state, when the store has rows from
   other tools but none from the proxy, adds a line `Recast and
   Ritual requests are in Logger`. A user who used to find Recast
   rows there is told where they went.
11. **fold (G1 follow-up, Target).** Site-map source set (Q2): one
   setting for the tree and Contents, default proxy + recast, Ritual
   opt-in.
12. **fold.** Persist Clear and finished pauses in the project (Q3); an
   open pause closes at load.
13. **fold.** Hide the `scanner` and `ext` chips (and their palette
   entries) until Scanner (H1) and extensions (I1) record traffic; they
   are dead controls today and cost 13 cells at 80 columns. `source:`
   terms keep accepting them. When `ext` returns, label it `extension`
   if it fits.
14. **fold.** While the Logger is paused, its tab label is drawn in
   `warn` in the tab bar, so a forgotten pause is visible from other
   tabs (the user who paused, ran an attack, and later wonders why the
   Logger is quiet).

### Re-check at `3ac38ac`: UX SIGN-OFF [G3]

Evidence: snapshots `logger_table_60x16`, `logger_filter_open_80x24`,
`logger_paused_filtered_80x24`, `logger_table_80x24`/`200x60`, the help
snapshots, and the new tests in `tools/logger/tests.rs` and
`help/tests.rs` (57 logger/help tests green). No live-binary pass (no
tmux on the box).

| # | Result |
|---|---|
| 1 | Done. 60×16 shows `Status` and `302` whole; Host, then URL, shrink; UTC and Length drop, as in Proxy history. |
| 2 | Done. The open field reads `Filter: text, host: method: status: source:` in full at 80×24; chips return on the first character (tested). |
| 3 | Done. On chips survive 60×16 while off ones drop; `hide:static params scope mime:<x>` show while on and click off (tested). |
| 4 | Done. `· paused · N left out` with `paused` in warn (cell colour tested), `N requests left out so far`, the resume toast, `p resume`. |
| 5 | Done. `History table`, `History table (mouse)`; docs updated. |
| 6 | Done. `Logger filter terms` group and the border buttons appear over the Logger only. |
| 7, 8, 9, 10, 14 | Done (`alt+p`; `Toggle log filter: …`; title shortens before `resume` drops; Proxy history empty state points to the Logger; warn tab label). |
| 11, 12 | Open folds (Target G1 follow-up; persistence of Clear/finished pauses). |
| 13 | Partly. The chips show only while on; the `Scanner`/`Extension` palette entries remain. Accepted: a toggled-on one now shows its chip, so the state is visible and reversible. Hide the entries, or let them land with H1/I1. |

Pause ends now come from store watermarks; nothing changes for the user,
and rows whose notices arrive late land on the correct side of the click.

New folds (minor polish, not blocking):

15. **fold.** The resume toast is 89 cells, so at 80 columns the status
   bar cuts it to `… Show cleared and paused requ…`, and that is the part
   the user needs. Shorten it to `Logging resumed · N left out · Show
   cleared and paused requests` (63 cells). It fits beside ` Logger ` at
   80 columns, and the command name is enough of a pointer.
16. **fold.** Add a snapshot for Proxy history's "other tools only" empty
   state (#10). Today a flag test covers it, not the rendered line.

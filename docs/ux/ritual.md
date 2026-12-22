# Ritual spec (F2 send-to, F3–F5 UI)

Owner: ux-engineer. Status: **signed off at `bd98f8d`** (§13; fix
round `668c58c`, `8462d04`, `77b0ed1`). First reviewed at `2650919`
(built in `768dca9`), changes requested in §12. The implementer wrote §1–§10 as
built; this file is now the spec. Where the review changed something,
the section says so and points at the request in §12. Shared rules live
in `shell.md`, `interaction.md`, `editor.md`, `theme.md`, and in the
Recast (`recast.md`) and Proxy history (`proxy-history.md`) specs.

Evidence: the nine `ritual_*` snapshots in
`crates/hexe-tui/src/tools/ritual/snapshots/` (every view at 80×24 and
120×40, hostile results at 120×40), `tools/ritual/tests.rs`, the
keymap, and the debug build in a pty at 140×40 (kitty keyboard) and
80×24 (legacy keyboard, `QA_NO_KBD_REPLY=1`) against a loopback origin.
The run covered: a proxied request, `Alt+Shift+H`, `Alt+I` from a history
row, `Alt+4`, `Alt+→` through every view, `Alt+U`, a paste of three
payloads, `F4`, the out-of-scope dialog, `F4` twice, `Esc` in Results,
`F4` + `Y` on a finished attack, and `Alt+X`.

## 1. What it is

The Ritual. Each tab holds one attack configuration: a request
template with insertion points (¤), a target, payload sets with processing
rules, engine options and grep rules, and the results of its latest
attack. Nothing is sent until the user starts the attack (rule 9); Send
to Ritual only opens a preloaded tab.

## 2. Layout

```
 1 POST /login?q=abc ↻  +                                  ← tab strip (§3)
 Positions  Payloads  Options  Results 3   3/6  ⏸ Pause M-P  ■ Cancel M-K  ← view strip (§4)
 Target https://a.test:443                               ^L edit   ← Positions only
┏ ▸ Template · 2 ¤ ━━━━━━━━━━━━━━━┓┌ Positions · Combinations ─┐
┃  7 user=al&pass=pw              ┃│  Attack ‹ Combinations ›  │
┃                                 ┃│  [Add point] [Clear points]│
┗━ Ln 7, Col 8 · 133/141 B ━ Form ┛│  [Auto points]            │
                                   │  1 user body param · URL … │
```

- Positions: target bar, then Template (editor, `[editor]`) and Positions
  (list) side by side 60/40 from 80 columns, stacked below (shell §1).
- Payloads, Options: one form pane each (`[list]`).
- Results: the table (top half; `[results] > [list]`), then Request and
  Response viewers (read-only editors) side by side from 80 columns.
- No tab: every pane shows a teaching empty state (§10.1). Typing or
  pasting into the template opens a tab.

Review: layout, gutters, focus (one thick `border_focus` pane with `▸`)
and the 80×24 / 120×40 renders are good. Nothing is cut that matters;
the Positions list ellipsises the encoding (`URL (f…`) at 80 columns,
which is acceptable because the selected row's footer repeats it.

## 3. Tabs

On the context line after `Ritual ▾` (`shell.md` L7), as Recast's
(`recast.md` §3): ` <id> <title><marker> `, title = request
line or the user's name, cut at 24 cells; `‹ ›` overflow, `+` after the
tabs. Markers: `↻` starting or running, `⏸` paused, `?` waiting for the
out-of-scope confirmation, `✗` rejected or failed. Click selects, double
click renames (in place, on the context line: `Rename [field] Enter renames ·
Esc cancels`), middle click closes, right click opens Rename / Close / New
tab. Ids are never reused.

There is no Reopen closed tab for Ritual (accepted, §11 Q3). Closing a
tab with results or a live attack asks first (Cancel default).

## 4. View strip

`Positions  Payloads  Options  Results N` on the left of the row under
the context line (the shown view `selection`, bold; N = results
received), clickable. Right-aligned:
the attack state then its buttons, each with its compact key:

| State | Text | Buttons |
|---|---|---|
| never started | estimate (`6 requests`, `≤ 36 requests`, `counted at start`, `no positions`) | `▶ Start F4` (`▶ Start ^Enter` with kitty) |
| starting / confirming | `Starting…` / `Confirm the target` | none |
| running | `37/300` (`· paused`) | `⏸ Pause M-P` (`▶ Resume M-P`), `■ Cancel M-K` (danger) |
| ended | `300/300 finished` / `cancelled` / `failed`, or `not started` | `▶ Start F4` |

The strip is visible in every view, so progress and Cancel are always one
glance and one click away. Attacks keep running in other tabs and tools.
Because the strip carries Pause and Cancel with their keys, the status
bar does not repeat them (§9.1, request 5).

## 5. Positions

- Template: the C3 editor, editable, wrapped, status in the border, points
  drawn as `insertion` overlays. Title `Template · n ¤`.
- Points follow edits: an edit before a point shifts it, typing inside
  grows it, deleting all its bytes removes it (toast `Edit removed 1
  position`, in `warn`; the pane footer keeps the message).
- Positions list: row 0 `Attack ‹ Single ›` (Enter / ← → / double click
  cycle Single, Mirror, Paired, Combinations: **Single** tries every
  payload in one position at a time while the others keep their value;
  **Mirror** puts the same payload in every position; **Paired** takes one
  list per position and walks them in step, stopping at the shortest;
  **Combinations** takes one list per position and tries every
  combination), row 1 `Encode payloads ‹ default ›` (playtest K2, below),
  then the buttons
  `[Add point] [Clear points] [Auto points]` (a button that does not fit
  the row starts the next one: two rows at 80 columns), then one row per
  point: `n name kind · encode ‹ encoding ›` (a row too narrow for it drops
  the kind first, `n name encode ‹ … ›`, as at 80×24; then shortens the
  label, `n name enc ‹ … ›`; the bare marks only when `enc` does not fit
  either). Enter (or double click) selects
  the point's bytes in the template; ← → cycle its encoding (the kind's
  default first, then none, URL form, URL path, JSON string, cookie, the
  standard URL-encode set); Del removes it. Footer: the last positions error
  in `danger`, else the selected row's keys (`←/→ or a click on ‹ › sets the
  encoding · Del removes` on a point, `←/→ or Enter: every point default /
  none` on the Encode payloads row).
- **Payload encoding is a visible control (playtest K2).** Where a payload
  is encoded, and by what, was only in a footer hint. Now:
  - **Each point row** ends in `encode ‹ URL (form) ›`: the label, then the
    encoding between the two marks. A click on `‹` or `›` steps it (and
    selects the row); ← → do the same by key. The point list's context menu
    (right click, or the menu key on the list) lists the choices under the
    heading `Encode payloads at <name>`, the current one ticked, the kind's
    own one marked `(default)`, **`none`** always among them. A layered
    point (SC7) has fixed layers: no marks, and the menu says `Encoding: the
    point's layers (fixed)`.
  - **Row 1, `Encode payloads ‹ default ›`**, is the switch for the whole
    attack: `default` (every point has its kind's own encoding, what a new
    point gets), `none` (every point inserts the payload raw), or `mixed`
    (shown only; some points were set by hand). ← →, Enter, Space, a click
    on the row or on its marks switch between `default` and `none` (from
    `mixed`: → is `none`, ← is `default`) and say so in a toast (`Payloads
    go in raw at every point` / `Payloads are encoded for each point's
    place`). It sets the points that exist; a point added later starts
    with its default and the row then reads `mixed`. The same two are
    palette and menu actions, `ritual.encode_default` and
    `ritual.encode_none`, with no default key.
  - **The row always says what is in effect, and a step always changes
    something (QA-2915).** Where a step could change nothing the row is a
    muted word without marks, and Enter, ← →, a click and the two actions
    say why instead of claiming a change:

    | Points | Row 1 | A step says |
    |---|---|---|
    | none yet | `Encode payloads default` | `No positions yet · nothing to set` |
    | raw is every point's own default and each has it (header value, JWT claim, GraphQL field, multipart name, raw JSON) | `Encode payloads raw (the default here)` | `Payloads go in raw at every point · it is each point's default here · a point's own row sets another encoding` |
    | only layered points | `Encode payloads fixed layers` | `Every point has fixed layers · nothing to switch` |

    The hint under the list names the same reason (`raw is every point's
    default here`); the menu's two rows are greyed with it (`raw by
    default`), both ticked in the raw case. Once one such point is set by
    hand the row reads `mixed` and steps again. The toasts say only what
    is true: with layered points beside plain ones `Payloads go in raw at
    2 points · 1 layered point keeps its layers`; an action that finds
    everything already so says `Payloads already go in raw at every point`
    / `Every point already has its default encoding`.
  - **The Payloads processing rule is worded apart from it.** The rule that
    was `URL-encode all` is `URL-encode payload (rule)`: a rule rewrites the
    payload itself, before it reaches a point; the point's encoding is
    applied after it, at the point. With both on, a payload is encoded
    twice, which is sometimes wanted and now readable.
  - Tree schema (rule 10; the Positions list is not on the tree yet): the
    list is a `list` node; `attack-type` and `encode-all` are `switch`
    children (actions `ritual.attack_type`; `ritual.encode_default`,
    `ritual.encode_none`), each point a `row` child keyed by its index with
    the name (target-controlled text, marked untrusted), the place, and an
    `encoding` child of role `choice` whose options are the menu's rows
    (action `menu.ritual_point_encoding`, steps `mouse.ritual_encoding_step`).
    None of these sends traffic.
- Add point uses the selection (an empty selection adds a zero-width point at
  the caret, like a bare `¤¤`) and classifies it with
  `InsertionPoint::from_selection`. An overlapping or invalid range is
  refused: toast `Not added · overlaps another point` (Error), full reason in
  the footer.
- **Clear points and Auto points say what they did** (request 3): `Cleared 6
  positions`, `Marked 7 positions` (`Marked 7 positions · replaced 2`
  when points existed); `No positions to clear` with none. An Auto points
  that finds nothing keeps the hand-placed points. Built at `8462d04`;
  undo is request 9.
- **Auto points marks parameters, not every header** (request 10): URL, body,
  JSON, XML and multipart parameters, cookies, and path segments. Headers
  only through the palette action *Auto points including headers*, and never
  hop-by-hop headers, `Host` or `Content-Length`. As built, Auto points on a
  plain curl GET marked `User-Agent`, `Accept` and `Proxy-Connection`
  (6 ¤, so 3 payloads became 18 Single requests). Built at `668c58c`
  (core `discover` / `discover_with`); *Auto points including headers* is in
  the palette and the template menu, and also skips `Content-Type` and
  `Cookie` (cookies are marked per value already).

## 6. Payloads

One form, rows `label  value`:

- `Set ‹ 1 of 2 › · ¤ user`: Paired and Combinations have one set per
  point (named after it); Single and Mirror one for all
  (`‹ 1 of 1 › · every position`).
- `Type ‹ Simple list ›`: simple list, wordlist file, numbers, case
  modification, character blocks, null payloads, Oracle payloads
  (§6.1). Each type keeps its fields when you switch away and back.
- Type fields: list items (Enter edits, Del removes, `+ Add item · or
  paste lines here` opens a field that stays open for the next item until
  an empty Enter; a paste adds one item per line, at most 100,000, toast
  `Added 3 items`); wordlist `File` (checked on a blocking thread by the
  engine: `✓ Regular file, 1,234 bytes · streamed` or `✗ not a regular
  file` / `is a directory` / `no such file`; devices and FIFOs are
  refused); numbers From / To / Step / `Base ‹ decimal ›` / Min digits;
  case modes as checkboxes; block base string and lengths; null count.
- `Processing, in order`: one row per rule (Del removes, Shift+↑/↓ moves),
  then `+ ‹ Add prefix ›`: ← → choose the kind (prefix, suffix,
  match/replace `regex => replacement`, skip if matches, URL-encode payload (rule),
  URL-decode, Base64 encode/decode, HTML-encode, hex, MD5, SHA-1,
  SHA-256, saved recipe); Enter adds it (asking for a value when the kind
  takes one). `Saved recipe` opens the list of saved recipes
  (or, without one, asks for a library name and checks it; TX-T9,
  `transmuter-recipe.md` §14.3); the recipe is read again when the
  attack starts.
- `Requests`: the estimate, then each used set's problem in `danger`
  (`Set 1: The list is empty`). Start refuses with that problem and shows
  Payloads.

### 6.1 Oracle payloads (K6)

`Type ‹ Oracle payloads ›` is the seventh type. Fields: `Count`
(how many items the set contributes, like Null payloads) and `Custom data
‹ off | request number ›`; then the muted note `A fresh payload for every
request`.

- **One fresh payload per request.** The set plans like any other (Single
  multiplies by positions, Combinations multiplies by the other sets), and
  the engine mints a new payload for each request before processing rules
  run (a `http://` prefix still applies). Mirror puts the same
  payload in every position of one request; two Oracle sets mint one
  each. With custom data on, a payload carries its 1-based request number
  (`…37.oast.example`), visible in every interaction.
- Ids are generated locally from the client key (no round trip), so the
  attack never waits on the Oracle server; the payload list is
  written in batches (256, or whatever was minted once the attack waits
  over a second — paused, throttled — and when it stops). Each payload's
  note is `Ritual #2 · request 37`.
- **Disabled with a reason** while Oracle cannot mint (consent gate,
  `oracle.md` §12): `✗ Oracle is off · not configured or not
  agreed to`, `✗ Oracle is starting · or waiting for your consent`,
  `✗ Oracle stopped · <reason>`, in `danger`, also as the set's
  problem under `Requests`. Start refuses with it (toast, shows Payloads);
  the engine checks again and rejects the attack before anything is sent.
- **Next step under the reason** (K6 review request 3): a `text_muted`
  line right after the `✗` row, `Alt+Shift+C shows how to turn it on`
  (off), `Alt+Shift+C · answer the privacy notice there` (starting),
  `Alt+Shift+C shows why` (stopped). The key is the live
  `oast.show` binding. The Start-refusal toast is `what · next step`
  within 48 cells (`shell.md` rule 7) and carries no set prefix:
  `Oracle is off · Alt+Shift+C shows how` (43),
  `Oracle not ready · answer its notice` (42),
  `Oracle stopped · Alt+Shift+C shows why` (44). Built in the K6
  fix round; the `Set 1:` row under `Requests` stays.
  An unreachable server only warns (`⚠ Server unreachable · hits arrive
  once it is back`) once a client is registered: payloads still mint and
  hits are collected later. **Before any client registered** (QA-110:
  the server was down from the start) nothing can mint, so it is a
  block like the others: `✗ Oracle not registered · server
  unreachable`, muted `Start works once the server answers`, toast
  `Oracle not ready · server unreachable` (42).
- **Count** (QA-112): `0` is a problem under Requests (`Set 1: Count
  must be at least 1`, as for Null payloads); above 1,000,000 the field
  refuses with `At most 1,000,000 · each records a payload`.

## 7. Options

Concurrency (1–1024), `Delay ‹ none | fixed | random ›` with interval or
min/max, Timeout (`0` = none), Retries, Retry delay,
`[ ] Also retry POST, PATCH, …` with the note `Only GET, HEAD, PUT,
DELETE… are resent after a send`; when ticked the note becomes `⚠ The
server may act on a request twice` in `danger`. `Redirects ‹ never | same
origin | always (allowed hosts) ›`; `always` adds `⚠ Follows other ports
and schemes on allowed hosts` in `warn` (F+ follow-up), and any policy but
never shows `at most n`. `[x] Fix Content-Length per payload` (ticked by
default since the 2026-12 playtest, B7; untick it to send a length as
written), `[x] Keep connections alive`. `Grep · match`: rules `Welcome · text, any case` (← → cycle text /
regex × any / exact case, Del removes), `+ Add match · /regex/ or text`,
`[ ] Body only`. `Grep · extract`: `between "a" and "b"` or `/re/ group
1`; `+ Add extract · start|end or /regex/`. Bad input keeps the field open
with a `warn` toast (`Between 1 and 1024`).

## 8. Results

- Title `Results`, `Results · 12 of 300` while filtered (same form as
  `HTTP history · 6 of 12`).
- Row 1: a 10-cell progress bar, `37/300 · running · 2 err · 4 skipped`
  (`paused` in `warn`, `failed` in `danger`), and the chips `2xx 3xx 4xx
  5xx error match` (+ `clear`), right-aligned, dropped from the end when
  narrow. Status chips and `error` are OR'ed; `match` is AND'ed. Chip
  style as history (`proxy-history.md` §4: on = `key` bold reverse).
  Before the first start, row 1 shows only the chips (request 15; as
  built it shows an empty bar `0/0 · idle`).
- Header: `# Payload Status Length Time <grep…> Error Extract`; required
  `#`, Payload, Status, Length; optional Time, one `✓` column per grep
  rule (header = its pattern), Error, Extract, dropped in reverse at narrow
  widths. A click sorts, again reverses; `▲▼` on the sorted column. Length,
  Time and Grep sort descending first.
- **`#` is 1-based** (request 4): the first payload request is `#1`, by
  convention, where `#0` is the unmodified base request. As built the table
  starts at `0`, which a user reads as the baseline.
- Rows arrive out of order and are inserted sorted; the selection stays on
  its row. When the first result arrives while Results is shown, the
  **top row of the current sort** is selected, and stays the auto
  choice until the user moves (request 11; as built the first row to
  *arrive* is selected, e.g. `▸ 4` in the middle of the table). Its
  request and response load from history into the viewers (`Loading…`; a
  row not yet flushed is retried for 3 s). Failed requests show their
  error in the viewers.
- **Row cap** (`77b0ed1`): the table keeps at most 200,000 rows. Later
  results are counted on row 1 (`· 1,234 not kept`), stay in Proxy ›
  HTTP history, and one Warn toast says so when the cap is first hit.
- Everything from traffic is cleaned (controls, bidi and zero-width
  characters become `·`); verified in the hostile snapshot.
- Keys: `↑ ↓ PgUp PgDn Home End` (and `j k g G`), `s` / `S` sort, `x`
  clears filters; `Ctrl+C` copies the payload; `Ctrl+R` sends the
  request to Recast, `Ctrl+I` / `Alt+I` to a new Ritual tab.
  `Enter` or a double click focuses the Response viewer (request 12,
  built). `Esc` does **not** cancel (toast `Attack
  running · Alt+K cancels`, in every view where Esc has nothing else to
  do, request 14).
- Differences from Proxy history, decided: no follow mode and no `N new`
  badge (an attack table is read top-down and ends; comparable tools have neither);
  no text filter yet (request 13 adds `/`). Shared with history: `s S x`,
  header-click sort, chip style, `· n of m` title, `No matching results`
  with `{n} hidden · x clears filters`.

### 8.1 Oracle interactions (K6)

An attack with Oracle payloads adds a required `Interactions`
column after Length (`2 DNS HTTP`: count, then the kinds seen; empty
without hits; `accent` bold) and a `hits` chip after `match` (AND'ed,
like `match`). Neither shows for other attacks.

- **Width** (K6 review request 4): 16 cells, so the widest common label
  `12 DNS HTTP SMTP` fits (built in the K6 fix round; it was 13, which
  cut `1 DNS HTTP SMTP` to `1 DNS HTTP S…`). Counts of 100+ with all
  three kinds may ellipsize.
- **Payload cell elides from the left** in an Oracle attack (K6
  review request 2), as the Oracle filter does (`payload:…tail`):
  `…k612.oast.test`. An interactsh payload starts with the client's
  correlation id, the same for every row, so a right cut (before the K6
  fix round, 80×24: every row read `aaaaaaaaaaaaaaaaaaaa…`) hides exactly the part
  that tells rows apart. Request-number custom data sits at the end and
  stays visible. Other attacks keep the right cut.
- **Chip `hits`, column `Interactions`: decided, keep.** Chips are short
  lowercase state words and already differ from their column (`match`
  vs the grep pattern header); `interactions` would be the widest chip
  and the first to drop at 80 columns. The palette label gains the word
  (fold 6): `Toggle results filter: hits (Oracle interactions)`.

- Counts update live from Oracle notices, also after the attack
  ended. Each hit is counted once by its store arrival number: a hit
  polled before its row's result arrived waits in a bounded buffer (4,096,
  oldest dropped, emptied when the attack ends) and is counted when the
  row comes; when the attack ends, and after a
  notice flood (`OastResync`), the tab recounts its payloads from the
  store. Rows only move when the table is sorted by Interactions (most
  first).
- **Jump:** `i` (`[results]`), the results menu row `Show Oracle
  interactions` or a click on the count opens the Oracle tab's
  Interactions view filtered to the row's payload. A row without one:
  toast `No Oracle payload in this result`. The click target is the
  non-empty cell only (accent bold reads as a link); a click elsewhere
  on the row selects as usual. Back is the tab strip / `Go to Ritual`; the
  Oracle filter stays until `x`.
- **No in-row interaction list: decided, keep.** The detail pane stays
  Request / Response (interactions live in the
  Oracle tab); the jump lands on a filtered view that already has
  the detail pane, copy and Recast. A second interaction list inside
  Ritual would duplicate it at a fraction of the width.
- **Two Oracle sets** (Paired / Combinations with two such
  sets): the jump prefers the first payload that has hits (else the
  first), and the results menu shows one row per set (`Show
  Oracle interactions · set 2`); fold 5, built in the K6 fix round.
- **Persistence:** interactions and payload notes persist with the project
  (K4), so the Oracle tab still names `Ritual #2 · request 37`
  after a restart, also for payloads older than its newest-500 payload
  list (QA-111: their notes are looked up by id). Ritual tabs and results are session-only (§11 Q5),
  so the row-side correlation is for the session.

### 8.2 Baseline, run shape and compare (QC3)

One results table for every attack (a Quick Cast is an ordinary attack);
keys below are action ids, the live binding is what the UI shows.

- **Baseline row.** Options › `[x] Send the unmodified request first
  (baseline)` (core `AttackOptions::baseline`; **on** by default for Ritual
  tabs and for Quick Cast, off in the core library default). The template
  is sent once before any payload request, through the same scope decision
  and confirmation, recorded in history like any row. It is row `0`, payload
  `baseline` (muted), pinned first in every sort, passes every filter, and
  is **not counted** in `37/300`, the `Results N` label, `· n of m`, the
  `Replace N results?` question or the toasts. A baseline that fails shows
  its error and every `Δ` reads `?`; the run continues.
- **Columns** `W` (words: runs of non-whitespace bytes of the body; space,
  tab, LF, VT, FF, CR separate), `L` (lines: LF-separated segments, a
  trailing LF ends the last line, CRLF counts once; an empty body is 0),
  both of the de-chunked, content-decoded body (R1 `decode_body`, at most
  4 MiB, the raw bytes when decoding fails; QC4), computed in core when
  the response arrives; the similarity and the reflection check read the
  same decoded body. `Δ`, the comparison with the baseline
  (core `ritual::metrics`; similarity is the matcher module's bounded
  byte-trigram Jaccard ratio): `=` same status, same length and ≥ 98 %
  similar; `~` same status, length within the noise margin
  (max(16 bytes, 2 % of the baseline's)) and ≥ 80 % similar; `≠` anything
  else (status changed, no response, past the margin, < 80 %); `?` the
  baseline got no response; `·` the baseline itself; blank without a
  baseline. `≠` is bold `warn`; the glyph carries the meaning without
  colour. Sorting by `Δ` orders by distance (class, then dissimilarity,
  then the length difference; most different first).
- **`◆` column** (2 cells): `◆` the row's transaction has a Canary hit
  (the engine's by-transaction index, polled since a cursor; hits that
  land after the attack ends are picked up for 5 s), `r` the payload is
  reflected: the generator's payload, the processed one or the bytes as
  inserted occur in the response (header values except `Content-Length`,
  `Date`, `Expires`, `Last-Modified`, `Age`, `ETag`, `Transfer-Encoding`,
  then the body; first 1 MiB) **more often than in the baseline's**, so a
  one-byte payload the page always contains is not a reflection.
- **Outliers** (only with ≥ 5 payload rows; recomputed once per batch in
  O(rows)): the status (or "no response") is not the run's most common;
  the length is off the most common length **and** off the baseline's by
  more than the same noise margin; the time is above median + max(5 ×
  MAD, 50 ms). An outlier row is **bold** with `▌` in the first cell (the
  selected row has `▸` there, its `▌` in the second cell unless an A / B
  mark takes it, and keeps the bold; so without colour too), row 1 says
  `· N outliers`, the `outliers` chip shows them only,
  `{ritual.outlier_next}` / `{ritual.outlier_prev}` select the next /
  previous one (wrapping). When the attack ends with outliers and the
  operator has neither moved the selection nor changed the sort since the
  start, the first outlier (view order, no re-sort) is selected and
  scrolled into view; either way the end toast reads `N outliers[ · E
  errors] · {ritual.outlier_next} next · {ritual.compare_baseline} vs
  baseline` (the last part only with a baseline) instead of `Attack #N
  finished`.
- **Chips** (AND'ed with the rest): `differs` (`Δ` is `~` or `≠`), `refl`
  (reflected or a Canary hit), `outliers`, drawn before the status chips
  so a narrow table drops the status chips first.
- **80 columns.** Required: `#`, Payload, Status, Length, `Δ`, `◆` (and
  Interactions in an Oracle attack); then, while they fit, Time, `W`,
  `L`, the grep columns, Error, Extract (so Extract goes first, then
  Error, grep, `L`, `W`, Time). Everything hidden stays sortable
  (palette `Sort results by words / lines / difference from the baseline /
  reflection`) and filterable, and the Response pane's title carries the
  selected row's detail, `Δ` first with its glyph named: `Response · Δ ~
  close 96% · 312 W · 14 L · reflected · ◆ canary · outlier: time`.
- **`Δ` legend.** From 100 columns the Results pane's bottom border
  carries, muted, `Δ: = same · ~ close · ≠ differs · ? no baseline` (runs
  with a baseline); at 80 the Response title names the selected row's
  (`Δ ≠ differs`).
- **Send to Recast** (`{recast.send_to}`, the row menu) works on any row
  with a stored exchange, loaded or not: the record is loaded and the
  preloaded Recast tab opens when it arrives (the row's exact request,
  payload applied; never cast). A row without one toasts `No stored
  exchange for this row`; moving the selection first drops the pending
  send.
- **Compare (Scry).** `{ritual.mark}` marks the selected row `A`, then
  `B` (again unmarks, a third is refused, unmarking A promotes B; moves
  down), drawn in the row's second lead cell; the title says `· N marked`
  and the hints become `{scry.compare} compare · {ritual.mark}
  mark/unmark`; `{scry.compare}` opens Scry on them (labels `Ritual #<tab>
  · <row> <payload> · <status>`). `{ritual.compare_baseline}` (row menu
  *Compare with baseline*) marks the baseline A and the selected row B and
  opens Scry in one step. Marks go with the results (a new start).
- **Row menu** adds *Compare with baseline*, *Mark as A / B for compare* /
  *Unmark A*, *Compare marked rows* / *Compare A with this row*, and
  *Filter ▸* (Differs from baseline, Reflected / Canary hit, Outliers only,
  Errors, Grep match, Clear results filters; ticked when on).

## 9. Starting, scope and quitting

Start (`Ctrl+Enter` kitty, `F4`, `▶ Start`, palette) checks the target
(opens the target bar if unset), points (`Add a point first · Alt+A adds one`)
and the sets, then asks the engine. The engine checks scope before
anything is sent:

- in scope: runs; the view switches to Results;
- excluded: refused, Error toast `Not started · <host> is excluded from
  scope…`;
- out of scope (an empty scope included): the app dialog below.

**Out-of-scope dialog (changed, request 1).**

```
┏ Attack a host out of scope? ━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃                                                        ┃
┃         https://victim.test:8443 is not in scope       ┃
┃             18 requests will be sent there             ┃
┃       Add it to the scope to skip this question        ┃
┃        Tab, Enter starts it · Esc sends nothing        ┃
┃                                                        ┃
┃             [ Start attack ]   [ Cancel ]              ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- Title, the three lines and the buttons are approved as built. The
  confirm button is `danger`; **Cancel is selected**. Long hosts wrap
  rather than cut (dialog hardening, separate item).
- **Start chords do not confirm** and there are **no letter
  accelerators**, with a **1 s input grace** — the same treatment as
  the Oracle privacy dialog (`oracle.md` §12.2 R1). Verified
  in the pty at `2650919`: the dialog was armed with the Start chords,
  so `F4 F4` typed 50 ms apart sent all 18 out-of-scope requests. A
  scope check that a double tap skips is no check. **Built at
  `8462d04`**, with real-engine tests: `F4 F4`, `Ctrl+Enter` twice and
  `y`, inside and after the grace, open no connection; a click inside
  the grace is swallowed; `Tab, Enter` starts. Esc cancels at any
  time, inside the grace too, and a click in the grace leaves no state
  behind that could make the next Esc inert (QA-37). The dialog also
  arrives asynchronously (engine round trip, and `ConfirmWhenFree` can
  defer it behind another dialog), which is the R1 type-through case.
- Cancel toasts `Attack not started · nothing sent`.
- With an empty scope, line 3 reads `Your scope is empty · add this host
  to skip this question` (request 16).

**Starting again (changed, request 2).** Start on a tab that has results
asks first: **Replace 300 results?** / `The requests stay in Proxy ›
HTTP history` / key line `Tab, Enter replaces them · Esc keeps them` /
`[ Start attack ] [ Cancel ]`, Cancel selected, no letters, the Start
chord does not confirm. It comes before the scope question; Cancel
toasts `Attack not started · results kept`. Built at `8462d04`. A new
tab per attack (the equivalent of a new window) is request 8.

Quitting while an attack runs lists `1 Ritual attack will stop` in the
quit dialog. Closing its tab asks first and cancels it. The tab set lives
for the session only (§11 Q5); the quit dialog says so (request 17).

### 9.1 Status-bar hints

| Pane / state | Hints, highest priority first |
|---|---|
| Template, Positions list | `M-A add point` · `F4 start` · `M-Right view` · `^N new tab` (`Alt+A` works from the list too) |
| Payloads, Options | `F4 start` · `M-Right view` · `^N new tab` |
| Results table and viewers | `o outlier` (with outliers) · `b vs baseline` (with a baseline) · `s sort` · `^R Recast` · `M-Right view` (QC3 review U1, provisional `b` / `o`: they lead, and at 80 columns the pinned `^P palette` gives way before they do) |
| Results table, rows marked for Scry (QC3) | `{scry.compare} compare` · `m mark/unmark` · `s sort` · `^R Recast` |
| Results table, Oracle attack, selected row has hits (K6 review request 1) | `i interactions` · `s sort` · `^R Recast` · `M-Right view` |
| any pane, attack running | **the pane's own hints without `F4 start`** (built at `8462d04`; Pause and Cancel live in the view strip) |
| no tab | `^N new tab` |
| target, rename or form field open | `Esc cancel` |

Then `M-M menu` where the pane has a menu, and the pinned `^P palette`.
`F4 start` shows `^Enter start` with kitty. `shell.md` §4 carries these
rows (request 7, done at the sign-off). At 80×24 the bar keeps the first
three or four (`theme.md` §10 give-way order), e.g. Template `M-A add point
· F4 start · M-Right view`.

## 10. Toasts and empty states

| When | Copy | Cells |
|---|---|---|
| Send to Ritual | `Sent to Ritual #3 · Alt+4 shows it` (the live `tab.select.4` key; without one, the default since 2026-11-08, just `Sent to Ritual #3`) | 36 |
| … with a selection | `Ritual #3 · 1 ¤ · Alt+4 shows it` (likewise `Ritual #3 · 1 ¤`) | 34 (37 at `#999 · 99 ¤`) |
| Selection refused | `Ritual #3 · selection is not a point` (Warn) | 36 |
| Ctrl+I inside Ritual | `Sent to Ritual #4 · 2 ¤` | 25 |
| Finished / cancelled / failed | `Attack #3 finished · 2 errors` (Success) / `Attack #3 cancelled` / `Attack #3 failed · …` (Error) | |
| Auto points / Clear points | `Marked 7 positions` / `Nothing to mark · select text, add point` / `Cleared 6 positions` (request 3) | |
| Esc while running | `Attack running · Alt+K cancels` | 30 |
| Start, then Cancel on a question | `Attack not started · nothing sent` / `Attack not started · results kept` | 33 |
| Row cap hit (Warn) | `Ritual #3 table full · rest in history` (request 20; as built `… · later results are only in history`, 58 cells) | 40 (42 at `#999`) |

The send-to toasts are approved. Dropping `Sent to` in the selection
variant keeps the worst case under 44 cells (`shell.md` §5) and is
accepted. `Alt+4` is filled from `tab.select.4`, a hard-coded tool
index; it must follow the tool's position (request 18). There is no
`Go to Ritual` chord: `Alt+Shift+I` is Go to intercept, and `Alt+4` was
enough. Since 2026-11-08 `Alt+1…9` have no default key, so the hint is
dropped unless the user binds `tab.select.4`.

### 10.1 Empty states (request 6)

| Where | Headline | Teaching |
|---|---|---|
| Template, no tab | `No attack yet` | `{ritual.send_to} on any message sends it here` · `The selection becomes a payload position` |
| Positions, no tab | `No positions yet` | `{ritual.tab_new} opens a blank tab` (dropped while unbound; going to Ritual never makes a tab, so this is what the navigation menu's `i` shows with none, user decision 2026-11-27) |
| Positions, tab without points | `No positions yet` | `Select text in the template` · `and press {ritual.add_point}` · `or {ritual.auto_points} marks parameters` (request 21; built as `… marks every parameter`, which wraps in the 28-cell list at 80×24) |
| Payloads / Options, no tab | `No attack yet` | `{ritual.send_to} on any message sends it here` · `{ritual.tab_new} opens a blank tab` (built) |
| Results, never started | `No results yet` | `{ritual.start} starts the attack` |
| Results, starting / confirming | `Waiting for the first response` / `Confirm the target to start` | |
| Results, rejected | `Not started` | the reason, cleaned |
| Results, filtered to nothing | `No matching results` | `{n} hidden · {ritual.filter.clear} clears filters` |
| Viewers | `Select a result` / `Loading…` / `Not recorded (history is off)` | |

A send from a message with no selection lands with zero ¤, so the
Positions empty state is the first thing a user sees; it must name
Auto points.

## 11. Answers to the implementer's questions

1. **Keys: accepted.** Every chord is legacy-deliverable (Alt+letter is
   `ESC <letter>`, Alt+arrows are `CSI 1;3 C/D`, F4 is `SS3 S`), none
   is `Alt+O`, `Alt+[` or `Alt+]`, and the chains `global > ritual >
   editor`, `global > ritual > list`, `global > ritual > results >
   list` and `global > ritual > text_input` have no conflict: `[editor]`
   binds Alt+C/Z/L/↑/↓, `[results]` binds bare `s S x`, `[list]` bare
   `j k g G /`. The macOS Option-as-Meta note applies to all of them.
   - `F4` and not `F5` for Start, **deliberately**: F5 is Recast's Cast request,
     and a Recast habit must never start an attack. Write that in the
     keymap comment (request 7).
   - `Ctrl+Enter` needs kitty; without it the terminal sends Enter, which
     inserts a line break in the template. Labels already hide it (strip
     and hints show `F4`, help lists `Ctrl+Enter (kitty)` second);
     accepted.
   - **`Alt+←/→` = view, accepted.** The pair now means "step through
     this tool's main sequence": Recast history, Oracle request /
     response, Ritual views. No chain has two meanings, because
     Ritual has no send history and its result viewers are side by
     side. Write the rule in `interaction.md` §3 (request 7).
   - Pause `Alt+P` and cancel `Alt+K` need no confirmation: pause is
     reversible and cancel keeps every result received.
2. **Esc does not cancel: keep.** It differs from Recast's Esc, and
   that is right: a Recast send is one request, an attack can be
   hours. The toast names `Alt+K`; it must fire in every view
   (request 14).
3. **No Reopen closed tab: accepted**, with the close confirmation.
   Reopen comes with persistence (request 17).
4. **Starting again replaces results: changed.** Ask first now
   (request 2); a new tab per attack later (request 8).
5. **Session-only tabs: accepted for now**, but say it: the quit dialog
   lists `Ritual tabs are not saved` when any tab has points or
   results (request 17).

## 12. Review result (`2650919`)

**UX CHANGES REQUESTED [F-UI]**

Fix now:
1. **Out-of-scope dialog: a double tap must not skip it** (§9). Build it
   like the Oracle consent dialog: `Dialog::confirm` with Cancel
   selected and the danger button, **no trigger** (Start chords do not
   confirm), `accelerators = false`, a 1 s `grace`, key line `Tab, Enter
   starts it · Esc sends nothing`. Tests: `F4 F4` within 50 ms sends
   nothing (engine attack count 0); `y` is inert; Enter cancels; a click
   on `[ Start attack ]` within the grace is swallowed, after it starts
   the attack. Update `attack_against_a_local_echo_origin_streams_results`
   (it presses `y`).
2. **Start on a tab with results asks first** (§9): `Replace N
   results?`, Cancel default, no trigger, no grace needed (synchronous).
   When the target is also out of scope, this question comes first.
3. **Clear points and Auto points toast their counts** (§5, §10): `Cleared 6
   positions`, `Marked 7 positions · replaced 2`. Clear points with no points:
   `No positions to clear`.
4. **`#` is 1-based** in the Results table and everywhere the index is
   shown (menu, copy, toasts). Snapshots update.
5. **Running hints** (§9.1): keep the pane's hints while an attack runs;
   drop the `RUNNING_HINTS` override. Snapshot Results at 80×24 while
   running shows `s sort · ^R Recast`.
6. **Empty states** (§10.1): Payloads/Options teaching lines; Positions
   names Auto points. Copy only.
7. **Docs**: `shell.md` §4 Ritual rows → §9.1 here; `interaction.md`
   §3 policy table gains *Start attack* `Ctrl+Enter` (kitty) / `F4` and
   the `Alt+←/→` rule (§11 Q1); keymap comment says why not F5;
   `KEYBINDINGS.md` "Esc never cancels" is fine as is. The ux-engineer
   does the `shell.md` and `interaction.md` edits with the sign-off.

Fold into later items:
8. **F+**: optional new tab per attack (`[ritual] new_tab_per_attack`,
   convention parity): Start on a tab with results clones the configuration
   into `<title> (2)` and runs there; no question then.
9. **F+**: Clear points / Auto points / Del on a point are one undo step in the
   template editor (`Ctrl+Z` restores the points).
10. **F+** (core `discover`): Auto points per §5 — parameters, cookies, path
    segments; headers only via *Auto points including headers*; never
    hop-by-hop, `Host`, `Content-Length`.
11. **F+**: auto-select the top row of the current sort (§8), not the
    first arrival.
12. **F+**: `Enter` / double click on a result focuses the Response
    viewer.
13. **F+**: `/` text filter over Payload, Error and Extract, with the
    history field rules (`proxy-history.md` §4: Esc restores, Enter and
    blur keep), drawn after the progress text on row 1.
14. **F+**: the `Esc` toast in every view while an attack runs (as built:
    Results only).
15. **F+**: no progress bar before the first start (row 1 = chips only).
16. **F+**: empty-scope wording of the out-of-scope dialog (§9).
17. **F+**: quit dialog line `Ritual tabs are not saved`; Ritual
    tab persistence and `Reopen closed tab` (`Alt+Shift+T`) together,
    once payload sets serialise.
18. **J1**: the send-to toast names the tool's real `Alt+<n>` (from the
    tool order, not `tab.select.4`).

## 13. Fix-round re-check (at `bd98f8d`)

Commits `668c58c` (core Auto points), `8462d04` (requests 1–7, folds 10–12),
`77b0ed1` (bounded notices, shutdown cancel, row cap). Checked: the
diffs, the 11 `ritual_*` snapshots (80×24, 120×40, positions empty,
hostile results), the real-engine tests in `tools/ritual/tests.rs`,
`keymap.default.toml` `[ritual]`.

| # | Request | Result |
|---|---|---|
| 1 | Scope dialog: no trigger, no letters, 1 s grace, `Tab, Enter starts it · Esc sends nothing`, Cancel selected | done, tests as asked |
| 2 | `Replace N results?` first, Cancel default | done, before the scope question |
| 3 | Clear points / Auto points counts | done (`Cleared 6 positions`, `Marked 7 positions · replaced 2`, `No positions to clear`) |
| 4 | 1-based `#` | done (`▸ 1 admin! · 1`) |
| 5 | `RUNNING_HINTS` removed | done: Results 80×24 running shows `s sort · ^R Recast · M-Right view` |
| 6 | Empty states | done; wording polish request 21 |
| 7 | Docs | keymap comment (why not F5) and KEYBINDINGS.md done; `shell.md` §4 rows and `interaction.md` §3 Start row and `Alt+←/→` rule done with this sign-off |
| 10–12 | Auto points without headers (+ "including headers"), top-of-sort auto-select, Enter → Response | done |
| — | 200k row cap, `· N not kept` | accepted (§8); toast wording request 20 |

Still folded: 8, 9, 13–18 as in §12 (14: the `Esc` toast still fires in
Results only; 15: row 1 still shows `0/0 · idle` before a start; 16:
empty-scope wording not built). New folds, polish only:

20. **F+**: row-cap toast within 44 cells: `Ritual #3 table full ·
    rest in history`.
21. **F+**: Positions empty state line 3 `or {ritual.auto_points} marks
    parameters`, so it fits one line in the 80×24 list pane.

**UX SIGN-OFF [F-UI]**

## 14. K6 review: Oracle payloads (at `6b9f478`)

Commits `6c72396` (build) and `0db902b` (QA). Checked: §6.1 and §8.1,
`oracle.md` §8, the snapshots `ritual_oracle_results` and
`ritual_oracle_payloads_off` at 80×24 and 120×40, `oracle_tests.rs`
(state, mouse jump, real engine 5-request correlation), the `[results]`
keymap block, `docs/KEYBINDINGS.md`. No build (review constraint).

Per-tab checklist:

1. **Obvious what to do next:** Payloads view is clear (`Count`,
   `Custom data`, muted `A fresh payload for every request`). The off
   state names the problem but not the fix, and the refusal toast runs
   to 60 cells (request 3).
2. **Keyboard and mouse:** `i`, results menu row and click on the count
   all reach the same jump, tested by key, menu and mouse. Header click
   sorts Interactions most first; the `hits` chip is a click target and
   a palette action. Parity holds.
3. **Discoverable:** help, palette and menu list the jump; the status
   bar does not (request 1). At 80×24 `M-M menu` is already given way,
   so a user on a small terminal sees no trace of `i`.
4. **Consistent:** column after Length, chip after `match` and AND'ed
   like it, Desc-first sort like Length/Time, `accent` bold like other
   link-like cells, toasts `what · next step`. Terminology: chip `hits`
   vs column `Interactions` decided (§8.1).
5. **Sizes:** 120×40 good. 80×24: chips and column fit, but the Payload
   column (20 cells) shows the same correlation-id prefix on every row
   (request 2); `Interactions` at 13 cells cuts a three-kind label
   (request 4).

Implementer's gaps, decided: in-row interaction list, not built, keep
(§8.1); two sets open the first payload, accepted, fold 5; `hits` vs
`Interactions`, keep, palette fold 6; no `i` hint, fix now (request 1).

Fix now:

1. Status bar, Results table of an Oracle attack when the selected
   row has hits: `i interactions` leads (§9.1). At 80×24 the give-way
   order then keeps `i interactions · s sort · ^R Recast` and the
   pinned `^P palette`. Update the `ritual_oracle_results` snapshot
   with a row selected (row 2) and add a hint assertion; rows without
   hits keep today's hints.
2. Payload cell in an Oracle attack elides from the left
   (`…k612.oast.test`, §8.1). Snapshot at 80×24 must show distinct
   tails per row.
3. Off / starting / stopped: a muted next-step line under the `✗` row,
   and the refusal toast reworded within 48 cells (§6.1). Test the three
   toast strings and their widths.
4. Interactions column 16 cells (§8.1); a test that `1 DNS HTTP SMTP`
   renders whole at 80×24.

Fold (K6+ or the next Ritual item):

5. Two Oracle sets: jump to the first payload with hits; one menu
   row per set.
6. Palette label `Toggle results filter: hits (Oracle
   interactions)`, so typing `hits` finds the chip's action.
7. A 80×24 snapshot of the unreachable warning row (`⚠ Server
   unreachable · hits arrive once it is back`, 50 cells: check it fits
   the 80-column value column).
8. The E3 menu folds assigned to K6 (`oracle.md`, E3 menu review
   1–4) did not land with K6; they carry to the next Oracle item.

**UX CHANGES REQUESTED [K6]**

## 15. K6 fix-round re-check (at `9d19bc5`)

Commits `f53b3e1` (requests 1–4, QA-110..112, folds 5–7) and `8230602`
(QA docs). Checked: the diff, the five `ritual_oracle_*` snapshots
(results and payloads-off at 80×24 and 120×40, unreachable at 80×24),
`oracle_tests.rs`, `oracle/tests.rs` (QA-111) and
`oracle/render.rs`. No build (review constraint).

| # | Request | Result |
|---|---|---|
| 1 | `i interactions` leads when the selected row has hits | done: `ritual_oracle_results` has row 2 selected (`▸ 2`). At 80×24 the bar reads `i interactions · s sort · ^R Recast · ^P palette`, the exact give-way order asked for. The test checks that row 1 (no hits) has no `interactions` hint and row 2 does, at both sizes |
| 2 | Payload cell cut from the left | done: `…aaak601.oast.test` … `…aaak645.oast.test`, a distinct tail per row at 80×24. The unit test also checks that other attacks keep the right cut |
| 3 | Next step under `✗`, toasts ≤ 48 | done: muted `Alt+Shift+C shows how to turn it on` (`Look::Keys`, from the live `oast.show`). Toasts are 42–44 cells and the test checks their width |
| 4 | Interactions 16 cells | done: `INTERACTIONS_W = 16`; `3 DNS HTTP SMTP` renders whole at 80×24 |
| QA-110 | no client + unreachable | done: `✗ Oracle not registered · server unreachable` (50 cells, fits the 61-cell value column at 80×24), muted `Start works once the server answers`, and the toast `Oracle not ready · server unreachable` (42). Start does not start and shows Payloads, as for the other blocks. That differs from QA's "keep the view" and is the better choice, because the reason is on that view. With a client registered it only warns (`⚠`, no `✗`, snapshot `ritual_oracle_payloads_unreachable_80x24`) |
| QA-111 | notes of payloads older than the newest 500 | done: one lookup by id per unknown payload, none while it is pending or once known, and stale answers are ignored. Strip `Payloads 500+`, pane title `Payloads · newest 500` |
| QA-112 | Count bounds | done: `Set 1: Count must be at least 1` under Requests and as the Start refusal (for Null payloads too). The field refuses `At most 1,000,000 · each records a payload` and leaves the value unchanged |
| 5–7 | folds | done: the jump prefers the payload with hits, one menu row per set; the palette label contains `hits (Oracle interactions)`; the unreachable row has an 80×24 snapshot |

Checklist: (1) every block names its cause and its next step; (2) the
jump has key, menu and click parity, as tested in §14; (3) `i` now has a
status-bar hint at every size; (4) toasts follow `what · next step`,
and the `500+` wording is the same on the strip and the title; (5)
80×24 holds and 120×40 is unchanged.

Accepted as built: the `Starting` toast (`Oracle not ready ·
answer its notice`) does not name the key, because the `✗` line above
it does. The `Set 1:` problem row under Requests repeats the `✗`
reason, as decided in §6.1.

Still folded: 8 (the E3 menu folds 1–4 in `oracle.md` carry to
the next Oracle item).

**UX SIGN-OFF [K6]**

## 16. Chaos findings: request cap, number fields, Add to scope (2026-11-29)

As built for CQ-11, CQ-7 and CQ-4 (`docs/chaotic-qa/ISSUES.md`).

- **Request cap.** One attack sends at most 100,000,000 requests
  (`hexe_core::ritual::MAX_REQUESTS`). The engine refuses a larger plan
  before the scope question and before anything is sent. The old refusal
  only fired above `u64::MAX`, so `To` = `9223372036854775807` on two
  points (18,446,744,073,709,551,614 requests) started.
- The count line and the view strip read `too many requests · max
  100,000,000` above the cap.
- Start above the cap asks nothing: toast `Not started · max 100,000,000
  requests` (Warn), and the Payloads view is shown with its selection as
  it was. A wordlist counted at start that turns out too large is refused
  by the engine with the same toast and also returns to Payloads.
- **Number fields.** A whole number that does not fit says `Too large ·
  max 9,223,372,036,854,775,807` (From/To; `Too small · min
  -9,223,372,036,854,775,808` below), `Too large · max
  18,446,744,073,709,551,615` for the unsigned fields. `Must be a whole
  number` is only for text that is not one. The field stays open; the
  error toast is taken away once a valid value is entered or the field is
  closed. The rejected text stays in the field, selected, so typing
  replaces it. A negative Step says `Step must be at least 1`, as 0 does.
- **Out-of-scope dialogs** (Ritual and Quick Cast, which share the line
  and the keys): line 3 reads `Add to scope adds the host · then press
  Start again`, the key line `Tab, Enter starts it · A adds to scope · Esc
  cancels` (52 cells), and a third button `[ Add to scope ]` sits between
  `[ Start attack ]` and `[ Cancel ]` (letter `A`; Cancel stays the
  default, the grace still applies). It drops the waiting attack, returns
  the tab to the view Start was pressed in, and adds the host through
  Target's scope path (the first include asks `Start the target scope?`;
  the change is undoable in the Map). It never starts the attack: Start
  does, without the question.

## 17. Tree schema (ST5, as built)

Ritual as nodes, built by `crates/hexe-tui/src/tools/ritual/tree.rs`, pinned
by `tree__ritual__{empty,positions,payloads,results}` and the captures
`docs/design/captures/tree__ritual__*.txt`. Keys after `#`, actions in `{}`;
`«…»` is the target's text (`Origin::Target`). Ported as it is (no visual
change). The view's own chain is the focus path's (`list` → `results` →
`ritual` on the table, `editor` → `ritual` on the template and viewers,
`text_input` → `ritual` while a field is open).

```text
Place(ritual) "Ritual" = <view> ctx=ritual                         #ritual
├─ TabList "Attacks" count=N   (drawn by the shell's context line)  #attacks
│  ├─ Tab "#<id>" = «title» [selected] {mouse.ritual_tab}           #attack-<id>
│  └─ Button "New attack" {ritual.tab_new}                          #new
├─ TabList "Views" → Tab "Positions" | … | "Results" = <requests>   #views
│     {ritual.show_<view>}
├─ Toolbar "Attack"                                                 #attack
│  ├─ Status "State" = "37/300 · paused"                            #state
│  └─ Button "Start" | "Pause"/"Resume" + "Cancel" {ritual.start | ritual.pause, ritual.cancel}
├─ (Positions) Button "Target" = «https://a.test:443» {ritual.edit_target}   #target
│  Region "Template" = <title> → RequestView(editable) ctx=editor   #template/editor
│  Region "Positions" = <title>                                     #positions
│  ├─ Toolbar "Position actions" → Add / Clear / Auto points        #actions
│  └─ List "Position list" ctx=list count=N                         #list
│     ├─ ListItem "Attack" = <type> → Button Previous/Next          #attack-type
│     ├─ ListItem "Encode payloads" = <state> → Previous/Next       #encode-all
│     └─ ListItem "Position k" = «name» — <place · encoding>        #insertion:<start>-<end>
├─ (Payloads | Options) Region <title> → List ctx=list count=N@first
│     Heading / Paragraph (notes)                                   #note-<row>
│     ListItem <label> = <value> → Button Previous/Next (‹ ›)      #<field> (`set`, `item(3)`, …)
├─ (Results) Region "Results" = <title> ctx=results                 #results
│  ├─ Status "Progress" = "3/6 · running · 1 err"                   #progress
│  ├─ Toolbar "Filters" → Button <chip> = on|off {ritual.filter.*}  #filter-<label>, #clear
│  └─ Table "Result list" ctx=list count=N@first                    #table
│     ├─ Row "Columns" → ColumnHeader per column {ritual.sort.*}    #header (shed columns HIDDEN in the frame)
│     └─ Row "Request n" | "Base request" → Cell per column         #result-<index> | #baseline
│        (the Interactions cell offers ritual.show_interactions_at)
│  Region "Request" → RequestView (read-only) ctx=editor            #request/viewer
│  Region "Response" = «detail» → ResponseView ctx=editor           #response/viewer
└─ TextInput "Rename tab" | "Target" | <form row> [modal] ctx=text_input   #input
```

No action here is offered to agents (`AgentExposure::Never`): Start, Pause,
Cancel, the points, the form steps and the view switches stay on the keys,
the mouse and the palette; `a11y::allow` lists none of them (pinned by
`no_attack_control_is_agent_runnable`). Every click region the view draws
(panes, rows, steps, buttons, headings, chips, the rename field) is placed as
its node with the press it always had.

## Tutorial checklist
- Main tutorial:  none
- First visit:    none
- Live tip:       none
- Practice:       none
- Last card/help: none
- Data and test:  not needed

Playtest K2 (encoding controls): no tutorial step, tour, tip or practice
task; the tutorial has no Ritual chapter, and the control is now on screen in
the row it changes. Nothing to build.

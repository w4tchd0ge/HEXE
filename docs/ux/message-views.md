# Message panes: the decoded view, saving to a file, the bottom bar and the switch

Playtest 2026-12, items **E6** and **E7**. Lens shell only (rule 11). The
message panes are the request and response panes of Traffic › `proxy`,
Traffic › `all` and Recast (`shell.md` L5, L18; `recast.md`).

## 1. The decoded view [E6, built]

"Response view: option to show the raw response with gzip decompressed."

### 1.1 What it is

A third way to read a response next to `raw` and `hex`: the head exactly
as received, then the body with the transfer and content codings undone
(`chunked`, `gzip`, `deflate`, `br`, `zstd`; `hexe_core::http::decode`).

```text
━ ▸ Response · decoded view (gzip) · bytes on the wire differ ━ raw  decoded  hex  render ━
  1 HTTP/1.1 200 OK
  2 Content-Type: application/json
  3 Content-Encoding: gzip
  4 Content-Length: 46
  5
  6 {"ok":true,"user":"alice"}
```

- It is a **view**. The stored bytes are never changed; Send to Recast,
  Send to Scry, findings, the hex view and Copy as … still take the bytes
  on the wire. The head is not rewritten either: `Content-Encoding` and
  `Content-Length` say what the wire carried, which is why the pane's rule
  says `decoded view (gzip) · bytes on the wire differ` for as long as the
  view shows something the wire did not carry.
- **Where the switch is.** The response rule's view switch gains
  `decoded`: `raw  decoded  hex  render` (Traffic › `proxy`), `raw
  decoded` (Traffic › `all`) and `raw  decoded  render` (Recast). A click picks it; `view.decoded` (title `View: decoded
  (content coding undone)`, no default key, `keybindings.md` §3.11) picks
  it from the keyboard and the palette, and picks `raw` again when it is
  already on. The Space menu's view rows list it while a message view is
  open. The choice is per tool and lasts for the session: moving to
  another row keeps it.
- **Room.** The switch item is drawn where it costs the rule's title
  nothing (from about 60 cells of pane). On a narrower pane the response
  pane's menu has the row `Decoded view` (ticked while on) and the palette
  has `view.decoded`. While the view is on the label comes first: the
  switch shrinks to `raw  decoded` before the label is lost.
- **Requests** keep `brief  raw  hex`: a compressed request body is rare
  and the request pane of Recast is an editor (a view that differs from
  the bytes cannot be edited). Follow-up if asked for.
- **The peek** (the small pane under the list below 100 columns) shows
  brief or raw only, as today; `view.decoded` there says `The peek shows
  brief or raw · Enter for decoded`.

### 1.2 States and copy

| State | Rule title | Body |
|---|---|---|
| nothing to decode (no coding, or the body is empty) | unchanged (`Response · 97 B`) | the raw bytes; `decoded` is the lit switch item |
| decoding (large body) | unchanged | the raw bytes until the answer lands (off the UI thread) |
| decoded | `Response · decoded view (gzip) · bytes on the wire differ`, then `Response · decoded view (gzip)`, then `Response · decoded view`, then `Response · decoded` as the rule gets short | head as received + decoded body |
| cut (decoded body over the bound) | `… decoded view (gzip, cut at 4.0 MiB) …` | a valid prefix |
| stopped (corrupt stream, unsupported coding) | `… decoded view (gzip, stopped: corrupt stream) …` when a prefix decoded; unchanged when nothing did | what decoded before the error, else the raw bytes |

The size and time on the rule stay the wire's (`46 B · 3 ms`); they give
way before the label does.

**Bounds.** The decoded body is cut at 4 MiB (`DEFAULT_VIEW_LIMIT`; a
decompression bomb costs at most that), then the pane shows the first
256 KiB like every message viewer (the label then ends `, first 256 KiB
shown`; with `pretty` on, Traffic shows all of it, §1.6). Decoding runs on the engine's blocking
pool; a stale answer (the row changed) is dropped.

**Copy.** Copy takes what is shown, so in the decoded view it takes
decoded bytes, and the toast says so: `Copied selection (decoded view)`.

### 1.3 Non-colour cues

The lit switch item is bold and underlined as the others; the rule's
label is text. Nothing depends on colour.

### 1.4 Tree schema (rule 10)

Format of `docs/arch/semantic-tree.md` §17. This is the schema of the
**message role** (`crates/hexe-tui/src/ui/roles/message/`, design note
`docs/design/roles/message.md`): one node shape for every place HEXE shows
an HTTP message or raw bytes. `message::spec` builds it from a `Pane` (the
view state) and an `Exchange` (what the verbs act on).

```text
RequestView "Request" = «GET /x HTTP/1.1 · 112» [focusable, focused?, read-only?]   ctx=editor
   entity = request:<history id>           when the exchange has a Traffic row
   {recast.send_to, ritual.send_to}        when the exchange has a request and a target
   {transmuter.send_to, scry.send_to}      an HTTP message (the selection, else the message)
   {exchange.show_in_traffic}              when the exchange has a Traffic row
   {save.request} | {save.response}        its side, whole, when the exchange holds it stored
   {graph.pivot_open}  agent=read          added by the dispatcher on a node with an entity
   {leader.open}                           the Space menu (the same rows as the pane menu)
   TabList "View"                                           #<node>/view
      Tab "brief" [selected?]    {view.brief}    agent=read   (a request only)
      Tab "raw" [selected?]      {view.raw}      agent=read
      Tab "decoded" [selected?]  {view.decoded}  agent=read   (a response only)
      Tab "pretty" [selected?]   {view.pretty}   agent=read   (§1.6)
      Tab "hex" [selected?]      {view.hex}      agent=read
ResponseView "Response" = «HTTP/1.1 200 OK · 1.2 KiB» …      the same, without brief
Document "Message" …                    plain bytes: View is raw | hex; {leader.open} and
                                        {exchange.show_in_traffic} only (no send-to, no save,
                                        no entity: a frame is no request to preload)
```

- **Where it is used**: Oracle's interaction detail, the Canary hit
  viewer, Findings' exchange evidence, the Scanner issue's exchange, the
  Map's opened exchange and its request preview out of the brief glance
  (`map.md` §7.5), the sockets message (plain bytes) and Ritual's results
  viewers. Scry's two sides are not this node (a comparison, one switch
  for both) and take the shared `{view.hex}` / `{view.raw}` all the same. Traffic, Held and Recast draw through the same role and
  keep their own node builders for now (`docs/design/roles/message.md` §6,
  step 8).
- **Keys**: the `editor` context's keys (caret, selection, copy, scrolling)
  and `{view.brief}` / `{view.raw}` / `{view.decoded}` / `{view.hex}`; the
  view is state on the pane, the switch items are its `Tab`s.
  `{exchange.show_in_traffic}` has no default chord (§3.11); Canary's and
  Findings' own ids stay as aliases.
- **Target-controlled text**: the node's value (the first line and size)
  and every byte drawn (`Origin::Target`). The coding names in the decoded
  label come from our own decoder's names, never from the header text.
- **Actions and exposure**: the `View` tabs are `Read` (they change what
  is shown, send nothing, store nothing; `Action::MessageView` is the only
  action of this node `agent_may_run` allows). Every verb is `Never`:
  send-to opens a preloaded tab and sends nothing (rule 9), Save to file
  writes to disk. The node offers one save verb (its side, whole); the
  other parts (headers, body, decoded body) are the pane menu's `Save to
  file` rows. Every tool that shows the node answers Save to file with
  `Exchange::save_source` (the stored messages, never the 256 KiB cut).
  A test runs every verb each tool's node offers against that tool
  (`message::tests::verbs_are_handled`).
- **Bytes**: the viewer holds at most 256 KiB (`VIEW_CAP`); the verbs act
  on the whole stored message. A view never changes the bytes (rule 2).
- **Layout**: the switch sits right-aligned in the pane rule's free run and
  gives way first when narrow. The decoded label's forms are the title's
  give-way: `· decoded view (gzip) · bytes on the wire differ`,
  `· decoded view (gzip) · ≠ wire`, `· decoded view ≠ wire`,
  `· decoded ≠ wire` (`!=` with plain glyphs).
- **Differences that stay**: a host adds its own siblings (Findings' and
  Scanner's side tabs, the Scanner's stops strip) and its own menu rows
  before the shared ones; the sockets view draws no switch (its `hex`
  filter chip is the same setting).

### 1.5 Tutorial checklist (decoded view)

- Main tutorial:  none (the demo shop answers uncompressed; no step needs
  the view).
- First visit:    none.
- Live tip:       none (the switch item is on the rule of every response).
- Practice:       none.
- Last card/help: none (`view.decoded` is in the palette and the help
  overlay, unbound).
- Data and test:  not needed; the tutorial test runs unchanged.


### 1.6 Pretty view (P-DE-8, 2026-12-22)

"JSON arrives as one long line." The view `pretty` draws a JSON or XML body
indented, two cells a level, under the head as it is. **Off by default**; the
choice is per tool (Traffic's request and response, Recast's, Held's) or per
viewer pane and lasts for the session.

- **It is a layout, not a text.** The line breaks and the indentation are not
  in the buffer: every glyph is still its byte. A selection, the caret, a find
  hit, an insertion point and "send selection to" are byte ranges of the
  message in both views, so nothing is mapped back and nothing can be wrong.
  Copy takes the bytes selected (no added breaks); Save, Cast and Forward are
  untouched. Whitespace the body has between tokens is not drawn; a selection
  over it still holds it. An indentation cell points at its line's first byte.
- **Switch**: `raw  pretty  …` on the pane's rule (each pane's items act on that
  pane, whichever has the focus), `{view.pretty}` (again: raw),
  the pane menu's `Pretty view` (ticked while on; a request's stands above
  `Line wrap`; Held's menu fills 24 rows and has none), the palette. No default key.
  On a narrow rule `pretty` gives way first, unless it is on.
- **Marked**: the pane's title says `· pretty view`, the status line `Pretty
  view · line breaks and indents are not in the bytes`.
- **An editable request** (Recast, Held) is read-only while pretty: typing goes
  back to raw with a word and the key is not applied. Replace, undo, Cast
  Settings and the other exact edits work as in raw.
- **A response** with a content coding or chunked framing has it undone first
  (§1.1), and the rule keeps the decoded view's label.
- **When it cannot**, the bytes are drawn as in raw and the status line says
  why: `Not pretty ·` and `the body is cut off`, the byte where it breaks, nested
  too deep (over 256), too large (over 4 MiB or 200 000 lines), or a coded
  request body. A viewer that holds only the start of a long message says that
  instead: `only the first 256 KiB are shown here`. Held shows a coded body as
  received, so it says `the body is compressed or chunked`.
- **Long messages**: Traffic (`proxy` and `all`) gives its viewers the whole
  message, up to 4 MiB, while `pretty` is on, and the first 256 KiB otherwise.
  The other viewers keep their first 256 KiB. A body that is neither JSON nor XML is raw without a note.
- **HTML is not indented**: whitespace is content there, so breaks between
  tags would show a page that is not the one received.
- **Cost**: the lines are found with the highlighting, on the blocking pool for
  bodies over 256 KiB; until they land the pane shows raw.
- **Peek**: brief or raw only (`The peek shows brief or raw · Enter for
  pretty`).

Tree: the message node's `View` list gets `Tab "pretty" {view.pretty}
agent=read` between `raw`/`decoded` and `hex` (HTTP messages only); Held's
message node now has a `View` list `raw  pretty`. Everything drawn stays
target-controlled text.

Tutorial checklist: main tutorial none, first visit none, live tip none (a tip
on the first long JSON line is a follow-up if the user wants it), practice none,
last card none.

## 2. Save to file [E7, built]

"Response context menu: `save` → whole response / response body / etc."

### 2.1 What can be saved

For the request and for the response of the shown exchange, four choices
(`hexe_core::http::save`):

| Row | Bytes written |
|---|---|
| `Whole message…` (a request: `Save request to file…`, §2.2) | every byte as received (head and body) |
| `Headers…` | the start line and the headers, with the blank line that ends them |
| `Body as received…` | the body bytes as they were on the wire (still chunked or compressed if they were) |
| `Body, decoded…` | the body with chunk framing and content codings undone |

The bytes are always the stored message's (never a pane's cut view, never
the decoded *view* of §1). In Recast the request is the request as the
pane shows it (the draft, or the attempt shown).

A draft is saved as it would be sent: a value still open in a Cast Settings
field is written first, and `Content-Length` is the body's when Recast's Auto
length is on. A held message is saved as Forward would relay it, whole also when
the pane shows only its start.

A decoded body is written whole or not at all: over 64 MiB decoded
(a decompression bomb), a corrupt stream or a coding this build cannot
undo is refused with the reason and `save the body as received`; no cut
file is ever written under the full name.

### 2.2 Where

- The **context menu** of a request or response pane in Traffic › `proxy`,
  Traffic › `all` and Recast: a row `Save to file ▸` with the four rows
  for that pane's message (three for a request: the whole one has its own row,
  next).
- **`Save request to file…`** (P-DE-9, 2026-12-22) stands beside `Copy as curl
  command` and `Copy as HTTP request` in the menus of Traffic (rows and panes),
  Recast and Held, so the ways to take a request to another tool are in one
  place and in the same words. In Held it saves the message as edited; a held
  response says `a response` there. The palette finds these rows by `export`
  and `sqlmap` too.
- **The file for `sqlmap -r`**: `save.request` writes the raw request (request
  line, headers, blank line, body), the form sqlmap's usage documentation shows
  for `-r <file>`. The file does not say http or https: for an https target add
  `--force-ssl`; the prompt says `https · sqlmap needs --force-ssl` and the
  saved toast repeats it. A length left as written that is not the body's is
  named there too (`Content-Length does not match the body`). sqlmap also reads a `*` in the file as an injection mark.
- The **palette**: eight actions, `save.response`, `save.response_headers`,
  `save.response_body`, `save.response_body_decoded` and the same four
  under `save.request` (titles `Save response to file…`, `Save response
  headers to file…`, `Save response body to file… (as received)`, `Save
  response body to file… (decoded)`). No default keys (`keybindings.md`
  §3.11). They act on the exchange the active tool shows, whichever pane
  has focus.

Nothing is written before the prompt is confirmed.

### 2.3 The path prompt

The one-line prompt above the status line (the one of `go to id…` and
Pipe to shell), with a second line for its note:

```text
━ Save to file ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
  > /home/u/work/acme/report.json▏
    response · body, decoded · Tab completes
 Save to file │ Enter save · Tab complete · Esc cancel
```

- One field: the shared `LineInput` (`line-input.md`; word delete, select
  all, paste). It opens holding the working directory and the default
  name, the caret at the end. A path longer than the line shows its end
  (`…` marks the cut start), so the file name is always on screen.
- **Tab** completes the path through the engine's path completion (the
  one of Settings › wordlists, playtest K4; off the UI thread): longest
  common prefix, `/` after a directory, `~` kept; several names are listed
  on the note line (the first six, then `…`). A stale answer is dropped.
- **Default name**: the last path segment of the request's URL, with an
  extension by content type when it has none (`report` → `report.json`;
  `.bin` when the type is unknown); a body saved as received and still
  compressed also gets the coding's (`report.json.gz`); the whole message
  is `report.response.http`, the headers `report.response-headers.txt`;
  `index` when the URL has no segment.
- **The name comes from the target, so it is made safe**: only
  `A-Z a-z 0-9 . - _` survive (everything else, `/`, `\`, NUL, control and
  bidi characters included, becomes `_`), leading dots, dashes and
  underscores are dropped (no hidden file, no `..`), and the name is at
  most 96 bytes. What the user types is theirs and is not changed.
- A path that names an existing **directory** saves into it under the
  default name.
- **Enter** writes on the engine's blocking pool: the file is created new
  with mode `0600` (captured traffic may hold secrets). If the file exists
  nothing is written and the note asks: `File exists · Enter overwrites ·
  Esc cancels`; a second Enter on the same path replaces it. Editing the
  path takes the question back.
- **Result**: the prompt closes and a toast names the file: `Saved
  2.1 KiB to …/acme/report.json` (the path cut from the left). A failure
  keeps the prompt open with the reason on the note line (`Not saved · no
  such folder`).
- **Esc**, a right-click or a click outside closes it; nothing is written.

### 2.4 States and copy

| State | Copy |
|---|---|
| nothing shown | toast `Nothing to save · open an exchange first` |
| no response yet | toast `No response to save` |
| no body | toast `Nothing to save · the message has no body` |
| open | note (muted) `response · body, decoded · Tab completes` |
| completion | note (muted) `no match`, `one match`, or the names |
| writing | note (muted) `saving…` |
| exists | note (warn, bold) `File exists · Enter overwrites · Esc cancels` |
| refused decode | note `Not saved · the decoded body is over 67108864 bytes; save the body as received` |
| I/O error | note `Not saved · no such folder`, `Not saved · not permitted`, else the system's words |

80×24: the prompt is three rows above the status line; the path scrolls.
Non-colour cues: the warning note is bold and worded; the muted note is
worded.

### 2.5 Tree schema (rule 10)

```text
Menu "Save to file"                                         #<tool>/<pane>/save
   MenuItem "Whole message…"     {save.<side>}      (a response only: the request's is beside Copy as)
   MenuItem "Headers…"           {save.<side>_headers}
   MenuItem "Body as received…"  {save.<side>_body}
   MenuItem "Body, decoded…"     {save.<side>_body_decoded}
Dialog "Save to file"                                       #save
   Field(Text) "Path" value=«path»                          #save/path
      {SetValue, nav.confirm (save), nav.focus_next (complete), nav.cancel}
   Status «response · body, decoded · …» | «File exists · …» | «Not saved · …» | «saving…»   #save/status
```

- **Keys**: fixed; one prompt at a time (an overlay).
- **Target-controlled text**: the default name in the field is derived
  from the URL (`Origin::Target`, sanitised as §2.3 says) until the user
  edits it; the completion names are local file names (`Origin::Local`,
  escaped when drawn).
- **Actions and exposure**: the save actions write a local file. They are
  `Never` for agents through the tree (writing files where a
  target-derived name is involved stays a person's decision).
- **Layout**: an overlay above the status line; the note line is the first
  to go when the screen is short.
- Today's code: `Overlay::GoToId` with `PromptKind::SaveFile`; no new
  overlay and no new hit-target kind.

### 2.6 Tutorial checklist (save to file)

- Main tutorial:  none (no step writes a file).
- First visit:    none.
- Live tip:       none.
- Practice:       none.
- Last card/help: none (the eight `save.*` actions are in the palette and
  the help overlay, unbound; the pane menus show the row).
- Data and test:  not needed; the tutorial test runs unchanged.


## 3. The bottom bar: size, time, find and replace [F5, built]

Feedback F5 / F5b (2026-12-20): "a bottom bar per message with its size,
the response's time and a search field; find and replace like Kate's".
Code: `crates/hexe-tui/src/ui/roles/message/find.rs` (the bar),
`crates/hexe-core/src/find.rs` (the engine).

### 3.1 What it is

One row under every shown message. Closed it says the size (and, for a
response, the time) and offers the find field; open it is a find row, and
on a message that can be edited a replace row under it.

```text
closed     231 B · 12 ms │ / find
open       [ Regex  ▾ ] / "user":"(\w+)"______  1/3 ‹ ›  Aa  sel     231 B · 12 ms
editable   each match   → "user":"${1}_admin"_  Replace  All   Replaced 1
```

- **One owner of size and time.** The bar says them; the pane's rule and
  the status line do not (the rule keeps the status and `truncated`; the
  status line keeps `Ln, Col · offset`). The size is exact bytes
  (`1,234 B`): lengths get compared. Only a view with no bar keeps them on
  its rule (the Render view, the peek).
- **Where**: every message pane. Editable (find and replace): Recast's
  request, the held message, Transmuter's Input and text panels (PT042-A
  P6). Read-only (find only): Transmuter's Output and hex and JWT panels,
  Recast's response,
  Traffic, the Log, Oracle, Canary, Findings, the Scanner's evidence, the
  Map's exchange and preview, sockets messages, Ritual's results.
- **Modes** (the chip; a menu): `Plain`, `Regex` (capture groups in the
  replacement as `${1}`, `${name}`), `Escape` (`\r \n \t \0 \xNN \\` in
  both fields) and, on an editable message, `Recipe` (each match's bytes,
  or the first capture group's, go through a saved Transmuter recipe picked
  from the library).
- **Switches**: `Aa` match case, `sel` selection only (the selection at
  the moment it is switched on is the scope).
- **Count** `3/12`, `3/10000+` when capped at 10,000 matches; a pattern
  that does not compile shows its reason there, in `warn`.
- **Replace** changes the current match and moves on; **All** changes every
  match as **one undo step**. Bytes in, bytes out (rule 2): nothing is
  re-encoded and `Content-Length` is **not** touched (the cast or forward
  fixes it where that is on, as for any edit). Nothing is sent.
- **Keys** while a field has them (`text_input`): `Enter` next match
  (`Shift+Enter` previous; in the replace field `Enter` replaces), `Tab` /
  `↓` to the replace field, `Shift+Tab` / `↑` back, `Esc` closes and gives
  the keys back to the message. `{find.open}` opens it from anywhere in
  the pane with the selection (one line, at most 256 bytes) as the query.
- **`{find.open}` everywhere** (user decision 2026-12-21, rule 12): the
  dispatcher asks the tree, deepest focus first: the node's own find, the
  `SearchBox` it holds (a message pane), its filter (`nav.search`: a list
  or table), a filter node it holds (a dialog ends the walk). With none on
  the focus path the shown tool is asked for its list filter, then the
  first search box in view takes it (the message beside a list that has
  no filter); else the toast `Nothing to search here`.
- **Large messages** (rule 5): up to 64 KiB is searched at once; anything
  larger, and every recipe replace, runs on the engine's blocking pool and
  the count shows `…` until it lands. The whole stored message is
  searched, also past the 256 KiB the viewer shows; a match out there
  reads `3/12 past the view`.
- **One find for all of Recast's tabs** (PT042-A P4, the user: "the same
  ctrl+F search on one recast view should be kept when going across
  different recast tabs"). Recast holds one bar per **side**: the
  request's and the response's are two searches, as their fields are (only
  the request can be replaced in), and each goes on to the same side of
  the next tab with its text, mode, switches and replace text. The hits
  and the count are the shown tab's (over 64 KiB they come from the
  engine's pool: `…` until then); the tab left loses its marks. A field
  with the keys keeps them. `Esc` closes the side's bar for every tab. A
  `sel` scope belongs to one message's bytes and is dropped; a replace
  still running for the tab left does nothing and says `another tab now ·
  replace again`. A response pane with no bytes (not sent, sending,
  failed, Render) has no bar; it is back on the next tab that has some.
- **Hostile patterns**: a pattern is at most 4 KiB; a regex is compiled
  with 1 MiB size and DFA limits (the `regex` crate has no backtracking);
  bytes are never assumed to be UTF-8.

### 3.2 States and copy

| State | Look |
|---|---|
| closed | `231 B · 12 ms │ / find` (`find` muted; the row is a hit target) |
| open, empty query | the field with its caret; no count |
| searching (off the UI thread) | count `…` |
| matches | `3/12`, the current match bold + underlined, the others in `match` |
| capped | `1/10000+` |
| no match | `0/0` in `warn` |
| bad pattern | the field's node is `invalid`; the count's place names the error, in `warn` |
| read-only message, replace asked | toast `Read-only message · find only` |
| after a replace | note `Replaced 12` (muted) |
| recipe missing or refused, result too large | the note says why, in `warn` |
| pane too low (no row above the bar) | no bar |

Non-colour cues: the current match is bold and underlined (reversed with
`color = "none"`), the open mode is a word on the chip, a switch that is on
is bold and underlined, the focused field has the caret.

### 3.3 Tree schema (rule 10)

Children of every message node of §1.4 (`find::nodes`):

```text
SearchBox "Find" = «query» "3/12" [focusable, expanded|collapsed, focused?, invalid?, busy?]  ctx=text_input   #<node>/find
   {find.open} primary agent=read      {find.next} {find.prev} {find.close} agent=read
   {find.mode} {find.case} {find.selection} agent=never
   {find.replace_field} {find.replace} {find.replace_all} {find.recipe} agent=never   (editable only)
   ComboBox "Mode" = Plain|Regex|Escape|Recipe   {find.mode}
   Button "Previous match" {find.prev}    Button "Next match" {find.next}
   CheckBox "Match case" [selected?] {find.case}
   CheckBox "Selection only" [selected?] {find.selection}
   TextInput "Replace with" = «text» | ComboBox "Recipe" = <name>   (editable only)
   Button "Replace" {find.replace}   Button "Replace all" {find.replace_all}   (editable only)
Status "Size" = "231 B · 12 ms"                                           #<node>/size
```

- **Role**: `SearchBox` is the role of a field that searches what its
  parent shows; the vocabulary test (`capture::vocabulary`) fails on a
  message pane without one.
- **Target-controlled text**: the query and the replacement are the
  user's, but a query seeded from the selection is the target's bytes, so
  both values are `Origin::Target`; the hits are a read-time layer over
  the target's bytes (`Editor::set_hits`, `Theme::find_hit`).
- **Agents**: opening the bar, walking the matches and closing it are
  `Read` (they change what is marked, nothing else; `agent_may_run` allows
  exactly these four); the options and everything that edits are `Never`.
- **Presses** resolve to `Action::PaneFind { response, cmd }` (the pane is
  named, the focus goes there); keys to `Action::Find(cmd)` on the focused
  pane.
- **Reuse**: a host's own "jump to a search hit" opens the bar with a
  query through `Pane::find_text(text)` (or `Find::seed` over a plain
  editor); marking ranges without a bar is `Editor::set_hits(spans,
  current)`.

### 3.4 Tutorial checklist (bottom bar)

- Main tutorial:  none (no step needs a search; the forward step names
  `{proxy.forward}` live, so its new chord shows by itself).
- First visit:    none.
- Live tip:       none (the closed bar's `/ find` is on every message).
- Practice:       none.
- Last card/help: the help overlay and the palette list `find.*` with
  their live keys (generated).
- Data and test:  not needed; the tutorial test runs unchanged.

## 4. One message at a time [PT042-A P14, built]

The user (2026-12-22): "on small terminal sizes, there could be a switch
from request to response to save space". Code:
`crates/hexe-tui/src/ui/roles/message/pair.rs`; hosts: Recast, Traffic ›
`proxy`, Traffic › `all`.

```text
━ ▸ Request  Response · 97 B · 87 ms ━━━━━━━━━━━ raw  decoded  render ━
```

- **When** (`pair::one_fits`, one rule for every host): the request would
  stand above the response and the two have fewer than **24 rows**
  together. Below that each has fewer than ten rows of text between its
  rule and its bottom bar. Side by side both have the full height, so both
  are shown. Recast's `single` layout shows one at every size.
- **Which**: the message focused last; the request first. In Recast a cast
  that goes out shows the response.
- **The switch** is in the rule where the pane's name stands: both names,
  the shown one as the active tab (reverse or underlined without colour).
  A click shows and focuses that message. `Tab` goes from one to the other
  as between two panes, so the keyboard needs nothing new. With the keys in
  Traffic's list `message.switch` changes the message beside it and the
  list keeps the keys, so the arrows walk the responses.
- **Actions**: `message.switch` (the other one), `message.request`,
  `message.response`; none has a default key (`keybindings.md` §3.11).
  Where both messages are shown they move the focus. Elsewhere: toast
  `Works in Recast and Traffic`.

### 4.1 Tree schema (rule 10)

```text
TabList "Message shown" {message.switch} agent=read          #<split or exchange>/message   (only while one is shown)
├─ Tab "Request" [selected?] {message.request} agent=read    #…/message/request
└─ Tab "Response" [selected?] {message.response} agent=read  #…/message/response
RequestView / ResponseView   (the one not shown is `hidden`, as is Recast's divider)
```

Every label is HEXE's; nothing here sends or changes scope.

### 4.2 Tutorial checklist (one message at a time)

- Main tutorial:  none (the mission's steps light `region:request` and `region:response`; at the sizes it is tested at both are shown)
- First visit:    none
- Live tip:       none (the switch stands in the header)
- Practice:       none
- Last card/help: none (`message.switch` is on the `Message shown` node, so help and the palette list it)
- Data and test:  not needed

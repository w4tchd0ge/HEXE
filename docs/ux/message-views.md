# Message panes: the decoded view and saving to a file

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
shown`). Decoding runs on the engine's blocking
pool; a stale answer (the row changed) is dropped.

**Copy.** Copy takes what is shown, so in the decoded view it takes
decoded bytes, and the toast says so: `Copied selection (decoded view)`.

### 1.3 Non-colour cues

The lit switch item is bold and underlined as the others; the rule's
label is text. Nothing depends on colour.

### 1.4 Tree schema (rule 10)

Format of `docs/arch/semantic-tree.md` §17.

```text
Pane "Response" [focused?]                                  #<tool>/response
   state: view=raw|decoded|hex|render, decoded=«gzip»?, partial=«…»?
   TabList "View"                                           #<tool>/response/view
      Tab "raw" [selected?]      {view.raw}
      Tab "decoded" [selected?]  {view.decoded}    (also the pane menu's `Decoded view`)
      Tab "hex" [selected?]      {view.hex}        (Traffic)
      Tab "render" [selected?]   {render.show}
   Document(Http) value=«bytes shown» [readonly]            #<tool>/response/message
      state: derived=decoded (the bytes are a view, not the stored message)
      {editor.copy, editor.select_all, …}
```

- **Keys**: the pane's existing keys; the view is state, not a new node.
- **Target-controlled text**: the whole document (`Origin::Target`), and
  the coding names in the label come from our own decoder's names, never
  from the header text.
- **Actions and exposure**: `view.decoded` is `Read` (it changes what is
  shown, sends nothing, stores nothing).
- **Layout**: the switch gives way as today (the whole switch drops below
  its width + 8 cells); the label's three forms are the title's give-way.
  *Batch 3 fix round (E6):* with the view on every form keeps the cue
  that it is not the wire: `· decoded view (gzip) · bytes on the wire
  differ`, `· decoded view (gzip) · ≠ wire`, `· decoded view ≠ wire`,
  `· decoded ≠ wire` (`!=` with plain glyphs). The richest form that fits
  wins and the switch gives way to it: the whole switch, then `raw
  decoded`, then `raw` alone (the way back; the palette and the pane menu
  reach the rest).
- Today's code: the switch items are the existing `Button` hit targets;
  no new hit-target kind.

### 1.5 Tutorial checklist (decoded view)

- Main tutorial:  none (the demo shop answers uncompressed; no step needs
  the view).
- First visit:    none.
- Live tip:       none (the switch item is on the rule of every response).
- Practice:       none.
- Last card/help: none (`view.decoded` is in the palette and the help
  overlay, unbound).
- Data and test:  not needed; the tutorial test runs unchanged.


## 2. Save to file [E7, built]

"Response context menu: `save` → whole response / response body / etc."

### 2.1 What can be saved

For the request and for the response of the shown exchange, four choices
(`hexe_core::http::save`):

| Row | Bytes written |
|---|---|
| `Whole message…` | every byte as received (head and body) |
| `Headers…` | the start line and the headers, with the blank line that ends them |
| `Body as received…` | the body bytes as they were on the wire (still chunked or compressed if they were) |
| `Body, decoded…` | the body with chunk framing and content codings undone |

The bytes are always the stored message's (never a pane's cut view, never
the decoded *view* of §1). In Recast the request is the request as the
pane shows it (the draft, or the attempt shown).

A decoded body is written whole or not at all: over 64 MiB decoded
(a decompression bomb), a corrupt stream or a coding this build cannot
undo is refused with the reason and `save the body as received`; no cut
file is ever written under the full name.

### 2.2 Where

- The **context menu** of a request or response pane in Traffic › `proxy`,
  Traffic › `all` and Recast: a row `Save to file ▸` with the four rows
  for that pane's message.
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
   MenuItem "Whole message…"     {save.<side>}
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

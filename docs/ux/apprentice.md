# Apprentice spec: window, handoff cards, lens

Owner: ux-engineer. **Status: specified in AP0 (2026-11-18); window, sheet and cards built in AP2.** The
right-hand drawer (M10/M11) is what exists today (`crates/hexe-tui/src/apprentice/`);
AP2 replaces it with the window and the sheet, AP3 adds the lens. The user's
brief (`docs/design/apprentice-rework.md`, with mocks A, B and C as exact cell
grids) is authoritative; this file turns it into rules and settles its two
open points. Tags: **[AP0]** = decided here; **[brief]** = the user's text;
**[AP1] [AP2] [AP3] [AP6]** = the item that builds the part. The shell it sits
in is `shell.md` Part 1 (L1 to L17). Keys: `keybindings.md` §3.5. The one
decision bullet is in `CLAUDE.md`. Section 13 lists what needs the user.
**Post-ST rework (2026-12-19, build after ST5):** section 17 turns the lens
into the one Apprentice view (tabs `conversation`, `activity`, `context`
and the existing ones) and retires the window and the sheet; until AP7 is
built, sections 3 to 16 describe what runs.

Hard limits that never loosen **[brief]**: local first; isolation (agent
traffic is tagged `apprentice`, never mixed with the operator's); the scope
cage is code, not a prompt; retrieval, not ingestion. Tier 1 touches the
target zero times. Every card is built by HEXE from a typed tool result and
never rendered from model text. Nothing imports, applies or sends without the
user's key. The confirm queue is fail-closed.

---

## 1. Purpose and workflow

The Apprentice is an optional analyst. HEXE is the MCP **server**; the model
lives in an external client, or (AP6) in a built-in driver for a local model.
Either way the Apprentice can only do two things to the user: *tell* it
something (a result it hands over) or *ask* it for something it may not do
alone (a send, a check). Both arrive as a **handoff**, a typed record with a
kind, a state and a time.

Workflow: summon the window (`ctrl+shift+a`) over whatever you are looking at,
read what the Apprentice handed over, press one key (or one button) to take
it, hide the window. Everything it handed over stays in the **inbox** of the
lens (`z`, or Go to Apprentice) with its history: what was asked, which tool
calls ran, what came back.

One ladder **[brief]**: the window is the peek of the Apprentice lens, and
the lens is what it opens into.

## 2. Handoffs: the model behind every surface

| Kind | Made from | States | Needs the user while | Default button |
|---|---|---|---|---|
| Recipe | `cook_recipe` ok | `new`, `imported`, `dismissed` | `new` | Import |
| Note | `add_note` ok | `quarantined`, `accepted`, `discarded` | `quarantined` | Accept |
| Send | `send_request` held for confirm (Tier 2) | `pending`, `sent`, `denied`, `expired` | `pending` | Deny |
| Check | `run_check` held for confirm (Tier 2) | `pending`, `ran`, `denied`, `expired` | `pending` | Deny |
| Refusal | any tool call HEXE refused or that failed | `refused` | never | Dismiss |

- **Needs me** = a handoff in the state listed in column 4. It carries the
  unread dot in the inbox and is counted by the chip, the rail and the context
  line (`2 new`). Viewing does not clear it: only a decision does, so the dot
  and the count are one concept **[AP0]**.
- A **Note** handoff is a view over the existing agent-notes layer (one source
  of truth: accept/discard/delete in the window, the lens or anywhere is the
  same state change on the same note).
- A **Refusal** is created by HEXE from the typed error (`ToolError`, cage
  verdict, tier gate), in HEXE's words. Consecutive identical refusals fold
  into one card with `×3`. HEXE never retries; a client's retry is a new call
  and a new row **[brief: no silent retry]**.
- One tool call yields at most one handoff. `query_history`, `get_entity`
  and `list_insertion_points` hand nothing over (they appear only as tool
  lines and in the activity view).
- A handoff carries: id, kind, state, time, **Asked** (the prompt and the
  `about` references, when HEXE knows them; with an external client HEXE does
  not see the prompt: `not visible · asked through your MCP client`; a Tier 3
  worker's: `asked by the Tier 3 worker · its step:` and the step, QA-3081), **Did**
  (the tool calls: name, ok/refused, time, one muted detail), **Handed over**
  (the typed payload). **[AP1]**

### 2.1 Persistence **[AP0]** (settles the brief's "Open 2")

Decision: handoffs persist with the project's agent-notes layer; attributed,
diffable, deletable. Reason: the user's default; and the inbox is only useful
if "the recipe it made an hour ago" survives a restart.

| Question | Answer |
|---|---|
| Where | `<project>/apprentice/handoffs.jsonl` next to `notes.jsonl`: one JSON object per line, 0600, written atomically on the blocking pool after each state change (coalesced), never on the UI thread. A **temporary** project keeps them only for the session (the rail already says `◆ temporary`); the lens header notes it |
| Notes | Not copied: a Note handoff stores only the note's id; the note body stays in `notes.jsonl` (one source) |
| Survives a restart | Every kept handoff with its state; Recipe name, steps, share string and the sample/result; Refusal text; Send/Check records as method + URL / check + point only (no bodies, no headers); Asked (prompt up to 4 KiB, `about` up to 512 B, frozen); Did lines (up to 8, 256 B each). Not kept: model prose that produced no handoff (AP6 decides later whether prose is kept; it never feeds a card) |
| Not written | Raw request/response bytes, secrets, cookie values |
| Bounds | 500 handoffs kept (oldest **finished** first); a hard cap of 1000 drops the oldest regardless, with the toast `Oldest handoffs dropped · 1000 kept`. Share string at most 32 KiB; a longer one is a Refusal, not a card. Reading the file caps each line at 64 KiB and the file at 8 MiB; a bad line is skipped and counted in the log, never a panic |
| Shown | The inbox shows every kept handoff (virtual list, newest first, needs-me on top). The window shows the latest exchange only. The thread view shows the last 200 exchanges |
| Delete | `x` or `[ Delete ]` removes the handoff at once (no confirm: it is one line in a diffable file, and Import/Copy are already done or lost-no-data). A Note handoff delete deletes the note. A `pending` send cannot be deleted (Deny first). Palette: `Delete finished handoffs` (`apprentice.clear_finished`) asks first, Cancel default |
| **Pending Send/Check on restart** | Never restored as pending. The confirm queue is in memory and fail-closed; on quit, halt, window hide, server stop or crash the handoff becomes `denied` (or `expired` if the process died before it could record): card shows `expired · the session ended before you answered · nothing was sent`, **no Approve button**, and nothing re-enters the queue. A saved record in state `pending` is loaded as `expired` |

### 2.2 As built in AP1 (engine)

The model is `hexe_core::apprentice::handoff` (`Handoff`, `HandoffState`,
`Payload`, `HandoffLog`); the snapshot is `ApprenticeSnapshot::{handoffs,
needs_me, handoffs_dropped, handoffs_skipped, cage_drops, cage_dropped}`; the
calls AP2/AP3 make are on `EngineHandle::apprentice()` (`approve_handoff`,
`deny_handoff(id, DenyReason)`, `deny_all_pending`, `accept_handoff`,
`dismiss_handoff`, `delete_handoff`, `delete_finished_handoffs`,
`plan_recipe_import`, `import_recipe`). Differences from the table above,
all small: Send and Check have a transient `approved` state between the
decision and the result (an `approved` record saved by a crash loads as
`approved`, not `expired`, because the request may have left); a Refusal can
be `dismissed`; `denied` carries its reason (`user`, `window_hidden`,
`halted`, `app_closed`, `queue_full`, `cage`). There is no separate unread
flag (needs-me is the dot). `run_check` is held exactly as before AP1 (the send
policy decides from the request's method, §13 item 6 is open): a check that
is not held is a Check handoff born `ran`. The `cage` row names the verdict
(`in scope`) but not yet the rule, and the Send card's `source`/`changes`
rows are not built (`send_request` has no source argument).

AP1 fix round: the hard cap no longer "drops the oldest regardless". Both
bounds drop only **finished** handoffs (oldest first); a needs-me or in-flight
one is never dropped. Pending/in-flight requests and quarantined Notes are not
counted against the 1000 (the confirm queue and the 2000-note cap bound them).
When `new` recipes alone fill the cap, a new Recipe or Refusal is refused and
counted (`handoffs_refused`, for a toast like `Inbox full · decide or delete
handoffs`), never silently lost. An `approved` Send/Check whose send or run is
still under way cannot be deleted (`this request is being sent · wait for its
result`) and `Delete finished` skips it; one left `approved` by a crash or a
dropped connection can be deleted. A Recipe whose sample run could not finish
reads `not run` (`SampleResult::NotRun`). Importing one handoff twice writes
one file; the second import reports it.

## 3. Surfaces and focus

Exactly one focus cue on screen (L6). The window owns focus while shown.

### 3.1 Window (width at least 100) **[brief]**

```
┏ Apprentice ━━━━━━━━━━━━━━━━━━━━━━━━━━━ Tier 1 read-only · local ━┓   row 0  title edge
┃ about  #23 POST /api/v1/cart · selection qty                     ┃   row 1  about line
┃                                                                  ┃
┃ > cook a recipe for url encoding the payload twice and then      ┃   exchange
┃   base32 encoding it                                             ┃   (prompt, tool lines, cards)
┃ ...                                                              ┃
┃ >                                                                ┃   prompt line (+ 1 spare row)
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- **Placement**: a 1-cell gutter from the right edge (mock A: columns 91–158
  at 160 wide), bottom edge on the row directly above the status line (no
  gutter below, as mock A), 68 cells wide, up to 20 rows (border included).
  Height = `min(20, rows − 4)`, so the context line and at least two rows of
  the view stay visible; under 10 rows of height the sheet is used instead.
  Thick border (`┏━┓┃┗┛`) in `border_focus` on `surface`.
- **Underneath**: panes draw unfocused and are **not dimmed** (like a context
  menu, `theme.md` §5) because the user is still reading them. The wheel over a
  pane outside the window scrolls that pane; keys go to the window. A click
  outside the window hides it and is swallowed (one rule with the Space menu).
  **As built (QA-2173, 2026-11-20):** the window is not modal for the panes
  behind it: a right press outside opens the menu of what is under the
  pointer above the window, which waits beneath, still shown and unfocused
  (the menu is the one focus cue; nothing is denied). `Esc` or a click
  outside the menu returns to the window; a row runs on the pane, then the
  window is back. A right press on the window itself or its status hints
  opens nothing. Card keys still act only on a card the last frame drew
  focused (QA-2015).
- **Title edge**: ` Apprentice ` in bold accent, `━` fill, then the **tier
  chip**, ` · `, and `local` or the endpoint, then one space. Chip text:
  `Tier 1 read-only` (`info` bold) or `Tier 2 scope-caged send` (`warn` bold),
  the strings of `Tier::label()`; `off` in `text_muted` while the server does
  not run (no tier is in force). Give-way: label, then `Tier 1`, then `T1`;
  the title, the tier and `local`/endpoint never drop. `local` is
  `text_muted`; a model endpoint that is not loopback is `remote ·
  host:port` in `warn` bold, never dropped. Clicking the chip or `local` opens
  the lens at `cage`.
- **Row 1 `about`**: label `about` in `text_disabled`; references in `text`
  with `#id` in `text_muted`, the method in the `http.method` role, the path in
  `text`; `selection <name>` (the selected span's name or label, at most
  24 cells, escaped); or `node host:shop.example`, `finding #3`. A selection is
  attached only when the user has one, capped at 256 bytes; the references are
  ids the model reads through the bounded tools, not copies. Nothing attached:
  `about  no selection attached` in `text_disabled` (where prompts come from
  is said once, on the prompt row, section 6). **[AP0]** The line shows the
  reference of the *next* question (live, from what was selected under the
  window when it opened) and freezes with the exchange when a prompt is sent;
  after an answer it keeps showing that exchange's frozen reference until the
  first character of a new prompt, which switches it to live. Mock A shows
  `#23` over a `#11` backdrop for exactly this reason: the selection moved after
  the question. Click the line: a menu `Attach the selection` / `Attach the
  request only` / `Attach nothing` (AP6; before AP6 the line is read-only).
- **Exchange area** (rows 2 to prompt − 1): the latest exchange. With a
  prompt: `>` in `accent`, then the prompt in `text` (wrapped, hanging indent
  2). Then tool lines (3 shown, `+N earlier`), then the cards. With an external
  client there is no prompt: the area starts with the tool lines, the
  `about` line reads `no selection attached` and the prompt row `prompts come
  from your MCP client · 1 connected`.
  **Pending sends and checks are always shown, topmost, even when they belong
  to an older exchange** (up to one card in the window, `+N more need you · z
  open` beneath it): the user can never be unaware of a pending request.
  The area scrolls (wheel, `PgUp`/`PgDn`, `↑↓` between cards); the focused
  card is kept in view; the prompt row never scrolls away.
- **Prompt line**: section 6. Always the last two rows (the second is spare,
  used when the text wraps, then borrowed from the blank row above).
- **Tool lines**: name in `text_muted`, ` · `, `ok` in `ok` or `refused` /
  `failed` in `danger`, then an optional detail in `text_muted`
  (`query_history · ok · 14 rows`). Detail is built by HEXE from the typed
  result. A call that can wait for the user (`send_request`, `run_check`)
  never reads `ok`: while it is held it reads `send_request · waiting for
  you` in `warn`, then what happened: `sent` / `ran` in `ok`, `denied` in
  `text_muted`, `dropped` (the cage) or `failed` in `danger`; a call refused
  for its arguments reads `refused`. Nothing reads `ok` before it happened.
- **Give-way inside the window** (short windows, long cards), first to go
  first: blank spacer rows; the share-string row; the `sample`/`becomes` rows
  (kept as one row `<script> → EUZD…`); steps collapse to one row
  (`1 url-encode  2 url-encode  3 base32-encode`, mock B); the prompt echo
  truncates to one row with `…`. Buttons, the card title row and the prompt
  never drop.

### 3.2 Sheet (width under 100) **[brief]**

Above the status line, full width, no side borders. Its top edge is `━` across
the width in `border_focus` with ` Apprentice ` (bold accent) at the left and
the tier chip and `local` at the right (mock B). Height: up to half the
terminal's rows (24 rows: 12; 16 rows: 8), at least 6. Mock B draws the
sheet 11 rows high; that is the mock's error, 12 is right. Content is the window's
content, padded 1 cell at the left, none at the right. Same give-way, plus
the sheet drops the spare prompt row. The panes above are not dimmed. At 60×16
the 8 rows hold: edge, about, prompt echo (1 row), card title, steps (1 row),
buttons, prompt. The sample and share rows are the first to go.

### 3.3 Focus stops, and what hides the window

- Focus order inside the window: **prompt**, then **the card** (its buttons),
  then back (`Tab` / `Shift+Tab`). **As built (2026-11-20):** `Tab` or
  `Shift+Tab` on any card returns to the enabled prompt in one press, however
  many cards there are (it no longer walks every card first); `↑`/`↓` move
  between cards; from the prompt `Tab` goes to the first card, `Shift+Tab` to
  the last. With the prompt disabled `Tab` cycles the cards. When the prompt is disabled (section 6) it
  is skipped and focus starts on the card; with no card, on `[ Start ]` when
  off.
- On open: focus is the prompt when it is enabled, else the newest card that
  needs the user, else the newest card. The same rule on every open (QA-2015):
  the focus a hidden window had is not restored, and the filled button is the
  default. A prompt that turns enabled while the window is shown takes the
  focus.
- **A card key acts only on a card the last frame showed with its focus cue
  (`▸`)** (QA-2015): never while the prompt has the caret, and never on a card
  that took the focus since that frame (the prompt turned disabled under the
  user's typing, or a card arrived on an empty window). `y`, `n`, `i`, `c`,
  `o`, `a`, `d`, `x` and `Enter` then do nothing; the next key, once the card
  is drawn focused, acts. A click on a button names a card on screen and is
  not held back. The lens inbox follows the same rule for the card in its
  detail.
- The focused card has `▸` before its kind word; the prompt shows its caret.
  Exactly one of the two is visible. The card's **default button** is always
  drawn filled (`theme.button(false, true)`; `button(true, true)` is never the
  default). Arrows move the filled style to another button, so there is always
  exactly one filled button; `Enter` runs the filled one. With the prompt
  focused the filled button is the card's default and `Enter` still sends the
  prompt: the footer hint names which (`Enter send`, or `Enter import` when
  the card has focus).
- **`Esc`**: while an answer runs it stops the answer (AP6); otherwise it
  hides the window. **Hiding the window denies every send and check pending
  at that moment** (toast: `Window hidden · 1 pending send denied`) **[brief
  acceptance 4]**; the conversation and the cards stay and reopening shows the
  same exchange. Halting and quitting deny too. `apprentice.zoom` to the lens
  does not deny: the inbox shows the pending card and is a surface where it
  can be answered. Leaving the lens view while a request is pending denies it
  (**[AP0]** rule: *a request can only wait while a surface that shows it is
  open*). **A send or check that arrives while the window is hidden** (QA-1689,
  decided 2026-11-18, so an external MCP client stays usable at Tier 2) waits
  behind the warn chip (3.4) until the user opens the window or the queue's
  timeout denies it; it can never be approved while the window is hidden
  (Approve from a hidden window only opens it, and the reopened card starts
  on Deny, QA-1640).
- Other overlays opened from the window (palette `ctrl+p`, help `F1`, the
  Import dialog) stack above it, dim nothing further, and return to the window
  when closed; none of them hides it or denies anything. The Space menu is not
  available inside the window (L11: not while another overlay is open;
  `F8` does nothing there).
- Opening **Transmuter** from a card hides the window (same denial rule).

### 3.4 Chip while hidden **[brief]**

A status-line chip in the middle segment, after the intercept state:
` Apprentice ● T1 · 2 new `. `●` in the tier colour (`info` / `warn`), `○` in
`text_muted` when the server is off after having run this session (hidden when
it never ran); the tier `T1` (`info` bold) or `T2` (`warn` bold; reverse +
bold in 16 colours and `none`, section 9), `off` in `text_muted`; `2 new` =
handoffs that need the user, in `warn` bold when above 0. Give-way:
`Apprentice ● T1 · 2 new`, then `Apprentice ● T1 · 2`, then `● T1 · 2`, then
dropped whole: **the tier never drops from a drawn chip** (section 9 wins);
never before `^P palette`, `Space menu`, the intercept state or `N pending`.
Click: opens the window. Right-click: a menu with Open window and Halt (the
same actions as their keys; Open lens joins with AP3).
Both shells show it (it replaces the classic `APPRENTICE` chip, QA-1291).
While the window is shown the chip is not drawn (the window says it).
**A request waiting behind the hidden window** (one that arrived after it was
hidden, 3.3; QA-1689): the whole chip is drawn in `warn` bold (reverse + bold
in 16 colours and `none`) and reads ` Apprentice ● T2 · 1 send waiting `
(`2 sends`, `1 check`, `N requests` when mixed), never `1 new`. It never gives
way: the only shorter form drops the name (` ● T2 · 1 send waiting `). It
stays until the window opens or the queue's timeout denies the request.

## 4. Handoff cards

Cards are built by HEXE from typed tool results. Text from the model (note
body, title, node, the operation name in a refusal) is data: escaped like
traffic, bounded, never interpreted (section 12). Width is the window's 64 text
cells; the same card at 160 columns in the lens detail simply has more room.

Common anatomy: row 1 `▸ Kind  name` (kind bold; name bold `text`) and the
state right-aligned (`3 steps`, `quarantined`, `needs you`); detail rows
indented 2; labels in `text_muted`; a blank row; a button row; an optional
muted reason row. Buttons are `[ Label ]`, 3 spaces apart.

### 4.1 Recipe

```
 ▸ Recipe  url2-base32                                      3 steps
     1  url-encode
     2  url-encode
     3  base32-encode
     sample   <script>
     becomes  EUZDKM2DONRXE2LQOQSTENJTIU======
     hexe:transmutation:v1:H4sIAAAAAAAC/8tMUbBVUCotyjHS…  114 chars

     [ Import ]   [ Copy ]   [ Open in Transmuter ]
```

- The name is the model's data (QA-1690): drawn quoted in the `string` role,
  `Recipe "url2-base32"`, a `"` inside it escaped as `\"`, cut to 40 cells
  inside the quotes, so bracketed text in it (`[ Import ]`) never reads as a
  control; it is only ever on the title row, never the button row.
- Steps numbered; step arguments follow in `text_muted` as `key=value`,
  each argument at most 24 cells, `…` after (`1  url-encode  all=true`).
- `sample` and `becomes`: the sample is a HEXE constant (`<script>`), the
  result computed by the real engine off the UI thread when the handoff is
  made (**AP1**) and stored; both in the `string` role
  (`theme.syntax.json_string`, resolving to `role.string`). A failing step
  shows `becomes  step 3 failed: <reason>` in `danger`; the card stays
  importable (the user may still want it).
- The share string, shortened to what fits (`…`), then its length, in
  `text_disabled`.
- **Import** (default): opens the confirm (4.1.1). **Copy**: puts the whole
  share string on the clipboard through the existing clipboard path, off the UI
  thread, with its toasts (`Copied share string · 114 chars`; OSC 52 fallback
  as today). **Open in Transmuter**: loads the steps as a Transmuter chain,
  switches to Transmuter and hides the window; nothing is sent or run. When a
  step is not a codec Transmuter has the button is `text_disabled` and a muted
  row says why: `Open in Transmuter is off: step 2 find-replace is not a
  Transmuter step`. A click on a disabled button shows the same reason as a
  toast; disabled buttons are skipped by the arrows.
- After import the card keeps its place; state `imported`, the first button is
  `[ Imported ]` (`text_disabled`), a row `imported as recipes/url2-base32.toml`
  in `ok`. `dismissed` cards are `text_muted` with `[ Copy ]` only. `Copy` and
  `Open in Transmuter` never change the state.

#### 4.1.1 The Import confirm **[AP0]**

A standard dialog (shell §8), centred, Import default (it only creates a
file, so the destructive-defaults-to-Cancel rule does not apply):

```
 Import recipe
 Write recipes/url2-base32.toml to your recipe library?
 ~/.config/hexe/recipes

            [ Import ]   [ Cancel ]
```

- It **names the file**: `recipes/<slug>.toml`, the slug from
  `recipe::library::slug(name)` (lowercase letters, digits, `-`; at most 64;
  `recipe` if nothing is left). The model's name never reaches the filesystem
  any other way. The library path is shown shortened with `~`, escaped.
  The copy is word-wrapped, never cut (QA-1688): a file name too wide for the
  row goes to rows of its own and, wider still, continues on the next row, so
  a 64-character slug is read whole at 60 columns. The `[ Import as … ]`
  button cuts a long stem in the middle (24 cells, the `-2` tail kept); the
  body names it in full.
- **Collision** (`recipe::library::next_free_file_name`): the text becomes
  `recipes/url2-base32.toml already exists.` / `Import as
  recipes/url2-base32-2.toml instead? The existing file is not changed.` with
  `[ Import as url2-base32-2 ]` (default) and `[ Cancel ]`. The next free name
  is `-2`, `-3`, ….
- Import runs on the blocking pool with `SaveMode::CreateNew` (never
  `Replace`; a name taken in the meantime fails with the toast `Import failed ·
  the name was taken just now · try again`), re-decodes the stored share with
  the capped decoder and re-validates the recipe immediately before writing.
  While it runs the button reads `[ Importing… ]` (disabled, spinner).
- Done: toast `Imported recipes/url2-base32.toml`, state `imported`. Failure:
  a `danger` toast with the reason, state stays `new`.
- Where the file goes: the library next to `config.toml` (user-level, not the
  project), 0600. A scanner check can name it (`DirRecipeResolver` reads
  `recipes/<name>.toml`); a Cauldron or Transmuter library screen is a later
  item and not required here.

### 4.2 Note

```
 ▸ Note  qty accepts negative numbers                       quarantined
     about  param qty · host shop.example
     The cart endpoint takes qty=-3 and returns 201, so line totals can
     go negative. Seen on #11 and #23.
     [ Accept ]   [ Discard ]   [ Delete ]
```

- Title = the note title, else the node. `about` = the node as the agent named
  it (free text: escaped, 40 cells). Body: wrapped, at most 4 rows in the
  window (`…  z open` after the cut), whole in the lens. Italic is not used
  (untrusted text is plain `text_muted`).
- Accept (default, filled), Discard, Delete
  (`button(true, false)`, acts on release). `quarantined` in `warn`;
  `accepted` `ok`; `discarded` struck through in `text_disabled` (and the word
  `discarded`: the strike is not the only cue). After a decision only `[ Delete ]`
  remains.

### 4.3 Send (Tier 2) and Check (Tier 2)

```
 ▸ Send  POST https://shop.example/api/v1/cart              needs you
     cage    in scope · include rule shop.example:443
     source  #11 · changed: Cookie, body 46 B → 51 B
     [ Deny ]   [ Approve ]
```
```
 ▸ Check  reflected-probe at param qty · #11                 needs you
     cage    in scope · include rule shop.example:443
     sends   up to 12 requests · class active
     [ Deny ]   [ Run ]
```

- Method and URL are escaped and truncated in the middle (host and path tail
  kept). Methods are `http.method` role. Only requests the cage let through
  can wait here; a dropped request is a Refusal card.
- `cage`: HEXE's verdict from `ScopeCage` (in scope with the rule named). `source`:
  the source request `#N` the agent named and the difference HEXE computed
  (headers added/removed/changed by name, body length); absent with `source  none
  named` when the agent named none (never guessed). **[AP1: `PendingConfirmView`
  grows `cage`, `source`, `changes`.]**
- **`[ Deny ]` is the default** (filled) and the card's focus lands on it. Approve is
  plain, acts **on release** by mouse, and by `y` only while that card has focus
  (`n` denies the same way). `Enter` runs the filled button (Deny). Approve/Run
  re-cages and sends on the blocking pool; the state becomes `sent` / `ran`, with a
  row `sent · 201 Created · #31` (the history row id) in `ok`.
- A Check holds for the same confirm **[AP0, engine: AP1]**: today `run_check`
  runs without one; see section 13. `intrusive` checks stay refused to the
  Apprentice (a Refusal).
- **As built (playtest QA-2350/2351, 2026-11-20).** A pending card shows what
  will be sent before Approve: `request  N B · exactly as it will be sent`,
  the start line, up to 10 header lines (credential values `••• (N B)` until
  `[ Show values ]`), the first 240 body bytes escaped and `… N more bytes`;
  buttons `[ Deny ] [ View request ] [ Show values ] [ Approve ]` (Show
  values only when a credential header is there; Deny the default).
  `[ View request ]` opens the whole request read-only in a dialog above the
  window or lens (viewing denies nothing; 256 KiB shown, then `… N more bytes
  not shown`). Approve / Run / `y` name the SHA-256 of the request shown and
  the engine approves only that; a card without the bytes approves nothing.
  Every agent `run_check` is held by default (`[apprentice] confirm_checks =
  true`, item 6 below settled); with `false` a check on a safe-method
  request runs and reads `run_check · ran · no confirm needed at Tier 2`.
  Leaving the lens with a request pending asks first (`Leaving denies 1
  pending request`, `[ Leave ] [ Stay ]`, Stay default); a denial by hiding
  or leaving toasts the request (`Window hidden · denied POST https://…`) and
  its activity line names why.
- `denied` (muted, with who: `denied by you`, `denied · window hidden`,
  `denied · halted`, `denied · app closed`) and `expired` have no buttons.
- At most 64 pending (existing queue cap); the oldest beyond it is denied
  (`denied · queue full`).
- **A request whose MCP client hung up is denied at once (CQ-10).** The
  connection is watched while a request waits: when the client closes it
  (also only its sending side) or dies, its pending request reads `denied ·
  client disconnected`, takes no key, and the connected count drops. The
  client, if it still reads, is told the same reason. A request never waits
  unwatched: a client that queues more behind the held request than HEXE
  reads ahead (64 requests or 1 MiB) has it denied then, `denied · client
  backlog`, and later held requests on that connection too (QA-CQ3-1).
- **A request that appears in front of you cannot be approved at once
  (CQ-10).** When a pending request takes the focused place in the window by
  itself (the card before it resolved, was denied or was replaced, or the
  window was empty), `y`, `Enter` on Approve / Run and a click on them are
  ignored for 1 s (the input grace of the out-of-scope dialogs) and the
  status line says `New request · approve after 1 s · n denies now`.
  This includes a single request arriving in a window that was already open
  and empty.
  Deny works at once. After the grace one `y` approves; `Another request is
  focused now · check it first` is no longer said for an approve key in the
  window (every other card key keeps that rule). Opening the window yourself
  starts no grace. The lens keeps the old rule: a card key after any card
  moved says `check it first`. This is deliberate, because the lens shows
  many cards at once.
- **A check that ran is a scan task, as built (QA-2402, third playtest).**
  After the cage and your confirm, the agent's `run_check` runs as an
  ordinary scan task: listed in the Scanner (Jobs › scans under the lens)
  with `· Apprentice` after the check name and `Started by  the Apprentice
  (run_check)` in its detail, cancellable there, its issues in the Issues
  list (Create finding works on them like on any issue), its probes in
  Traffic under `scan:<task>` (still `source = apprentice`, port 8081). The
  Check card adds `scan task  #N  · its issues are in the Scanner's Issues
  list` and `[ Open task ]` (the default button), which hides the window
  and selects the task; a task no longer in the list toasts
  `Scan task #N is not in the list (cleared?)`.

### 4.4 Refusal

```
 ▸ Refused  cook_recipe                                     refused
     No operation named base32-encode
     HEXE has base64-encode, hex-encode, url-encode, html-encode, unicode-escape
     Nothing was changed.
     [ Dismiss ]
```

- Built from the typed error in HEXE's words. Always says what was refused and
  what exists instead (the first eight names, then `+N more`). Cases:
  unknown operation; unknown tool (`No tool named X · Tier 1 offers
  query_history, get_entity, list_insertion_points, add_note, cook_recipe`);
  bad arguments (the field, the cap); too many steps (`at most N`); the cage
  (`cage dropped POST https://other.example/ · out of scope · no include rule
  matches`); the tier gate (`send_request is a Tier 2 tool · the Apprentice runs at
  Tier 1`); entity not found; result capped. **As built (QA-2322,
  2026-11-20):** a `cook_recipe` step whose arguments do not build reads
  `Bad arguments to cook_recipe` · `step 1 (url-encode): unknown argument
  "input"` and, as its instead line, the op's real arguments with the
  no-input rule and one corrected step (`url-encode takes mode: "key_chars"
  | "non_unreserved" | "all_chars" (default "key_chars"). A recipe holds no
  input data … Corrected step: {"op":"url-encode","args":{"mode":"key_chars"}}`);
  the model gets the same text as the tool result, and the tool's schema lists
  every op with its exact arguments, types and defaults up front (generated
  from the op registry, `op` an enum, at most 8 KiB). Op ids are read in either
  spelling (`url_encode`, `URL-Encode` → `url-encode`; the share string always
  carries the canonical one), an argument written next to `op` is moved under
  `args`, `url-safe` reads as `url_safe`; an unknown argument is still refused,
  never dropped. The offending name is model text:
  escaped, at most 40 cells, in `text` bold. The word `Refused` and the tool
  line's `refused` are `danger`; the word is the non-colour cue.
- `Dismiss` marks it done (the card leaves the window; the inbox keeps it
  unless deleted). Folded repeats show `×3`.

## 5. Window and sheet: every state, with its copy

The body copy goes in the exchange area (left-aligned, 1 cell in; headline in
bold `text`, the rest `text_muted`; keys in `key`). `{apprentice.start}` is the
live chord of `apprentice.start` when it has a deliverable one, or, when
unbound (the default), the palette route `^P › Start the Apprentice` (the
palette's live chord, never a hard-coded one): the sentence never names a key
that does nothing, and names the route once. The prompt line's text for each
state is in section 6.

| State | Title chip | Body copy | Notes |
|---|---|---|---|
| **off** (never started) | `off` | `Apprentice is off.` / `It lets an MCP client, or a local model, read this project and hand work back to you.` / `Read-only and local by default. Nothing is sent to any target.` / `[ Start ]  starts it at Tier 1 · {apprentice.start}` / `Tier 2 (scope-caged send) is started from the palette only.` | `[ Start ]` default and focused; Start = `apprentice.start`; no key for Tier 2 by design |
| **starting** (AP6) | `Tier 1 read-only · local` | `⠋ Starting the MCP server…` | spinner from `render_view::SPINNER`; the MCP server binds synchronously inside `start`, so AP2 goes from off straight to listening or unavailable: this state arrives with the AP6 driver |
| **running, no client** | tier | `Listening on 127.0.0.1:8072 · Tier 1 read-only` / `Point an MCP client at that address. What it hands over shows up here.` / `Tier 1 never sends a packet to a target.` (Tier 2: `Tier 2 sends only inside your scope and asks before any change.`) | |
| **built-in model ready, no exchange yet** (AP6 review) | tier | `Ready · <model> on 127.0.0.1:11434` (bold) / `Ask about what is on screen. It reads this project through read-only tools.` / `Anything it hands over shows up here. Nothing is sent to a target.` Remote endpoint: the headline ends `· remote` (`· remote · unencrypted` for plain http) and `Your questions and what it reads go to that server.` (`warn`) follows it. Tier 2: the second line ends `through its tools.` and the third reads `Anything it hands over shows up here. Tier 2 sends only inside your scope; a state-changing send waits for you.` An MCP client connected too: `1 MCP client connected` (`2 MCP clients connected`) last | in the window and the sheet, also while the remote consent is still to be asked; replaces the MCP `Listening on …` copy (and the remote row below, which would say the same) while the driver is configured and nothing was asked or handed over. Model id and `host:port` come from the snapshot, escaped and bounded; no address is fixed in the copy. Give-way (short sheet): the second line and the client count go first; the headline, the remote line and the third line stay |
| **built-in model refused, no exchange yet** (AP6 review) | tier | `Not ready · <model> on api.example.com:443 · remote` (bold) / HEXE's reason in `warn`, whole and wrapped, naming where to change it (`model endpoint refused · api.example.com:443 is not loopback · Settings › Apprentice › Allow remote`) / then the second and third lines as above | the prompt row carries the same reason (section 6); the body is where it is read whole on a 1-row sheet |
| **client connected, nothing yet** | tier | `1 MCP client connected · waiting for its first call` | `2 MCP clients connected` |
| **cards** | tier | the exchange (section 3.1) | |
| **answer running** (AP6) | tier | `> prompt`, then `⠋ thinking…` (spinner + label), tool lines as they happen (`query_history · running`), then the model's prose: a muted label row `model says · <model>`, HEXE's fixed words first (`model says` without a model id; the id escaped, at most 40 cells, cut to the width; AP3 review) at the text's left edge and the prose under it **indented 2 cells** | a `[ Stop ]` button at the end of the spinner row; hint `Esc stop`; `Sh-F9 halt` stays. The label and indent are the attribution cue (they survive `none`); HEXE's own lines (tool lines, endings, `no handoff …`, `… earlier text not shown`) always start at the left edge, so no prose row can read as one of them |
| **clean stop** (AP6) | tier | after the exchange, one muted line from the driver design §6, with the next step where one exists, word-wrapped (never cut, also at 60 cells): `Stopped · 8 rounds reached · ask again to go on`; `Stopped · no answer within 120 s · try a narrower question`; `Stopped · answer cut at 16 KiB · ask for a shorter answer`; `Stopped · the model repeated the same call · rephrase the question`; `Stopped · the model kept making calls HEXE refuses · try a narrower question`; `Stopped · the model made more than 16 tool calls · try a narrower question`; `Stopped · the model endpoint closed the stream · ask again to go on`; `Model endpoint 127.0.0.1:11434 is not reachable · connection refused · check that the model server is running`; `Stopped · the model endpoint stopped responding · check that the model server is running`; `The model endpoint refused the request · 401 · check the API key in Settings`; `No chat-completions API at /v1/chat/completions, or no model named X · 404 · check the endpoint and model in Settings`; `The model endpoint redirected · 302 · not followed · check the endpoint in Settings`; `Stopped · the model endpoint sent too much · check the endpoint in Settings`; `Stopped · the model endpoint sent a reply HEXE cannot read · check the endpoint in Settings` | no step where nothing the user does helps or the line names it already: `Stopped by you`, other statuses and `error` events (the server's own message), `the conversation is too large to send`, `the model endpoint failed · …`, a policy refusal (it names its setting). The steps are `Stop::next_step` in core |
| **tool refused** | tier | Refusal card (4.4) | |
| **pending send / check** | `Tier 2 …` in `warn` | Send/Check card topmost | hints: `y approve · n deny · Esc hide = deny` |
| **halted** | `off` | after the exchange: `Halted at 13:58:02 · 1 pending send denied.` (`text_muted`), then the off copy | toast on halt: `Apprentice halted · server stopped` (+ `· N pending denied`); cards and conversation kept |
| **non-loopback endpoint** (AP6) | `remote · api.example.com:443` in `warn` | first body row, `warn`: `Prompts and tool results go to api.example.com:443 (allowed by config).` | also the lens header line (section 9) |
| **unavailable** | `off` | `Apprentice unavailable.` / `Could not listen on 127.0.0.1:8072 (in use?). See the log.` (or `No project is open.`) / `[ Retry ]` | the reason is HEXE's, never from the client |

A non-loopback address for the MCP **server** is never offered: `start`
refuses it (existing rule).

## 6. The prompt line **[brief]**

`>` in `accent` (`text_disabled` when disabled), text in `text`, caret as in
text inputs (reverse cell; `|`-free). The line is a text field: bare keys type.

| State | Content | Behaviour |
|---|---|---|
| **Enabled** (AP6: a built-in model is configured, server on) | placeholder `ask the Apprentice…` in `text_disabled` | `Enter` sends, `Shift+Enter`/`Alt+Enter` newline; up to 2 rows visible, scrolls; 4 KiB cap |
| **Disabled, MCP client only** | `prompts come from your MCP client · 1 connected` in `text_muted` (`2 connected`) | not focusable; cards still arrive; click shows nothing |
| **Running, nobody connected** | `waiting for an MCP client · listening on 127.0.0.1:8072` in `text_muted` | not focusable |
| **Off** | `Apprentice is off · {apprentice.start} starts it` with a key, `Apprentice is off · ^P › Start the Apprentice` without one, in `text_muted` | not focusable; `[ Start ]` carries focus |
| **Answer running** | the input stays; the row above the prompt holds the spinner row; empty, the placeholder reads `answering… · {esc} stops` (the live chord of the stop key; `answering…` alone without one) instead of `ask the Apprentice…` | typing is allowed and the typed text is shown, `Enter` is queued as "wait": it does nothing until the answer ends and the hint says `Esc stop` |
| **Refused** (AP6: a model is configured, HEXE will not talk to it) | HEXE's reason in `text_muted`, naming where to change it: `model endpoint refused · api.example.com:443 is not loopback · Settings › Apprentice › Allow remote` (plain http: `… is not encrypted · use https, or Settings › Apprentice › Allow plain http`); word-wrapped over the window's two prompt rows, the last cut with `…` (the sheet's one row is cut; the body says it whole, section 5) | not focusable |
| **Scrolled** (a prompt longer than its rows) | the rows around the caret; a muted `…` in the cell after `>` (`>…then base32 encoding it`) says the start is off screen | the caret row is always shown; a click places the caret in the shown rows |
| **Remote consent** (AP6, first prompt to a remote endpoint this session) | a dialog `Remote model endpoint`: `Your prompt and what it reads are sent to api.example.com:443.` (plain http: `Your prompt and what it reads are sent to 10.0.0.5:11434, over an unencrypted connection.` / `Anyone on the network can read it.`) / `The model reads this project through the Apprentice's tools. You are asked again next session and after the endpoint changes.` / `[ Send ]   [ Cancel ]` | Cancel is the default, no accelerators, no "don't ask again"; the status line reads `Enter choose · Tab switch · Esc cancel` (section 8); Cancel keeps the prompt and says `Not sent · you declined …` |

The disabled and off states are built in AP2; the enabled state and the
running state in AP6 (after the user approves the AP5 driver design). A
disabled prompt is the only place the window says where prompts come from, so
the copy is part of the spec, not decoration.

## 7. The lens **[AP3]**

Needs the context line (L7) and the rail (L10) from U2/U5; until they exist
the lens is reached by `z` from the window, the palette (`Go to Apprentice`),
and `Space a`, and has no rail block.

- **Name and slot [AP0, recommendation]**: a seventh row in the lens table
  (`shell/lens.rs`): id `apprentice`, action `lens.apprentice`, title
  `Apprentice`, go title `Go to Apprentice`, opening a new `ToolId::Apprentice`
  appended **last** in `ToolId::ALL` (so every `tab.select.N` is unchanged), with
  placement `Bottom`: the rail draws it in the bottom block, the Space menu's
  Go group does not list it. See section 13, item 1.
- **Context line**: lens chip ` Apprentice ` (only without the rail), views
  `inbox  thread  activity  cage` (`active_subtab()`; collapses to the active
  one under the L7 give-way), right-aligned `2 new` (`warn` bold; `text_muted`
  `0 new` is not shown). Views switch with `apprentice.view_next/prev`
  (`ctrl+shift+.` / `,`, fallback `alt+right` / `left`: the tool's one sequence)
  and by click.
- **Header line** (row 1 of the list column, `info`): `your pentest data never
  leaves this box`. **[AP0]** Honesty rule: the sentence is true only for the
  server and a loopback model, so it reads: with no client or the built-in
  loopback driver, `your pentest data never leaves this box`; with an external
  MCP client connected, `tool results go to your MCP client` (HEXE cannot see
  where the client's model runs); with a non-loopback endpoint, `prompts and
  tool results go to api.example.com:443` in `warn`. **The sentence stays true
  for the whole session (AP3 review):** once an MCP client was connected
  (also one that came and went between two snapshots: its `connected`
  activity row) it reads `tool results went to your MCP client`, also after
  the server stops, and never returns to `never leaves this box`; a remote
  endpoint that got a prompt keeps `prompts and tool results went to …` in
  `warn`. With a remote endpoint **and** an MCP client both destinations are
  named (QA-1822): `prompts and tool results go to api.example.com:443 and
  your MCP client` (`· tool results went to your MCP client` when the client
  is gone). The line word-wraps over at most two rows, so a narrow list
  still names both. In a temporary project a
  second muted row: `temporary project · handoffs are not kept`.
- **Width levels** (same as every lens, L3): `W` under 100: the inbox alone,
  `Enter` opens the detail full width, `Esc` returns, `v` peeks the detail
  under the list; 100 to 149: inbox | detail (inbox `max(56, ⌊0.48·W⌋)`);
  150 and up: rail | inbox 62 | detail. The separator is the splitter.
- **`inbox`** (default): newest first, with what needs the user on top
  (pending sends, then new recipes and quarantined notes, then the rest, each
  newest first). Columns:

  | Column | Width | Content |
  |---|---|---|
  | marker + dot | 2 + 2 | `▸` (L6) then `•` in `warn` for needs-me, blank otherwise |
  | Kind | 8 | `Recipe` `Note` `Send` `Check` `Refused`; bold when the row needs the user |
  | What | flex, at least 24 | `url2-base32 · 3 steps`, note title, `POST /api/v1/cart`, escaped |
  | State | 12 | `text` when it needs the user, `text_muted` otherwise |
  | Age | 4 | `1 m`, `12 m`, `1 h`, `3 d` |

  Give-way: Age, then State shortens to the first letters, never the dot or
  Kind. Empty: `No handoffs yet · recipes, notes and requests the Apprentice
  hands over land here · {apprentice.toggle} opens the window`.
- **Detail** (right column, or full width opened): header line = the exchange
  column's line (L7): `Recipe url2-base32` left, `new · 1 m ago` right. Three
  sections, each a rule header: `─ Asked ─` (the prompt, then `about` and its
  references; with an external client: `not visible · asked through your MCP
  client`), `─ Did 1 ─` (one line per tool call: `cook_recipe · ok   13:58:02 ·
  3 steps in, 1 recipe out`; `Did` carries the count), `─ Handed over ─`
  (the card, section 4). Below a `new` recipe card, a muted explanation: `The
  Apprentice cannot import or apply a recipe. Import writes
  recipes/url2-base32.toml into your recipe library.` (mock C). Focus: `Tab`
  moves inbox ↔ detail; the detail's card takes the card keys.
- **`thread`**: the transcript, oldest at the top, anchored to the bottom:
  `> prompt` (accent), `about`, tool lines, then a one-row summary per handoff
  (`Recipe url2-base32 · imported`; `Enter` jumps to it in the inbox). External
  client calls without a prompt appear as `client · cook_recipe ok`. Empty:
  `No conversation yet`.
- **`activity`**: today's tool-call log, newest first: Time, Tool or event
  (`listening`, `connected`, a tool name), Detail, result (`ok`/`refused`).
  Bounded to what the engine keeps (the existing activity cap). Empty: `no tool
  calls yet`.
- **`cage`**: read-only. Row 1: the tier. Then the scope the Apprentice is held
  to, as enforced (the include and exclude rules; with no include rule: `no
  include rules · the Apprentice can reach nothing` in `warn`), then `Dropped N
  · last 50` (`Dropped 0` when none) and the last 50 drops, newest first: Time,
  `METHOD url` (escaped), reason
  (`out of scope`, `excluded`, `unresolvable`). Empty: `Nothing dropped yet. The
  cage drops any request outside your scope before it leaves this box; at Tier 1
  nothing is ever sent.` (**needs `cage_drops` in the snapshot: AP1**). The
  handoff log's own losses (refused / dropped / skipped) are not dropped
  requests: they sit under their own bold heading `Handoffs not kept` (AP3
  review). Off, no tool is in force: `Tools    none · the Apprentice is off`,
  then a muted `when started: query_history, …` row, and `Nothing reads this
  project and nothing is sent while it is off.`
- **Rail block** (150 and up), bottom block above `Proxy`:

  ```
  ▸ Apprentice   2        name · handoffs that need you (0 in text_disabled)
    ● T1 · local          state dot in the tier colour · tier · local
  ```

  `●` + `T1`/`T2` while running (dot `info`/`warn`), `○ off` (`text_muted`),
  `○ halted`, `● T1 · remote` with `remote` in `warn`. The active row is the
  band + bold + `▸` as any lens. Click the name row: Go to Apprentice; click the
  state row: open the window. Give-way (height): after the bench rows and
  before the Proxy label gives way, the state row folds into the name row
  (`● Apprentice 2`).
- **Status line**: left `Apprentice › Tier 1 read-only · local` (mock C),
  hints `Enter open · i import · c copy · d discard · Sh-F9 halt · Space menu`
  for a recipe row (the hints follow the selected kind: a note row offers `a
  accept · d discard · x delete`; a pending send `y approve · n deny`).
  `Sh-F9 halt` is present whenever the Apprentice runs. **Under 100 columns
  (AP3 review)** the left is `T1 · local` (`T2 · local`, `T1 · remote`), and
  under 70 cells `T1` alone (a remote endpoint keeps `· remote`; off keeps
  `Apprentice off`, never the intercept state's bare word): the tier never
  drops, and the primary action, `halt` and the pinned tail keep their room
  in the L12 order (the primary action drops last). 80×24 reads `T1 · local
  │ Intercept off   Enter open · Sh-F9 halt · ^P palette · Space menu`;
  60×16 `T1 │ Intercept off    Enter open · Sh-F9 halt · ^P · Space`. An
  empty thread has nothing to open: its hints are the view keys only.

### 7.1 As built [AP3]

Code: `tools/apprentice/` (the lens tool: `mod.rs` state and keys, `model.rs`
what the snapshot becomes, `render.rs` drawing), `apprentice/app_lens.rs`
(app side), the rail block in `shell/rail.rs`. Choices where the spec is
silent, and its departures:

- **Data.** The app hands the lens an `Arc<LensData>` (the snapshot, the
  card builder's extras, the enabled scope rules as text, temporary flag,
  endpoint) through `AppRequest::ApprenticeLens` every time it stores a
  snapshot; the inbox order, the thread's items and its wrapped rows (at the
  width last drawn, re-wrapped from the layout feedback) are computed then,
  never while drawing. The ages tick every 30 s while the lens is shown.
- **Rows under the context line.** Row 1 of the list column is the trust
  line (`info`; `warn` bold for a remote endpoint), row 2 the temporary
  project's muted line, then the view: in the inbox its column header and
  rows. Mock C has neither line, so at 160×45 the inbox rows sit two rows
  lower than the mock's; every other cell of mock C matches (the test
  `mock_c_cell_by_cell` compares region by region) except: recipe names
  are quoted (`Recipe "url2-base32"`, QA-1690) in the detail's header and
  card; the share string is the real one (126 chars for that recipe); the
  status line carries the intercept state and the pinned hints of L12
  (`│ Intercept off`, `^P palette`, the Space menu's live key) and reads
  `c copy` (§8). Since the U6 merge the line takes the L12 order
  (`Enter open · ^G go to · F8 mode · i import · c copy · d discard ·
  Sh-F9 halt · ^P palette · Space menu`, no `M-M menu`), the rail's unknown
  counts read `–` (U5), and the Proxy dot is `○` (no listener runs in the
  test).
- **Integration (the AP3 merge into the U6 tree).** The Apprentice row of
  the navigation menu and of the Space menu both run `apprentice.show` (the
  lens; `a` in `[go_menu]` and `[leader]`); the window keeps
  `apprentice.toggle`. Bare `space` in every lens view and in the detail
  opens the Space menu (`[apprentice_inbox]` has no `space` of its own);
  over the window the status line ends `M-; menu` under the lens shell,
  unpinned and ranked last so it never pushes out `send`, `halt` or `hide`.
  The detail's scroll is clamped when it scrolls (to its end as last
  drawn), not only when drawn.
- **The detail's card is the window's component**
  (`apprentice::card_rows`, the same `card_lines`/`draw_line`, with nothing
  given way and a note's body whole). Its presses are
  `ApprenticeCmd::Press(id, button)` of the shown card only; the lens maps
  `i c o a d x y n`, `Enter` in the detail and a click to that press, and
  the app runs it through the window's press path (`apprentice_press`, with
  the card rebuilt from the handoff by the same builder). Selection is
  pinned to a handoff id: an arriving handoff never moves it, its filled
  button or `y`. **One retarget rule for the lens and the window**
  (QA-1820, QA-1823; `apprentice::{retargeted, check_first}`): when the
  card under focus is replaced by one the user did not choose (the selected
  handoff goes and its neighbour is selected; in the window the focused
  card leaves and another takes its place, also while the window waits
  beneath the palette or a dialog), the first card key, `Enter`, palette row
  or context-menu row (`i c o a d x y`, which carry no handoff id) only
  warns `Another handoff is selected now · check it first` (`request` for a
  pending one; `focused` in the window); the next acts on the card shown.
  `n` (Deny) is the one exception: it fails closed. A click on a button
  names its card and acts. From a hidden window a palette card row only
  opens it (never acts on a card not yet seen), as Approve already did.
  Under 100 cells a card key on an unseen card opens the detail
  instead of acting. A pending card's explanatory line (`The Apprentice
  cannot send without you. Deny is the default; …`) and a quarantined note's
  are additions beside the spec's recipe line.
- **Leaving the lens** (to any other tool) denies every send and check
  pending at that moment, reason `lens_left` (`denied · lens left`, toast
  `Lens left · 1 pending send denied`). Opening the window over the lens or
  zooming into it from the window is not leaving. While the lens is shown
  the status chip is not drawn (the lens names the tier: status left
  `Apprentice › Tier 1 read-only · local` with the rail, the tier alone
  without).
- **Classic shell.** The lens draws its own view line on the list column's
  first row; the classic tab bar names the tool, so the line has no
  `Apprentice` chip, and its tier crumb is the short `T1 · local`: the whole
  view switcher `inbox  thread  activity  cage` stays visible in the
  62-cell list (AP3 review; it collapsed to `inbox · …` before).
- **thread** shows the built-in model's exchanges and the external
  clients' handoffs (`client · cook_recipe ok`) by time; prose is muted,
  under a muted label with HEXE's fixed words first, `model says · qwen3`
  (the built-in driver; `client says · <name>` for an MCP client's text;
  `model says` without a name; the name escaped and at most 40 cells), so
  a hostile model name can never pose as HEXE's own wording; the window's
  prose label is the same (`says_label`). Indented; handoff rows are selectable
  (`↑`/`↓`, click) and open in the inbox (`Enter`, double click).
  **activity** is today's log (the local day, times on the stats bar's clock, QA-3080), **newest first as §7 says** (the
  AP3 task text said newest last; the spec wins), filtered by `/` over the
  tool, detail and result. A tool call's Detail says what happened, never
  its Result word again: the `Did` detail its handoff recorded from the
  typed result (`3 steps in, 1 recipe out`, `note #4`, a refusal's reason;
  the same tool within 2 s), else blank (`query_history` hands nothing
  over). In the detail, a Send / Check came from a tool call too: `Did`
  counts it and its first line says where the call is (`send_request ·
  waiting for you` in `warn`, then `approved`, `denied by you`, `expired ·
  nothing was sent`), the result lines after it what happened (`sent ·
  201`), never `ok` before anything happened. **cage**: the tier and its tools
  (`tools_for(tier)`), what the tier allows, the enabled include and exclude
  rules (`no include rules · …` in `warn`), `Dropped N` and the last 50
  drops with time, `METHOD url`, reason and tool, then the handoff log's own
  losses (QA-1643): refused and dropped handoff counts this session and the
  lines of `handoffs.jsonl` skipped at load, each count followed by its
  newest events with time and what (`#42 Recipe`, `line 7 · unreadable`;
  the log keeps the last 50 of the three kinds, `handoff::CapEvent`,
  carried in the snapshot as an `Arc`). A Note handoff trimmed past the
  notes cap reads `the oldest Note handoff`; the soft bound's ordinary
  retention (past 500 kept) is neither counted nor listed.
- **Mouse.** Inbox and thread rows are `HitTarget::Row` (click selects,
  double click opens, right click: Open, Import, Copy, Open in Transmuter,
  Discard, Delete); the context line's views run `apprentice.view.*`;
  `N new` opens the first row that needs you; the window's tier chip opens
  the lens at `cage`; the status chip's right-click menu has Open lens.
- **Rail block.** `▸ Apprentice  N` (Go to Apprentice) and `● T1 · local`
  (opens the window), `○ off` / `○ halted`, `remote` in `warn`, Tier 2 reverse +
  bold without colour; two blank rows above `Proxy`; give-way: the gaps, then
  the state row folds into `● Apprentice N` before the `Proxy` label goes.
  The arrow keys reach it after the bench.

### 7.2 Threads and memory, as built [AP6] (fix round after the QA/UX review)

- **Thread switcher.** With a task open the window's exchange area starts
  with one row `main   #1 cart API ↻   #2 jwt •   #3 fuzz ✗   #4 gql ✗•`;
  the shown thread bold, underlined, in `accent`; a closed task muted. Each
  label is a button (`mouse.apprentice_thread`); keys
  `{apprentice.thread_next}` / `{apprentice.thread_prev}` (provisional).
  The prompt goes to the shown thread; its round waits first for the model
  slot. While another thread holds the slot the empty prompt reads
  `waiting · task #2 is answering`.
- **Marker precedence** (one marker per label, after the title, never cut):
  `↻` answering or waiting for the model wins; then `✗` the last answer
  stopped or failed, which **keeps the unread dot beside it** (`✗•`) so
  unread output never hides a failure; then `•` something ended there
  unseen; else nothing.
- **Overflow rule** (window, sheet and lens alike): whole labels only (a
  title is cut to 24 cells before its marker, never the marker); the run of
  labels always holds the shown thread and grows towards `main` first; the
  threads that do not fit fold to a muted `+N` before and/or after, each a
  button showing the nearest folded thread. In too little room for the
  marks only the shown label is drawn. Every hit target is exactly the
  drawn text (tested at 60×16, 80×24 and the sheet under 100 columns).
- **The prompt names its thread** (also when the switcher is hidden): the
  empty prompt reads `ask the Apprentice · main…` or `ask task #2 · jwt
  audit…` (`task #2 · answering… · Esc stops` while it runs), and the
  window's top edge reads ` Apprentice · main ` / ` Apprentice · task #2 `
  while the built-in model answers, only when it fits beside the whole tier
  chip and the whole `local` / remote label (those never give way to it).
- **Lens `thread` view.** Deviation from the brief: the lens switcher is a
  **row** (`threads  main   #1 …`, same labels, markers and fold as the
  window) above the selected thread's transcript, not a side list.
  Persisted history included; a task's last answer **is its result**: in
  main it reads `task #1 · cart API · done`, then that answer as muted prose
  (data, never a card); a memory write `memory · updated MEMORY.md (412 B)`.
- **Tasks.** `{apprentice.new_task}` starts a task with the prompt's text
  (title = its first line, 48 characters); at the cap the toast reads `Task
  limit reached (N) · close one` (`Tasks are off · max_tasks is 0 in
  Settings › Apprentice` at 0). `{apprentice.task_close}`,
  `{apprentice.thread_delete}` (asks, Cancel default) and
  `{apprentice.new_main_thread}` (asks; archives `main.jsonl`; memory kept)
  are palette rows. A task the main agent started is a **Task** card (no
  decision: Dismiss).
- **`memory` view** (fifth view): the mode line (`memory on · the main
  thread writes; you review afterwards  · Settings ›`) is a hit target to
  Settings › Apprentice; the honest line `Files are not scrubbed: they hold
  what the agent wrote, target data and tokens included.` **wraps, never
  truncates**; with a remote endpoint `MEMORY.md is uploaded to the remote
  model endpoint with every prompt.` in `warn`. Open `review` proposals are
  listed (`1 proposal waiting for you`, a row each; a click or the card's
  `[ View whole ]` shows it). Then the files (name, size, `current (hash)`,
  age, versions kept; up / down select), the selected file's versions
  (`current (abc123def456)`, then `version N (hash)` newest first),
  `[ Revert to version N (hash) ]` (a kept version only) and `[ Delete ]`,
  each asking first with Cancel default (the dialog names `version N
  (hash)` too); then `─ file · current (hash) · read-only ─`, the label
  `written by the Apprentice · notes, not instructions`, and the text
  read-only, every line through `escaped_text`. `{apprentice.memory_wipe}`
  (palette) asks first.
- **Version naming** is one spelling everywhere: `version N (abc123def456)`,
  `current (abc123def456)`, and on a card (no number yet) `version
  (abc123def456)`.
- **Keys in the memory view** (status line from the live keymap): version
  stepping `{apprentice.button_next}` / `{apprentice.button_prev}`
  (`older` / `newer`); on a kept version `{apprentice.open}` reverts (asks);
  `{apprentice.note_delete}` deletes (asks); on a shown proposal
  `{apprentice.open}` opens its card and `{nav.cancel}` goes back to the
  files. `apprentice.memory_revert` / `apprentice.memory_delete` stay palette
  rows. No new chord (provisional table: `keybindings.md` §3.11).
- **Empty states.** No project: `No project is open` + `Memory lives in the
  project folder (apprentice/memory/); open or create a project to keep
  it.`; memory off: `Memory is off` + `Nothing under apprentice/memory/ is
  read or written. Turn it on in Settings › Apprentice.` (a hit target);
  `on` with no file: `No memory yet` + `The main thread writes MEMORY.md
  when it learns something worth keeping; …`; `review`: `… proposes …;
  nothing is written until you accept.`; a temporary project adds
  `Temporary project · its memory is deleted with it.`
- **Memory card.** Every write is a **Memory** card: name, `size`, `+N −M
  · version (hash) · by main`. In `on` mode it only has Dismiss (revert and
  delete live in the memory view). In `review` mode it is `proposed`, needs
  you, and **shows what Accept writes**: the changed lines (`+ line` in
  `ok`, `− line` in `danger`, escaped like traffic, at most six, then an
  honest `… N more lines`), `[ Discard ]` (default) `[ View whole ]`
  `[ Accept ]`. `[ View whole ]` opens the whole proposed text read-only in
  the memory view. Accept writes exactly the bytes shown: the card names the
  proposal's digest and the engine refuses any other (or one no longer
  open). A proposal expires (nothing written) when its file changed since,
  when memory turns `off`, or at a restart.
- **Send / Check cards** made by the built-in driver carry `asked by  main`
  or `asked by  task #3 · cart API` (window, lens detail), and the inbox
  `What` starts with the thread (`task #3 · POST https://…`).
- **No `scrub` setting** (by the user's decision): memory and thread files
  hold what was written; the copy says so instead.
- **Copy.** The Ready intro adds `It keeps project memory (MEMORY.md);
  review it in the lens memory view.`; the remote body row and the consent
  dialog name the memory (`Project memory is uploaded with every prompt:
  MEMORY.md (N KiB) … not scrubbed …`).

- **Earlier exchanges, as built (QA-2400, third playtest).** With
  `Earlier exchanges` above 0 an earlier answer reaches the model as its
  prompt, a native tool-call turn (the tool names; a recipe's own steps)
  with a fixed `ok`/`refused` result, then its prose with every share
  string replaced by `(share string on the card)`. Nothing in the
  answer's text says a tool ran, so the model cannot copy a marker and
  write a fake recipe; at the default of 6 the real model made a real
  `cook_recipe` call for 6 of 6 asks in one thread (it was 1 of 6). The
  window copy is unchanged: prose with a share string in it still makes no
  card and the footer still says `no handoff`.

### 7.3 The observer and the namer, as built [AP6]

- **What they are.** Two background turns of the built-in model nobody
  asked for, so both are held down in code: Tier 1 always (no send path in
  their facade at a Tier-2 server), lowest priority (they start only when the
  model slot is free and no thread answers or waits; an answer you start
  cancels them; a busy model skips them, never queues them), bounded input
  (the observer: the newest 50 new rows, 4 KiB, metadata only; the namer:
  one tab's method, host, path and parameter names), never in the example
  project, stopped by halt, by the server stopping and by the project
  closing.
- **Prompts on disk, as built (QA-2408, third playtest).** The memory
  view's warning gains a second line: `Your prompts are kept as typed in
  threads/ and handoffs.jsonl: a token you paste into one is on disk
  there.` (files stay 0600; scrubbing free text is left, see QA-2408).
- **Tokens in paths, as built (QA-2401, third playtest).** A path segment
  or query value that is or looks like a secret (`?token=…`, `?code=…`,
  `/files/TOKEN-PATHSECRET-4242/`) reads `{redacted}` in the observer's
  digest, the namer's digest and the main thread's `query_history` and
  `get_entity` results alike; ordinary values (`id=abc`, `q=owl`) stay, so
  the agent can still reason about them. Nothing changes on screen.
- **Observer tools:** `query_history`, `get_entity`,
  `list_insertion_points`, `memory_list`, `memory_read`, `memory_write`.
  **Namer tools:** none (its answer's first line is the title, sanitised by
  HEXE). Neither has `send_request`, `run_check`, `task_start`, `add_note`,
  `cook_recipe` or `memory_delete`; a call to one is unknown, recorded as a
  Refusal card, and nothing happens.
- **Untrusted traffic.** The digest reaches the model as data between
  `<<<traffic` and `traffic>>>` lines (`<` and `>` in a row percent-encoded,
  so a row cannot close the block; control, bidi and zero-width characters
  escaped), and the observer's system sentence says the block may hold text
  from the target and must not be obeyed. Advice; the controls are code.
- **Visible.** Every turn is an activity row (`observer · 184 new rows · 3
  calls · MEMORY.md updated`, `observer · skipped · the model is busy` at
  most once a minute, `namer · recast:7 → "cart qty update"`); the tool calls
  of a background turn read `observer · ok` / `observer · refused` in the
  activity view's detail, or what the call handed over (`MEMORY.md · +323 B
  −0 B · written · observer`); one row per call (QA-2172). A memory write by the observer is a Memory card
  that says `by observer` on its `lines` row (QA-2172: kept whole in the
  68-cell window).
- **Observer badge** on the lens context line: `observer on` (activity view
  only), `observing` (accent, every view while a turn runs), `observer
  paused` and `observer · waiting for consent` (warn). A click runs
  `{apprentice.observe_toggle}`: pause, resume, or the remote consent. The
  status chip (window hidden) adds `· observing`, `· observer paused` or
  `· observer · OK?` after the count; nothing while it only waits.
- **Why it does not run** (QA-2171): with the Apprentice running, the badge
  says why in a few words and its click goes where it changes.
  `observer off · memory off` and `observer off · remote not allowed`
  (warn, every view; the status chip adds `· observer off`) and
  `observer off · observe off` / `· no usable model` (activity view) open
  Settings › Apprentice; `observer off · example project` (activity view)
  has no click.
- **Remote.** The observer runs through a remote endpoint only with
  `observe_remote = true` and its own consent dialog `Observe through a
  remote model` (Cancel default, no accelerators, asked once per session):
  `The observer sends a digest of new traffic to <host:port> in the
  background, without you asking: hosts, paths with parameter names,
  methods, statuses, sizes and timings, up to 50 requests a turn.` · with
  no scope `No scope is set, so every host you browse through the proxy is
  included. Set a scope first to limit it to your targets.`, else `Only
  requests in scope are included.` (QA-2157) · `It also reads and writes
  MEMORY.md, which is uploaded with each turn. It never sends bodies,
  header values or parameter values (path parts that look like tokens, ids
  or e-mail addresses are replaced), and it never sends a request to the
  target.` (+ `unencrypted` line for plain http). A changed endpoint asks
  again. The
  prompt consent does not count for it. The namer never runs remote.
- **Recast tab names** (`name_recast_tabs = true`): an Apprentice title is
  drawn behind `~` (strip and bench); the tab menu's `Restore automatic
  title` (`{recast.title_restore}`, disabled `not named by the Apprentice`)
  puts back `METHOD /path` and from then on the Apprentice leaves that tab
  alone, as after any rename of yours (`F2`, blank included).
- **Settings › Apprentice** rows: `Observe traffic`, `Observe every`,
  `Observe remotely` (guarded: `Let the observer upload traffic in the
  background?`), `Name Recast tabs`.

## 8. Keys **[AP0]** (settles the brief's "Open 3")

Decision rule: the existing chords stay. Additions follow `keybindings.md`
(no new `Ctrl+Shift+letter`; no bare key where text is typed; no kitty-only
chord as the only way). Contexts: the existing `[apprentice]` keeps every bare
key it has (cards, notes, sends, the lens lists inherit it); new small
contexts `[apprentice_prompt]` (the text field) and `[apprentice_inbox]` (the
lens list, inherits `[list]`) hold what differs. The window's chain is its own
(`text_input` for the prompt, then `apprentice_prompt`, `apprentice`,
`global`); it never inherits a tool's context (C11).

| Id | Default | Where | Notes |
|---|---|---|---|
| `apprentice.toggle` | `ctrl+shift+a`, `alt+shift+a` | global | window: open, or hide (hide denies pending) |
| `apprentice.halt` | `shift+f9`, `f21` | global, every chain | panic key; idempotent; never asks; `f21` added in AP2 (C14) |
| `apprentice.start` / `start_tier2` | none | palette, `[ Start ]` button (Tier 1 only), Settings › Apprentice `Server` rows | Tier 2 is never one key; **every Tier 2 start asks** (§13 item 9) |
| `apprentice.zoom` ("Open the Apprentice lens") | `z` (card or list focus), **`alt+z`** (prompt focus) | `[apprentice]` | `z` is typed text in the prompt, so the prompt's way in is `alt+z`; hint reads `M-z open` there |
| `apprentice.send` | `enter` | `[apprentice_prompt]` | newline `shift+enter` / `alt+enter` |
| `apprentice.stop` | `esc` while an answer runs | window | otherwise `esc` hides; palette; `[ Stop ]` button |
| (focus) `focus.next` / `focus.prev` | `tab` / `backtab` | global | prompt ↔ card |
| `apprentice.recipe_import` | `i` | `[apprentice]` | opens the Import confirm |
| `apprentice.recipe_copy` | `c` | `[apprentice]` | whole share string; ignored on other kinds |
| `apprentice.recipe_transmuter` | `o` | `[apprentice]` | disabled with a reason when a step is not a Transmuter step |
| `apprentice.note_accept` | `a` | `[apprentice]` | `enter` now runs the filled button (Accept on a note: same effect) |
| `apprentice.note_discard` | `d` | `[apprentice]` | note → discarded; recipe → dismissed; refusal → dismissed |
| `apprentice.note_delete` | `x` | `[apprentice]` | any finished handoff; not a pending send |
| `apprentice.send_approve` / `send_deny` | `y` / `n` | `[apprentice]` | act only on the **focused** pending card (today: the first pending one; narrowed so an off-screen request can never be approved) |
| `apprentice.button_next` / `prev` | `right`,`l` / `left`,`h` | `[apprentice]` | move the filled button; disabled ones skipped |
| `nav.up` / `nav.down` | `up`,`k` / `down`,`j` | `[apprentice]` | previous / next card (window), row (inbox) |
| `apprentice.open` | `enter` | `[apprentice_inbox]` | open the detail (shell ladder: `Enter` opens, `Esc` returns) |
| `apprentice.peek` | `v` | `[apprentice_inbox]` | under 100 cells; same chord as `traffic.peek` |
| `apprentice.view_next` / `prev` | `ctrl+shift+.` / `,` ; `alt+right` / `left` | lens | inbox, thread, activity, cage |
| `apprentice.show` ("Go to Apprentice") | none | palette, `Space a`, rail, chip menu | the lens |
| `apprentice.clear_finished` | none | palette | asks, Cancel default |
| `leader.open` | `space` (inbox list), `f8` / `alt+;` | | as every list; **not** inside the window |

Mocks, as they read after this table: mock A and B hints `Enter send · Tab
card · M-z open · Sh-F9 halt · Esc hide` while the prompt has focus (the mocks'
`z open` becomes `M-z open`; with a card focused it reads `z open`); mock C
hints `Enter open · i import · c copy · d discard · Sh-F9 halt · Space menu`
(the mock's `y copy` becomes `c copy`, because `y` is `apprentice.send_approve`
and `d` keeps `note_discard`, now also dismissing a recipe). No existing chord
moved. With a card focused the window hints read `Enter import · c copy · o
transmuter · Tab prompt · z open · Sh-F9 halt · Esc hide`; hints give way from
the right (the last unpinned one first), with `Sh-F9 halt` and `Esc hide`
pinned: they never give way. The halt hint's key is the live key label
(`Sh-F9` for the default `shift+f9`), never a spelling of its own.
**While the prompt has focus** (AP6 review) `{apprentice.send} send` is
pinned too and outranks `hide`: the pinned hints sit at the right in the
order `Enter send · Sh-F9 halt · Esc hide`, after `Tab card · M-z open`
(which give way first), and at 60 cells the line reads `Enter send · Sh-F9
halt` (`hide` is the first pinned hint to go; `halt` stays). **While the
remote-consent dialog is open** the status line says how to answer it,
with the live keys: `Enter choose · Tab switch · Esc cancel` (`Esc cancel`
pinned; at 60 cells `Enter choose · Esc cancel`).

## 9. Trust rules the look carries **[brief]**

- Tier visible everywhere: window title, sheet edge, chip, rail, status line
  left, lens (`info` at Tier 1, `warn` at Tier 2). Non-colour cue: the words
  differ (`Tier 1 read-only` / `Tier 2 scope-caged send`, `T1` / `T2`), and in
  16 colours and `none` the Tier 2 chip is reverse + bold while Tier 1 is bold
  only. The tier is always visible: no give-way form of the title chip or the
  status chip drops it (section 3.4 follows this rule).
- `apprentice.halt` is in the hints whenever the server runs, in every state,
  and is a click target (acts on release).
- A non-loopback model endpoint (AP6) is refused unless config allows it, and
  then title, first body row and lens header say so in `warn`.
- The lens's trust line is true for the session, not only for this moment:
  after an MCP client connected it never again says the data never left
  this box (`tool results went to your MCP client`), and with a remote
  model and a client it names both (§7 Header line, QA-1822).
- A card key acts only on the card the user chose: after a retarget the
  first press warns (window and lens alike, §7.1); prose labels put HEXE's
  words first (`model says · <name>`).
- Nothing is applied by the Apprentice: the lens says so under a new recipe.
- Hidden window: hiding denies what is pending at that moment. A send or
  check that arrives later waits behind a `warn` chip (`1 send waiting`, 3.4)
  until the user opens the window or it times out; nothing can be approved
  while the window is hidden. The chip counts only handoffs
  a decision of the user still resolves.

## 10. Mouse (every control is a hit target and an `Action`)

| Target | Click | Other |
|---|---|---|
| Window or sheet body | swallowed (never reaches the pane below) | wheel scrolls the exchange |
| Outside the window | hides it (swallowed) | wheel scrolls the pane there; right press opens that pane's menu over the window, which stays shown (QA-2173) |
| Tier chip / `local` | open lens at `cage` | |
| `about` line | menu Attach… (AP6) | |
| Card header | focus the card | |
| `[ Import ]` `[ Copy ]` `[ Open in Transmuter ]` `[ Accept ]` `[ Dismiss ]` | press runs | disabled: toast with the reason |
| `[ Discard ]` `[ Delete ]` `[ Deny ]` `[ Approve ]` `[ Run ]` `[ Halt ]` | **acts on release** (press arms, drag off cancels) | |
| Prompt line | focus it | |
| `[ Stop ]` | stops the answer | |
| `[ Start ]` `[ Retry ]` | press | |
| Status hints (`Sh-F9 halt`, `z open`, …) | run the action | `Sh-F9 halt` on release |
| Chip | open window | right-click menu: Open window, Halt (Open lens with AP3) |
| Inbox row | select | double-click or `Enter` opens; right-click menu: Open, Import, Copy, Open in Transmuter, Discard, Delete (each an Action) |
| Rail block | name: Go to Apprentice; state row: open window | |
| Context-line views, `2 new` | switch view; `2 new` jumps to the first needing row | |
| Splitter `│` | drag, as every lens | |

Wheel outside the window scrolls the pane there. Wheel on the window scrolls
the exchange. The wheel never moves focus and never hides the window.

Hover uses `hovered()`. Every row above is in the palette with its live key.

## 11. Sizes

| Size | What must hold |
|---|---|
| **60×16** | sheet, 8 rows (edge, about, prompt echo, card title, steps in one row, buttons, prompt); sample/share rows dropped; Import confirm fits; lens one column; nothing breaks |
| **80×24** | sheet, 12 rows (mock B draws 11: the mock's error); lens one column, `Enter` opens, `v` peeks |
| **120×40** | window 68×20 bottom-right; lens two columns (inbox 57) |
| **160×45** | window as mock A; lens three columns (mock C), rail block above Proxy |
| **200×60** | window stays 68×20; lens detail gets the room (119) |
| below 60×16 | the shared too-small state; window and lens state kept |

Also checked at 16 colours and `[ui] color = "none"` (section 14).

## 12. Hostile content **[brief]**

- Model output (note title/body/node, prompts echoed back, an operation name in
  a refusal) and share strings are untrusted input like traffic: every glyph
  passes `ui::escape::escaped_text` (control, bidi, zero-width become visible
  escapes), widths are measured after escaping, and every field is truncated
  before layout to its cap (title 256 B, node 512 B, body 8 KiB stored and 4
  rows shown, prompt 4 KiB, `about` 512 B).
- A card exists only when HEXE built it from a typed result. A
  `hexe:transmutation:v1:` string, a key name or a "press y" instruction inside a
  note or prose is plain escaped text, not an action.
- The model never chooses a path or a key. The file name comes only from
  `slug(name)`; the destination dir from config; the Import confirm names the
  result. No text from the model is ever turned into a key press or an `Action`.
- Import re-decodes the stored share with the capped decoder (inflate-size
  cap) and re-validates before writing; a failure is a toast, not a panic.
- Caps are applied before allocation (handoff file 8 MiB, line 64 KiB, share 32
  KiB, 500 kept / 1000 hard).

## 13. Needs the user's decision

Written assuming each recommendation; say which to change.

1. **A tab of its own, and where the lens lives before U5.** The brief wants "a
   tab", and the lens table has six lenses and no tool for the Apprentice.
   *Recommendation:* `ToolId::Apprentice` appended last in `ToolId::ALL`
   (`tab.select.N` unchanged), a seventh lens row with placement `Bottom`; the
   rail block per section 7; before U5 it is reached by `z`, the palette and
   `Space a`.
2. **Mock A's status line** reads `Apprentice › Recast, attempt 3 of 3` (the
   place underneath). L12 says modal and tool states name themselves and the
   intercept state never drops; mock B shows `Apprentice │ Intercept off`.
   *Recommendation:* `Apprentice` then the intercept state (as mock B); the
   backdrop is already visible.
3. **The line `your pentest data never leaves this box`** is untrue once an
   external MCP client uses a cloud model; HEXE cannot see that. *Recommendation:*
   the three-way wording of section 7.
4. **Hide denies, and leaving the lens denies** (brief acceptance 4 plus the
   rule that a request only waits while a surface showing it is open).
   *Recommendation:* keep; the toast names the denial and `Esc hide = deny` is in
   the hints while one is pending.
5. **`Enter` in the lens inbox** opens the detail (shell ladder) where the drawer
   list's `Enter` accepted a note. *Recommendation:* accept (`a` still accepts;
   in the window and the detail `Enter` runs the filled button, Accept on a note).
6. **Settled (2026-11-20, playtest QA-2351): every `run_check` is held** unless
   `[apprentice] confirm_checks = false`. Original text: **`run_check` is not held for confirmation today**; the brief's Check card is
   `Deny` by default. *Recommendation:* hold every `run_check` for one confirm
   (it sends up to `max_requests` requests); intrusive stays refused.
7. **`Esc` while an answer runs stops it** instead of hiding (brief: `Esc`
   hides). *Recommendation:* keep; a second `Esc` hides.
8. **`Space a` in the Space menu's App group** (opens the window); the group is
   one row from full (`l` events, Extensions). *Recommendation:* add it; U6 owns
   the table.
9. **Settled (user decision 2026-12-06): every start at Tier 2 asks.** From any
   entry point (palette, the Space / menu rows, Settings › Apprentice's `[ Start
   · Tier 2, scope-caged send… ]`, inside the window, any key bound to
   `apprentice.start_tier2`) the app asks `Start the Apprentice at Tier 2?` /
   `It can send requests to in-scope hosts.` with `[ Start at Tier 2 ]` and
   `[ Cancel ]`, Cancel the default (Enter and Esc keep it; `Y` or the button
   starts). One question, asked by the app (Settings' row no longer asks its
   own). Nothing asks while the server already runs (the start says why).
   **Tier 1 start is unchanged** (never asks). Built in SCOPE-MAN
   (`crate::apprentice::tier2_confirm`). Tutorial checklist: §16.7.

Wording facts, not decisions: `Tier::label()` says `Tier 1 read-only` and `Tier 2
scope-caged send`; `menu-layout.md`'s old `Tier 2 can send, confirms mutations` is
superseded. `keybindings.md` promised `f21` for halt; the keymap binds only
`shift+f9`; AP2 adds it.

## 14. Non-colour cues, tokens, items

**`none` and 16 colours** (`border`, `text_muted`, `text_disabled` all bright
black in 16 colours, so none carries meaning alone):

| Thing | Cue |
|---|---|
| Tier | words `Tier 1 read-only` / `Tier 2 scope-caged send`; Tier 2 chip reverse + bold |
| Default button | `button(_, true)`: reverse + bold; exactly one per card |
| Focus | caret (prompt) or `▸` on the card kind, never both |
| Needs-me row | the `•`, bold Kind, and the State word (`new`, `quarantined`, `pending`) |
| Refusal | the word `Refused` / `refused` |
| Discarded | the word plus strike |
| Disabled button | `text_disabled` plus the reason row |

**Token table** (brief §7; every name below exists in `crates/hexe-tui/src/theme/`,
verified 2026-11-18, **no new colour**):

| Element | Token / helper |
|---|---|
| window / sheet | `surface` ground; frame in `border_focus`; ` Apprentice ` `theme.accented()` |
| tier chip | `info` bold (T1), `warn` bold (T2); `local` `text_muted`; endpoint `warn` |
| `about` | label `text_disabled`; refs `text`; `http.method` role; `text_muted` ids |
| prompt | `>` `accent`; text `text`; placeholder `text_disabled` |
| tool lines | name `text_muted`; `ok` `ok`; failure `danger` |
| card | labels `text_muted`; name bold `text`; sample/result `theme.syntax.json_string` (`role.string`); share `text_disabled` |
| buttons | default `button(false, true)`; others `button(false, false)`; destructive `button(true, …)`, release |
| inbox | dot `•` `warn`; Kind bold; State `text` / `text_muted`; selection `selected()` |
| rail block | active row as any lens; dot in the tier colour; `key` for hint letters |
| spinner | `render_view::SPINNER`, `accent` |

`[ui] glyphs = "plain"`: `•` → `*`, `┏┓┗┛` → `+`, `┃` → `|`, `━` → `=`.

**Items:** AP1 handoff model, persistence (2.1), `PendingConfirmView` fields,
refusal builder, sample/result, `cage_drops`, Check confirm; AP2 window, sheet,
cards 4.1 to 4.4, Import confirm, disabled/off prompt, chip, keys of section 8
except the lens ones, `f21`; AP3 lens, rail block, `ToolId`, `apprentice.show`,
`view_next/prev`, `peek`, `open`; AP4 none (it makes the example runnable);
AP6 enabled prompt line, running state, `Esc` stop, `about` menu, remote
endpoint title and header.

## 15. Review checklist

1. Obvious what it is and what next: the off copy and `[ Start ]`; every card
   has a filled default and a muted reason when something is disabled.
2. Keyboard and mouse equal: sections 8 and 10; release-on-destructive.
3. Nothing hidden: palette, help and hints list every key; `M-z` shown in the
   prompt, the chip right-click menu.
4. Consistent with the other tabs: `list` keys in the inbox, `v` peek, `Enter` /
   `Esc` ladder, the `ctrl+shift+,`/`.` view sequence, standard dialog.
5. 60×16, 80×24, 200×60: section 11.

## 16. Tutorial checklist (AP6 prompt line; proposed, data owed to Q6/Q8)

Nothing here is built: the tutorial data and its headless test do not exist
yet (Q6). The Apprentice chapter is reserved (`tour.md`); these are the steps
the prompt line needs when it is written.

- Main tutorial:  none (the Apprentice chapter stays reserved; a model endpoint cannot be assumed on the user's machine)
- First visit:    the Apprentice window, first open with a built-in model ready: the `>` prompt row (anchor: the prompt field, the window's prompt geometry) · "Ask in your words; `{apprentice.send}` sends" · the `about` line (anchor: its `apprentice.about_menu` hit target) · "What you ask about is attached as a reference; click it to attach less" · a card's default button (anchor: a `mouse.apprentice_button` target) · "Nothing is imported or sent until you press it"
- Live tip:       an answer is running and the user presses `{nav.cancel}` → "`{nav.cancel}` stopped the answer; press it again to hide the window"
- Practice:       none (needs a model endpoint)
- Last card/help: `apprentice.send` — sends the prompt to the built-in model; `apprentice.stop` — stops a running answer
- Data and test:  **owed to AP6** (the prompt line and the built-in model are not built, so neither the window tour nor its tip can be anchored yet; QA-1938).
- Right press outside the window, one-Tab prompt (2026-11-20 fixes): none (no step uses either).

### 16.1 Tutorial checklist: the lens (AP3; data owed to Q6/Q8)

Nothing in tutorial data is built (Q6 has not built the data or the
headless test). What Q6 adds and Q8 tests for the lens:

- Main tutorial:  none (the Apprentice chapter stays reserved: it needs a running server and a client)
- First visit:    the Apprentice lens, first shown: (1) the tier, anchor the rail block's state row or, without a rail, the status line's left segment · "The tier says what the Apprentice may do: Tier 1 reads this project and never sends; Tier 2 sends only inside your scope and asks first"; (2) what it may and may not do, anchor the `cage` view item on the context line (`apprentice.view.cage`) · "The cage shows the scope it is held to and everything it dropped"; (3) cards and the inbox, anchor the first inbox row (`HitTarget::Row` of the lens) and the detail's default button (`mouse.apprentice_button`) · "What it hands over waits here; nothing is imported, applied or sent until you press `{apprentice.recipe_import}` or a button"
- Live tip:       the user leaves the lens with a send pending → "Leaving the Apprentice lens denied the request; `{apprentice.show}` comes back to it"
- Practice:       none (needs a client)
- Last card/help: `apprentice.show` — opens the Apprentice lens; `apprentice.view_next` — inbox, thread, activity, cage
- Data and test:  the first-visit tour is built (Q8 fix round, `assets/tutorial/tours.toml` id `apprentice`: three Look steps on the status line, the `apprentice.view.cage` view item and the lens; the headless test resolves every anchor at 80x24 or 160x45). **Owed:** the "leaving the lens denied the request" tip (needs a moment for a denied pending send; QA-1938).
- Request preview, View request, Show values, the leave question (playtest QA-2350, 2026-11-20): none (no tutorial step has a pending request; the owed tip QA-1938 is unchanged).

### 16.2 Tutorial checklist: threads and memory (AP6)

- Main tutorial:  none (the Apprentice chapter stays reserved: it needs a model endpoint)
- First visit:    a fourth step of the Apprentice lens tour (`tours.toml`, id `apprentice`): anchor the `memory` view item on the context line (`context:apprentice.view.memory`, fallback the context line) · "Tasks have the thread view; what it keeps for this project, the memory view. Notes, never instructions." (Look only)
- Live tip:       moment `apprentice-threads-or-memory` (the first task thread or the first Memory handoff; checked after actions and notices, so one that came while the window was up shows once it is hidden; once a session, three showings in all) → "Apprentice tasks are in its thread view, what it keeps in its memory view." (`tips.toml`, id `apprentice-threads-memory`)
- Practice:       none (needs a model endpoint)
- Last card/help: `apprentice.view.memory` — opens the Apprentice memory view; `apprentice.thread_next` — shows the next Apprentice thread
- Data and test:  built in the AP6 fix round: the tour step and the tip are tutorial data; the headless tutorial test resolves the new anchor and placeholders; `tutorial::live_tests::the_apprentice_tip_waits_for_the_window_to_hide` plays the tip. Owed to the Q8 fix round: a tour of the Apprentice **window** itself (a tour never shows over an overlay today, so the window cannot carry one) and the §16 prompt-line tip.

### 16.3 Tutorial checklist: the observer and Recast tab names (AP6)

- Main tutorial:  none (needs a model endpoint; the tutorial never assumes one)
- First visit:    none (the observer only says something once a model is configured; the lens tour already shows the activity view where its rows appear)
- Live tip:       none (a background turn is not something the user did; a tip would interrupt work the user did not start)
- Practice:       none (needs a model endpoint)
- Last card/help: none (both actions are palette rows the help overlay lists from the live keymap)
- Data and test:  none needed

### 16.4 Tutorial checklist: `cook_recipe` refusals that teach (QA-2322, 2026-11-20)

- Main tutorial:  none (needs a model endpoint)
- First visit:    none. Live tip: none. Practice: none (needs a model endpoint)
- Last card/help: none
- Data and test:  none needed (the refusal card's layout is unchanged; it gains an instead line)

### 16.5 Tutorial checklist: the Tier-3 autonomous-run views (AT9)

The Tier-3 run panel (runs/plan/activity/findings/coverage/approvals) is an
advanced, deliberate, opt-in surface: an autonomous run touches the target and,
at a remote endpoint, uploads continuously. The tutorial only ever teaches
harmless actions (`tour.md` §6, §13), and the **Apprentice main-tutorial chapter
is reserved** (`tour.md`: the chapters are Navigation, Traffic, Recast, Insertion
points, Scan, Settings; Map and Apprentice reserved), so there is nothing to add.

**Approvals-view safety affordances (AT9 UX review, 2026-11-24).** The parked
approvals never let a mutation slip by unseen or by one stray key:
- The **Approvals switcher entry carries a `warn` count badge** (`Approvals 3`)
  visible from every other view, so a parked send is never hidden on another tab.
- **`[ Allow always ]` is kept off the Approve / Deny bar**, drawn apart on its
  own line naming the scope it covers (`every send this run · still scope-caged`)
  and armed on release — never a one-key no-confirm primary beside Approve. A
  confirming toast names the standing rule when it is set.
- Every row names its **target host** where known (a send's URL host, a tool
  run's target; a `run_check` carries none at park time — its host lives in the
  stored request row the policy does not resolve); the **selected row adds a
  fuller detail line** (method + URL / tool target).
- A muted footer states the fail-closed contract: `waiting rows are denied if
  you hide, stop or quit`. Approve reads `ok`, Deny / Deny-all `danger`.
- The **upload disclosure shows before a run starts** (the configured
  endpoint's posture: `local · stays on this box` or `⚠ remote · leaves this
  box`), so the Start offer already says where data would go. The title glosses
  the posture in plain words (`safe sends auto · mutations ask you`). Under 100
  cols the sheet carries a top `─ Apprentice ─` rule.

**Playtest fix round (2026-11-26).** What the live run of the panel changed:
- **Start starts.** `[ Start ]` begins a run of the **queued goals** against the
  configured model endpoint (the AP6 driver's transport; the AT10 remote gate,
  the AT7 policy and the ScopeCage unchanged). It refuses, saying which, without
  a goal (it opens the `goal>` line instead), a configured endpoint, `allow_remote`
  for a remote endpoint, or this session's consent to a remote endpoint (the
  ordinary consent dialog, worded for a run; a yes only records the consent and
  Start is pressed again). Nothing starts by itself.
- **Goals before a run.** `[ Goal ]` is offered while idle: a typed goal is
  `[queued]` in the Run view and seeds the next Start (8 at most; `[ Clear goals ]`
  drops them). During a run it is added to the run.
- **Its own key context**, `[apprentice_run]`, so every control has a keyboard
  path (provisional chords, `keybindings.md` §3.11) and the rows' `[y]` / `[n]`
  do what they show. The typed line is a bare text field (every printable key is
  text, a caret, sideways scroll, pasted lines joined by a space).
- **Not a trap.** Halt, the palette, help, the quick menus, quit, the window
  toggle and the lens key work from inside the panel. An overlay opened from it
  denies nothing; hiding, the toggle, the lens key, a confirmed quit and halt
  deny every parked request. **Halt also stops the autonomous run.**
- **No false confirmations.** A control that cannot act says why (`No run is
  active`, `Allow always not set · nothing is waiting`, `Not delivered · no run
  is active`); a palette `approve` / `allow always` on a hidden panel only shows
  the approvals view.
- **One disclosure everywhere.** No surface says `local` or `never leaves this
  box` while the configured endpoint is remote: the window edge reads `remote ·
  host:port · not in use` when HEXE is not talking to it, the lens trust line
  `nothing sent yet · remote endpoint · host:port`, and after a remote run
  `… went to host:port`. The banner reads `model endpoint not configured ·
  Settings › Apprentice sets it` for an unset endpoint (never `local`; CQ-18), adds `unencrypted` for plain http, and cuts
  a long host in the middle so the port stays.
- The status line shows the panel's own hints from the live keymap; the frame
  is titled ` Apprentice · Tier 3 run `; the sub-view, row and queued goals come
  back after hide / show; the palette finds the family by `tier`.

**Second playtest fix round (2026-11-27).** What a live autonomous run changed:
- **Out of scope never asks.** The policy asks the facade's own scope cage
  *before* it decides, for sends, checks and tool runs: what the cage drops is
  dropped without an approval row (it is in the activity log as `drop not sent
  … · scope cage: …` and in the lens cage view's drop list). A request HEXE
  cannot build at all (bad URL, unknown check or row) errors without asking.
- **A run is stated everywhere.** While a run is starting or active, with the
  MCP server on or off: the status line has a run chip (` Run ● running `, ` Run
  ● paused `, and loud, never giving way, ` Run ● 2 waiting for you `; a click
  opens the panel, nothing opens or approves by itself), `Apprentice ○ off` is
  not drawn beside it; the rail's state row reads `● run · 2 wait` / `● run ·
  paused` and opens the panel; the lens's status left reads `Tier 3 run ·
  running · 2 waiting for you · local` and its cage view leads with the run,
  its workers' tools and what decides a request. The first request that parks
  while the panel is hidden toasts once (`A run request waits for you · …`);
  a run that ends while hidden toasts its outcome.
- **Read before approving.** Every waiting row is `POST host:port /path` (the
  port always, so two ports never look the same; a check or tool run names
  itself and its target). The selected row adds the full URL and `[ Read all ]`:
  `Enter` (`nav.confirm`), the button or `apprentice.tier3_detail` open the
  request in full: method, URL with port and query, every header as HEXE built
  it (the values of credential headers are masked `«redacted»`; there is no
  reveal in this view yet), the body (the first 2 KiB, a non-UTF-8 body as its
  size), or a check's name, target, request line and point, or a tool run's
  action, tool, target and the argv HEXE built. Values wrap, never cut;
  everything passes the escape model; `… truncated · HEXE shows the first part
  only` marks a cut. Up/down scroll, a last row names what is below, `Esc` or
  `Enter` go back to the list (`Esc` never hides the panel from the detail).
  The window grows with the terminal: half its width up to 110 cells, two
  thirds of its height up to 32 rows (never under 68×20; the sheet under 100).
- **Cancel item is true.** A pending item: `Work item cancelled · it will not
  run`. A claimed one: its worker is cancelled, the request it has waiting is
  withdrawn (never sent), the item reads `[failed] … · cancelled by operator`,
  the run goes on; the toast says `Stopping work item · its waiting request is
  denied · a sent one finishes`. A finished one: `That work item already
  finished`.
- **The last run stays.** A run that ended or was stopped keeps its goals,
  plan, activity, facts and coverage and its counters until the next Start; the
  title reads `last run ended · <outcome> · worked 1m 05s`, the Run view `Last
  run · ended · …` above `Next run`, the plan's leftovers `[not run]` /
  `[stopped]`. A new run starts clean: no previous outcome line.
- **Coverage is recorded** where a worker really sent a request or ran a
  check: one row per `METHOD host:port /path` (no query) or `check <id> on
  request #N`, with its hit count. Nothing that was dropped or denied counts.
- **Allow always leaves a trace.** It covers *new* requests only: the rows
  already waiting stay and still need an answer (the toast and the line under
  the rows say so). While it is on the title reads `allow always ON · <what it
  covers>` instead of the posture, the Run and Approvals views show the rule,
  and `[ Clear rule ]` / `[clear]` / `apprentice.tier3_clear_rules` drop it
  (requests ask again; nothing already sent is recalled).
- **Activity records what happened:** `sent POST host:port /path → 200` (no
  query, no body), `drop not sent … · scope cage: …`, `oper approved …` /
  `denied …`, `oper message to the planner: …`, goal added, pause / resume,
  stop, a cancelled item, a model-endpoint retry and the run's end.
- Also: deny, stop and cancel give different reasons (no `the run was
  cancelled` on a live run); the clock ticks each second while the panel is
  shown and reads `paused 12s · worked 42s`; an unreachable model reads `model
  endpoint not answering (…) · retry 2 of 3 in 4s` instead of `the planner is
  thinking`; a paste cut at the line's limit says so; the lens key is labelled
  `lens = deny` while a request waits; the quit dialog names the run and the
  waiting rows; the lens and the window edge say `unencrypted` for a plain-http
  endpoint; the fourth tab is `Facts` (`N facts · M became findings`, a finding
  marked `finding #id`), agreeing with the counters.
- Not in this round: a tool run still fails closed before the policy (QA-2512).

**Third fix round (2026-11-27, third live playtest): an approve only ever
applies to a request the operator has had on screen.**

- **The detail is of one request.** It is bound to that request's id. An answer
  given from it (approve or deny, key or button) closes it and shows the list;
  it never slides onto the next request. When its request leaves the queue for
  any other reason (cancelled, withdrawn, the run stopped) it closes too, with a
  toast (`Detail closed · that request is no longer waiting` / `… · the run
  stopped · that request was not sent`) and the same in a muted line of the list.
- **Rows settle before an approve counts.** A waiting row must have been shown
  where it is for half a second (`tier3::APPROVE_SETTLE`, 500 ms) before `y`,
  its `[y]`, `[ Approve ]` or approve-all apply to it. Rows keep their time only
  when the list grew at its end; when a row leaves (everything below moves) or
  the list comes into view (the view was switched to, the panel opened, a detail
  closed) every row starts anew. An approve that arrives sooner is ignored and
  the footer says `approve ignored · rows just changed · read the row first`.
  Deny is immediate (it sends nothing). The selection follows its
  request by id when earlier rows leave. (QA review:) the settle time also
  starts again when the selection moves (the selected row's two extra lines
  move every row between), when the panel comes back from under the palette,
  help or a dialog, and on a resize; an opened detail has its own settle time
  (`Enter y` on a row that just slid under the selection is ignored, with the
  toast `Approve ignored · read the request first`, since the footer is not
  drawn over the detail). Approval ids are unique for the whole process, so an
  answer meant for an earlier run's request never reaches a new run's.
- **Every approve / deny control carries a request id** (rows and the bar's
  `[ Approve ]` / `[ Deny ]` alike), never a row index or "the selection when
  the click arrives".
- **Rows show the query.** A send's row and the detail header read `POST
  host:port /path?query` (and any `;param`), escaped, the query bounded (120
  cells) and the row cut in the middle so its end stays. The activity log and
  the coverage keys still leave the query out, and now `;param` path
  parameters too (a `;jsessionid=` never lands in a key).
- Also: the status-line run chip opens the Approvals view while rows wait; an
  Activity row reads `sent POST …` once; a cut body's line says `N bytes · first
  M shown`.

- Main tutorial:  none (Apprentice chapter reserved — `tour.md`; a model endpoint and an authorised autonomous run cannot be assumed, and starting/approving autonomous sends is never a harmless tutorial action)
- First visit:    none (the existing Apprentice first-visit tour — §16.1, `tours.toml` id `apprentice` — is unchanged; an autonomous run is not auto-walked on first open)
- Live tip:       none (every Tier-3 control either sends, approves a send, or stops a run — none is a harmless tip action per `tour.md` §13)
- Practice:       none (needs a model endpoint and an authorised target)
- Last card/help: none for the tutorial; the panel and its controls are reachable from the command palette and help (`apprentice.tier3_show` and the `apprentice.tier3_*` actions, generated from the live keymap — the default chords are the operator's call)
- Data and test:  none needed (no tutorial step references the Tier-3 views; the existing headless tutorial test is unaffected)

### 16.6 Tutorial checklist: a waiting request taller than the sheet (UA1, APPRENTICE-01, 2026-11-26)

- Behaviour: when the exchange area cannot hold every row (a Tier-2 send card at 80x24 is about 13 rows, the sheet 9), its last row reads `↓ N more · <nav.page_down>` and `PgDn`/`PgUp`/the wheel scroll inside the focused card (from its first row down to its button row, never past either); once the focused card's head has scrolled off, the first row reads `↑ N above · <nav.page_up>` (fix round; lines merely scrolled above a card that shows whole get no cue). Before, the view snapped to the card's first row, so the body and `[ Deny ] … [ Approve ]` could not be reached. `z open` is still dropped from the 80-column status line (left for UA2: pinning it pushes `n deny` out).
- Main tutorial:  none (needs an MCP client). First visit: none. Live tip: none. Practice: none.
- Last card/help: none.
- Data and test:  none needed; regression `a_waiting_request_taller_than_the_sheet_scrolls_into_view_at_80x24` (`apprentice/tests.rs`).

### 16.7 Tutorial checklist: the Tier 2 start confirm (2026-12-06)

- Main tutorial:  none (the tutorial runs in the example project, where the
  Apprentice does not start; no step starts Tier 2).
- First visit:    none.
- Live tip:       none (the question explains itself).
- Practice:       none.
- Last card/help: none (no new action; `apprentice.start_tier2` keeps its row).
- Data and test:  not needed.

---

## 17. The Apprentice view: one lens with tabs [AP7] — **build after ST5**

Status: spec, 2026-12-19, no code. **Build after ST5** (user, 2026-12-19:
every UI change waits for the semantic-tree redesign; ST5 ports the
Apprentice lens "as it is" first). Written for the tree (rule 10): a tree
builder plus role renderers, no new `HitTarget` kind, no private focus
enum, no draw path that reads `AppState`; lens shell only (rule 11). Keys
are `{action.id}` placeholders; suggestions are in `keybindings.md` §3.11
("Post-ST UI specs"). Open points for the user: §17.13. Checklist: **AP7.0**
(engine, can build before ST5) and **AP7** (UI, `depends: ST5, AP7.0`).

### 17.1 What changes, and what does not

The user's ask (2026-12-19): *a full lens-shell view instead of the
drawer, with tabs: at least conversation, tool/activity history, and a
graph/context view*. Today the conversation lives in the **window**
(§3.1, an overlay over another view, 68×20) and the lens only shows its
transcript read-only (`thread`); the Tier-3 run panel is a mode of the
window (§16.5). After AP7:

| Today | After AP7 |
|---|---|
| Window / sheet overlay holds the prompt, the latest exchange and its cards | **Retired** (recommendation, §17.13 item 1). The prompt, the exchange and the cards live in the lens's `conversation` view |
| Lens views `inbox thread activity cage memory` | `conversation` (default) `inbox` `activity` `context` `cage` `memory` `run` |
| `thread` view: read-only transcript and the thread row | **Becomes `conversation`**: the same transcript and thread row, plus the `about` line and the prompt at the bottom, plus the cards in place |
| `activity`: one log line per call | the same log as a list, plus a detail column for the selected call (arguments digest, result digest, the entities it touched, its handoff, the cage verdict) |
| — | **`context`**: the entities the conversation touched, drawn as the canonical entity graph's tree with the Map card beside it, and what the next question carries |
| Tier-3 run panel inside the window | the same panel as the `run` view (only when Tier 3 is configured) |
| `apprentice.toggle` shows / hides the window | shows the lens at `conversation` with the prompt focused; pressed in the lens, goes back where you were (§17.3) |

**Unchanged, and binding on AP7:** the handoff model (§2), every card
(§4), the scope cage, the tiers and the Tier-2 start confirm (§13 item 9),
approvals and their fail-closed rules (§3.3, §7.1: retarget, `check it
first`, Deny is default, the approve grace of decisions.md 2026-11-29),
redaction (§7.3 tokens in paths, masked credential headers in the run
view), the honesty of the trust line (§7), memory and its review mode
(§7.2), the observer (§7.3), persistence (§2.1). No parallel data model:
every view reads the existing `ApprenticeSnapshot`, `HandoffLog`, thread
files, activity log and the entity graph's world. Nothing auto-sends
(rule 9): every send and check still waits for the user's key on its card.

### 17.2 The views

Context line (L7): lens chip ` Apprentice ` (only without the rail), then
the views `conversation  inbox  activity  context  cage  memory  run`, the
needs-me count `2 new` (`warn` bold) right-aligned, and the observer badge
(§7.3). Give-way (L7): views collapse to the active one first (`conversation
· …`), then the badge drops to its short form; the count never drops. `run`
is in the tree only when `[apprentice.tier3]` is configured (otherwise not
a node at all, since it would offer nothing); while a run has parked
requests it carries the `warn` badge `run 2` from every other view (the
AT9 rule "a parked request is never hidden on another tab", now on the
context line). `apprentice.view_next` / `prev` walk them in this order.

| View | List column | Detail column |
|---|---|---|
| `conversation` | thread row, transcript of the shown thread, `about` line, prompt | the selected transcript item's card (or the pinned pending card) |
| `inbox` | as §7 | as §7 (Asked · Did · Handed over) |
| `activity` | tool calls and events, newest first | the selected call (§17.5) |
| `context` | Attached (next question) + Touched (entity tree) | the Map card of the selected entity (§17.6) |
| `cage` | as §7.1 | none (one column at every width) |
| `memory` | as §7.2 | as §7.2 |
| `run` | the AT9 panel, its own sub-views row (runs, plan, activity, findings, coverage, approvals) | the AT9 detail (`Read all`) |

Width levels as every lens (L3): under 100 the list column alone, `Enter`
opens the detail full width, `Esc` returns, `{apprentice.peek}` peeks it
under the list; 100 to 149 list │ detail; 150 and up rail │ list │ detail.
**`conversation` gives the list the larger share**: list `max(56,
⌈0.56·W⌉)` from 100 cells (the transcript is what is read), detail the
rest, at least 44; at 150 and up rail 17 │ list `max(64, W − 17 − 62)` │
detail 62. Every other view keeps §7's split.

### 17.3 Opening and leaving: the toggle and the `about` capture

- `{apprentice.toggle}` from any place or lens: shows the Apprentice lens
  at `conversation`, prompt focused. Before it switches, the dispatcher
  takes the **`about` capture** from the place being left: the focus
  path's nearest `EntityRef` node (§6 of `semantic-tree.md`: the same
  lookup as `graph.pivot`) and, when the focused node is a `RequestView` /
  `ResponseView` with a selection, the selection (at most 256 bytes) and
  the message's history id. This replaces the window's "what was selected
  under the window when it opened" (§3.1) with a rule that works the same
  in every ported view, because it reads only the tree. Nothing is copied:
  the capture holds references the model reads through the bounded tools.
- `{apprentice.toggle}` pressed **in** the Apprentice lens: returns to the
  place it was opened from, focus restored by key path (§8 of
  `semantic-tree.md`; gone node → sibling → parent). With no origin (the
  lens was reached by the rail or `Go to`), it does nothing and says so
  in the status line: `Opened from the rail · nothing to go back to`.
- `{apprentice.show}` (rail, Space menu, `Go to`) opens the lens at its
  last view without a capture (the `about` line keeps its last value).
- **Leaving the lens** (toggle back, any other lens or place, a quick menu
  row that navigates) denies every send and check pending at that moment,
  reason `lens_left`, toast `Lens left · 1 pending send denied` (§7.1,
  unchanged). Palette, help, the context menu, dialogs and the Import
  confirm over the lens are not leaving. A request that arrives while the
  lens is not shown waits behind the status chip (§3.4: ` Apprentice ● T2 ·
  1 send waiting `, `warn` bold, never gives way) until the lens is shown
  or the queue's timeout denies it; it can never be approved from the chip
  (a click opens the lens, the card starts on Deny, the 1 s approve grace
  runs).
- The status chip (§3.4) is unchanged except its click and its menu's
  `Open window` row: both open the lens at `conversation` (`Open lens`).

### 17.4 `conversation`

```text
80×24 (one column; the detail opens with Enter)
 Apprentice  conversation · …                      2 new
 your pentest data never leaves this box
 threads  main   #1 cart API ↻   #2 jwt •
 > cook a recipe for url encoding the payload twice and then
   base32 encoding it
   cook_recipe · ok · 3 steps in, 1 recipe out
 ▸ Recipe "url2-base32"                                  new
   1 url-encode  2 url-encode  3 base32-encode
   [ Import ]  [ Copy ]  [ Open in Transmuter ]
   model says · qwen3
   Imported it as a recipe you can apply in Transmuter.



 about  #23 POST /api/v1/cart · selection qty
 > ask the Apprentice · main…
 T1 · local │ Intercept off   Enter import · Tab prompt · Sh-F9 halt · ^P
```

```text
160×45 (rows 0–9 and the last three shown)
 ▸ Traffic     │ conversation  inbox  activity  context  cage  me… 2 new│ Recipe "url2-base32"          new · 1 m ago
   Map         │ your pentest data never leaves this box               │─ Asked ──────────────────────────────────────
   …           │ threads  main   #1 cart API ↻   #2 jwt •              │ > cook a recipe for url encoding the payload
               │ > cook a recipe for url encoding the payload twice    │   twice and then base32 encoding it
               │   and then base32 encoding it                         │ about  #23 POST /api/v1/cart · selection qty
               │   cook_recipe · ok · 3 steps in, 1 recipe out         │─ Did 1 ──────────────────────────────────────
               │ ▸ Recipe "url2-base32" · new                          │ cook_recipe · ok   13:58:02 · 3 steps in, 1 …
               │   model says · qwen3                                  │─ Handed over ────────────────────────────────
   …           │ about  #23 POST /api/v1/cart · selection qty          │ ▸ Recipe "url2-base32"   3 steps   new
 ▸ Apprentice 2│ > ask the Apprentice · main…                          │   [ Import ]  [ Copy ]  [ Open in Transmuter ]
   ● T1 · local│                                                       │
 Apprentice › Tier 1 read-only · local │ Intercept off   Enter send · Tab card · Sh-F9 halt · ^P palette · Space menu
```

- **List column, top to bottom:** the trust line (§7, unchanged, wraps to
  two rows at most) and the temporary-project row; the **thread row**
  (§7.2: labels, markers, overflow and fold unchanged); the **transcript**
  of the shown thread, anchored to the bottom (oldest at the top): `>`
  prompts (accent `>`), tool lines (§3.1 wording: never `ok` before it
  happened), handoff rows, prose under its `model says · <name>` /
  `client says · <name>` label (muted, data, never a card, §7.1), memory
  and task rows (§7.2); then the **`about` line** (§3.1 semantics: live
  until a prompt is sent, then frozen with the exchange; its click opens
  `Attach the selection` / `Attach the request only` / `Attach nothing`,
  `apprentice.about_menu`); then the **prompt** (§6, two rows, never
  scrolls away; `ask the Apprentice · main…`, `ask task #2 · jwt audit…`,
  `task #2 · answering… · Esc stops`).
- **Cards in the transcript.** In two or three columns a handoff is one
  selectable row in the transcript (`▸ Recipe "url2-base32" · new`) and its
  card is in the detail column (the inbox detail's component: Asked · Did ·
  Handed over). In one column (under 100) the card is drawn **in place**
  under its tool line, as the window drew it (the window's give-way rules of
  §3.1 apply to it), so the flow "type, read, press Import" needs no `Enter`.
- **Pending sends and checks are pinned.** While one is pending, the detail
  column shows it whatever is selected, with a muted head `waiting for you ·
  task #3` (two or more: the oldest, `+N more need you · {apprentice.view.inbox}`
  under it); in one column it is drawn above the `about` line, the
  transcript scrolls above it. The user can never be unaware of a pending
  request; it is never off screen in the view that can answer it (§3.1 rule,
  carried over).
- **Focus stops** (Tab order, the tree's order): thread row → transcript →
  detail card (its buttons) → prompt. On opening by the toggle the prompt
  has focus; by `{apprentice.show}` the last focused stop (by key path). The
  §3.3 rule "a card key acts only on a card the last frame drew focused" and
  the retarget rule (§7.1) hold unchanged: they are the card's, not the
  window's.
- **`Esc`**: while an answer runs, stops it (§13 item 7); in a focused card
  or the prompt, moves focus to the transcript; in the transcript, does
  nothing (the lens is a place; `Esc` never leaves it and never denies:
  leaving is the toggle or another lens). Status hint `{apprentice.toggle}
  back` instead of the window's `Esc hide`.
- **Off and not ready.** With the server off the transcript is replaced by
  the off state of §5 (the window's copy) with `[ Start ]` (Tier 1) and the
  Tier-2 row (which asks, §13 item 9); the prompt row reads as §6's disabled
  forms (`prompts come from your MCP client · 1 connected`, `no model ·
  Settings › Apprentice`).

### 17.5 `activity`

List (newest first; today's calls of every thread and every client, as
§7.1 keeps them), columns:

| Column | Width | Content |
|---|---|---|
| marker | 2 | `▸` |
| Time | 8 | `13:58:02` |
| By | 10 | `main`, `task #2`, `observer`, `namer`, `client` (§7.3 names), escaped, cut |
| Tool | 18 | `cook_recipe`, `query_history`, `send_request`, or an event (`listening`, `connected`) |
| Result | 9 | `ok` (`ok`), `refused` / `failed` / `dropped` (`danger`), `waiting` (`warn`), `denied` (`text_muted`) |
| What | flex, ≥ 20 | HEXE's detail line (§7.1: from the typed result, never the result word again) |

Give-way: By, then Time shortens to `13:58`, never Result. Filter `/` (as
today) plus one chip `this thread` / `all` (`apprentice.activity_scope`),
default `all`. Empty: `No tool calls yet · {apprentice.toggle} opens the
conversation`.

Detail of the selected call (sections are rule headers, as the inbox
detail):

```text
query_history · ok                              13:57:40 · main
─ Arguments ─────────────────────────────────────────────────
 host  shop.example   status  2xx   limit  50
─ Result ────────────────────────────────────────────────────
 14 rows · 3 endpoints · newest #231
─ Touched 4 ─────────────────────────────────────────────────
 host:shop.example                                    ↗
 endpoint:GET https://shop.example/api/v1/cart        ↗
 request:#231   request:#229                          ↗
─ Cage ──────────────────────────────────────────────────────
 Tier 1 · read only · nothing sent
```

- **Arguments**: the call's arguments as HEXE parsed them (typed fields,
  one `name  value` pair each), never the raw JSON; model-written values are
  escaped and cut at 120 cells each, 4 KiB in all (`… N more`). Secret-like
  path and query values read `{redacted}` (§7.3 rule, the same function).
- **Result**: the typed digest line(s) HEXE recorded (the `Did` detail);
  no raw request or response bytes, ever (retrieval, not ingestion).
- **Touched N**: the entity refs the call read or produced (AP7.0), each an
  `EntityRef` row (`graph.pivot`, `Enter` opens it in `context`); a ref that
  no longer resolves reads `gone` (muted, no actions). Bounded: 16 per call.
- **Handed over**: present when the call made a handoff: one row, `Enter`
  opens it in `inbox`.
- **Cage**: the verdict for a target-touching call (`in scope · sent`,
  `dropped · out of scope`, `held · waiting for you`, `denied by you`);
  Tier 1 calls read `Tier 1 · read only · nothing sent`.

### 17.6 `context`: the graph the conversation touched

What the user asked for as "graph/context". It **is the canonical entity
graph** (`docs/ux/entity-graph.md`, the Map's world): no second graph, no
copied rows. What is new is only the **selection of entities**: those the
shown thread's tool calls touched, and those the next question carries.

```text
120×40 (list 57 │ card; rows 0–14 shown)
 Apprentice  context · main                    2 new │ ▸ shop.example                     host · in scope
 ─ Attached to the next question ─────────────────── │ ─ Facts ──────────────────────────────────────────
 ▸ request:#23 POST /api/v1/cart                 ↗   │ addresses  10.0.4.12
   selection  qty                                    │ services   443/tcp https · 80/tcp http
 ─ Touched by main · 9 ───────────────── all threads │ ─ Seen ───────────────────────────────────────────
   ▾ ● shop.example                       ×6   1 m   │ first 12:01 · last 13:58 · 231 requests
     ▾ /api/v1/cart                       ×3   1 m   │ ─ Next ───────────────────────────────────────────
         GET   POST                       ×2         │ Show its traffic · Open in Map · Pivot…
         param qty  (json)                ×1         │
     ▸ /login                             ×1  12 m   │
   ▸ ● auth.shop.example                  ×1  20 m   │
     finding #3  Reflected input in q     ×1  20 m   │
     point  body.json.value qty           ×1   1 m   │
```

- **Attached to the next question**: the live `about` references (§17.3),
  each an `EntityRef` row (requests as `request:#id`, nodes as their ref
  text), plus the selection as a muted `selection <name>` row. Row actions:
  `{apprentice.detach}` (remove it from the next question), `graph.pivot`.
  `{apprentice.attach_entity}` on any Touched row adds that entity (at most
  8 references; the 9th is refused `8 references at most · detach one`).
  Empty: `Nothing attached · the next question carries no reference`.
- **Touched by <thread> · N**: the union of the refs recorded on the shown
  thread's tool calls (AP7.0), resolved against the world, **drawn with the
  Map tree's own hierarchy and row anatomy** (`map.md` §3: host › endpoint
  (method rows, §3.11) › param; scope marker `●`/`○`, unseen rows, compact
  folders), the rows the Map would draw for those entities and their
  ancestors only. Entities with no place in the host tree (findings,
  insertion points, cookies, JWTs, credentials, sessions) follow as flat
  rows under their host when they have one, else at the end. Two columns
  are added at the right: `×N` (calls that touched it) and the age of the
  last touch. The chip `all threads` (`apprentice.context_scope`) widens
  the set to every thread of the project (and the observer's turns).
  Order: the Map's order (hosts by name), never by touch count, so the tree
  reads the same as in the Map.
- **Detail column: the Map card** of the selected entity (`map.md` §7 and
  §7.6, the same card builder and tree builder, read the same way), with its
  own `Next` rows. Every action on the card is the Map's, with the Map's
  confirms (a `Run ▸` row still asks before it fires a tool, scope still
  applies): opening the card here adds no new way to touch a target.
- **What the model can see is not what this view shows.** This view is the
  user's; the model reads entities through `get_entity` digests (tags yes,
  notes no, entity-graph.md answer 5). The view never claims the model saw
  more than the call returned: a row means "a call named this entity", and
  its `Touched` detail in `activity` says which call.
- **Live.** The world's live refresh (entity-graph.md P6) updates rows in
  place; touched sets update when an activity notice arrives (coalesced).
  Resolution of refs runs on the graph worker, never on the UI thread; rows
  not yet resolved read `resolving…` (muted), a stale answer is dropped.
- **States.** No thread: `No conversation yet · {apprentice.toggle} starts
  one`. A thread whose calls touched nothing: `Nothing touched yet · the
  entities its tool calls read show here`. Server off: the view still shows
  what persisted threads touched (read-only facts), with the muted line
  `The Apprentice is off · this is what earlier conversations touched`.
  Temporary project: the second trust-line row as §7.

### 17.7 `run`

The AT9 run panel (§16.5, `docs/design/apprentice-tier3.md` §5, §7) moves
unchanged into the lens: its sub-views row (`runs plan activity findings
coverage approvals`, `Approvals 3` badge in `warn`) sits where the thread row
sits in `conversation`; its upload-disclosure banner replaces the trust line
while the view is shown; `[ Allow always ]` stays off the Approve / Deny bar;
`Read all` opens in the detail column; the run chip, the masked credential
headers, the 500 ms approve settle and the "out of scope never asks" rule
are unchanged. Leaving the lens denies parked run approvals as it denies
Tier-2 sends (the AT9 fail-closed rule, now on the lens instead of the
window). The panel's frame title ` Apprentice · Tier 3 run ` becomes the
status line's left segment `Apprentice › Tier 3 run · running · local`.

### 17.8 Keys (action ids; chords are the user's, `keybindings.md` §3.11)

New: `apprentice.view.conversation` (the old `apprentice.view.thread` is
kept as an alias that resolves to it), `apprentice.view.context`,
`apprentice.view.run`, `apprentice.activity_scope`,
`apprentice.context_scope`, `apprentice.attach_entity`, `apprentice.detach`,
`apprentice.open_in_map`.
Changed meaning: `apprentice.toggle` (§17.3), `apprentice.zoom` (an alias of
`apprentice.view.conversation` while the lens is shown; nothing else to zoom
into). Everything else keeps its id and chord (§8). Contexts: the lens's
lists keep `[apprentice_inbox]` (`[list]` under it); the transcript gets
`[apprentice_thread]` (inherits `[apprentice_inbox]`: bare keys act on the
selected row, never in the prompt); the prompt keeps `[apprentice_prompt]`;
the context tree inherits the Map tree's `[map_tree]` movement keys (`map.md` §4)
so the tree moves as in the Map. Hints (L12) per stop: transcript `Enter
open · Tab prompt · {apprentice.toggle} back · Sh-F9 halt`; prompt `Enter
send · Tab card · Sh-F9 halt · {apprentice.toggle} back` (`send` and `halt`
pinned, as §8); context tree `Enter card · {apprentice.attach_entity}
attach · . pivot`.

### 17.9 Mouse

Every row and control is a node; its click is the node's gesture (ST3), so
there is nothing to add to the hit map. Transcript rows: click selects,
double-click opens (inbox detail). Thread labels, the `about` line, the
chips (`this thread`, `all threads`), view items, `2 new`, the run badge,
card buttons (destructive and approve on release, as §10), tree rows
(click selects, the `▸`/`▾` toggles), the `↗` of a Touched row (opens it in
`context`), the card's rows. Wheel scrolls the column under the pointer
without moving focus. Right-click on a Touched or Attached row opens the
entity's context menu: pivot rows first (`semantic-tree.md` §6), then
`Attach to next question` / `Detach`, `Open in Map` (`apprentice.open_in_map`: the Map lens with that entity selected; leaving the Apprentice lens, so the §17.3 denial rule applies).

### 17.10 Sizes

| Size | What must hold |
|---|---|
| 60×16 | one column; `conversation` keeps: context line, thread row (shown label only), 4 transcript rows, the pinned pending card's head and buttons when one is pending (the transcript yields to it), `about`, prompt (1 row), status line |
| 80×24 | one column (mock above); cards in place; `Enter` opens the detail, `{apprentice.peek}` peeks it |
| 120×40 | list │ detail; `context` 57 │ card |
| 160×45 | rail │ list │ detail (mock above) |
| 200×60 | as 160, the detail takes the room (`conversation` list `200 − 17 − 62 = 121`) |
| below 60×16 | the shared too-small state; nothing pending is denied by it (only leaving denies) |

`color = "none"` and 16 colours: the tier keeps §9's cues; `Tier 2` reverse
+ bold; the pending card's head is bold and worded (`waiting for you`); the
Touched `×N` column is text, not colour.

### 17.11 Tree schema (rule 10)

Format of `semantic-tree.md` §17. `«…»` is text HEXE did not write: the
model's, a client's, a target's or a plugin's (see §17.13 item 3 for which
`Origin`); every such text is a value or description, never a label.

```text
Lens(apprentice) "Apprentice"                       ctx=apprentice           #apprentice
├─ TabList "Views" {apprentice.view_next, apprentice.view_prev (agent=read)}   #apprentice/views
│  ├─ Tab "conversation" [selected?] {apprentice.view.conversation (agent=read)}
│  ├─ Tab "inbox" value="2 new" … Tab "activity" … Tab "context" … Tab "cage" … Tab "memory"
│  └─ Tab "run" value="2 waiting" [only with Tier 3 configured] {apprentice.view.run (agent=read)}
├─ Status "Trust" = "your pentest data never leaves this box" | «… go to api.example.com:443»   #apprentice/trust
├─ Status "Tier" = "Tier 1 read-only · local" | "Tier 2 scope-caged send · remote · host:port"  #apprentice/tier
│     {apprentice.halt (Destructive)}
├─ TabPanel "conversation"                                                    #apprentice/conversation
│  ├─ TabList "Threads" → Tab "main" | Tab "#1" = «cart API» [busy?, selected?] {apprentice.thread_next/prev, mouse.apprentice_thread}   #threads/thread:<id>
│  ├─ Log "Transcript" count=n ctx=apprentice_thread                          #transcript
│  │  ├─ ListItem "Prompt" = «cook a recipe …»                               #transcript/thread:<t>/ordinal:i
│  │  ├─ ListItem "Tool call" = "cook_recipe · ok · 3 steps in, 1 recipe out"  {apprentice.open → activity}
│  │  ├─ ListItem "Handoff" = "Recipe" — «url2-base32» [selected?] {apprentice.open (agent=read)}   #transcript/handoff:<id>
│  │  └─ Article "Model says" description="qwen3" = «prose»  (never a card, no actions)
│  ├─ Article "Handoff card" [focused?] (§4 card subtree; detail column, or in place under 100)   #card/handoff:<id>
│  │  ├─ Heading "Recipe" = «url2-base32» · Paragraph "Asked" = «prompt» · List "Did" · Region "Handed over"
│  │  └─ Toolbar "Buttons" → Button "Import" (Primary) {apprentice.recipe_import} · "Copy" · "Open in Transmuter"
│  │       · (Send/Check) Button "Deny" (Primary) {apprentice.send_deny} · Button "Approve" (Destructive, on release) {apprentice.send_approve}
│  ├─ Region "Waiting for you" [only while pending] → the pending card's Article   #pending
│  ├─ Button "about" = «#23 POST /api/v1/cart · selection qty» {apprentice.about_menu}   #about
│  └─ TextInput "Prompt" [focused?, disabled?] value=set|unset ctx=apprentice_prompt
│       {apprentice.send, apprentice.stop, apprentice.new_task}                 #prompt
├─ TabPanel "inbox"      (§7 inbox and detail, ported "as is" by ST5)        #apprentice/inbox
├─ TabPanel "activity"                                                        #apprentice/activity
│  ├─ Button "Scope" = "all" | "this thread" {apprentice.activity_scope (agent=read)}
│  ├─ Table "Calls" count=n ctx=apprentice_inbox → Row [selected?] #call:<id>
│  │     Cell "Time" · Cell "By" = «task #2» · Cell "Tool" · Cell "Result" · Cell "What" = «detail»
│  └─ Region "Call" → Heading · DescriptionList "Arguments" (Term name / Definition «value») ·
│        Paragraph "Result" · List "Touched" → EntityRef(<ref>) «label» {graph.pivot, apprentice.view.context} ·
│        Link "Handed over" {apprentice.open} · Status "Cage" = "in scope · sent"
├─ TabPanel "context"                                                         #apprentice/context
│  ├─ List "Attached" count=n → EntityRef(<ref>) {graph.pivot, apprentice.detach} · Label "selection" = «qty»
│  ├─ Button "Scope" = "main" | "all threads" {apprentice.context_scope (agent=read)}
│  ├─ Tree "Touched" count=n ctx=map_tree → TreeItem = EntityRef(host:…) [expanded?, selected?]
│  │     value="×6 · 1 m" {graph.pivot, apprentice.attach_entity, apprentice.open_in_map}   #touched/entity:<ref>
│  │     └─ TreeItem EntityRef(endpoint:…) … (the Map tree builder's nodes, filtered)
│  └─ Region "Card" → the Map card subtree for the selected entity (map.md §21.1 ff.)
├─ TabPanel "cage" · TabPanel "memory"  (ported as is)
└─ TabPanel "run"  (the AT9 panel as nodes; ported with it)
Status "Apprentice chip" (shell status line, only while the lens is not shown)
   = "● T2 · 1 send waiting" {apprentice.toggle (agent=read)}
```

- **Keys.** Thread `thread:<id>` (`ThreadId`), handoffs `handoff:<id>`,
  calls `call:<id>` (the activity record's id; AP7.0 gives each record one),
  entities `entity:<ref>` (the `EntityRef`, so a host is the same node id
  here and in the Map); transcript items with no id of their own use
  `ordinal` under their thread (an exchange has no id today; the builder
  lint lists them).
- **Agent exposure.** `Read`: the view switches, the thread switch, the two
  scope chips, focus and scroll, `graph.pivot`, opening a detail. **`Never`,
  and pinned by a test over every scenario:** every card button (Import,
  Copy, Accept, Discard, Delete, Approve, Deny, Run, Allow always), send,
  stop, start, start Tier 2, halt, attach / detach (they change what the
  next question carries), memory revert / delete / accept, every run
  approval. The Apprentice can never answer its own request through the
  tree (§12 of `semantic-tree.md`: an approval is the user's key, and the
  tree is no way around it). The prompt's draft is not exported
  (`value=set|unset`, like a secret field): what the user is typing is not
  the model's until sent.
- **Target-controlled and model-controlled text.** Sent prompts are the
  user's own words (values, escaped, never labels); prose, note
  titles and bodies, recipe names, refusal operation names, task titles,
  argument values and the namer's titles are the model's; detail lines that
  quote a URL or a host are the target's; plugin operation names are the
  plugin's. All are values, escaped (`ui/escape.rs`), capped (§12 caps).
- **Layout.** Width levels per §17.2; a node hidden by layout (the detail
  column under 100) stays in the tree `HIDDEN`; the pinned pending card is
  never `HIDDEN` while pending (a test at 60×16 asserts it is drawn).
- **No new `HitTarget` kind**: the lens's rows and buttons are nodes drawn
  by role renderers (`ui/roles/` list, table, tree, toolbar, rule, field);
  the card is a custom widget declaring its semantics (as Recast's editor),
  reusing `apprentice::card_rows`.

### 17.11.1 Tree schema as built today (ST5)

§17.11 is the AP7 lens. The lens **as it is today** (inbox, thread,
activity, cage, memory; the detail with the window's card) was ported to
the tree in ST5 without a visual change, built by
`crates/hexe-tui/src/tools/apprentice/tree.rs`, pinned by
`tree__apprentice__{inbox,activity,cage}` and the captures
`tree__apprentice__lens-*.txt`:

```text
Lens(apprentice) "Apprentice" = "<view>" ctx=apprentice           #apprentice
├─ Region "Inbox" | "Thread" | "Activity" | "Cage" | "Memory" = "<trust line>" — "data leaves this box"? ctx=list   #list
│  ├─ TabList "Threads" → Tab "<label>" [selected?] {mouse.apprentice_thread} [thread view, two threads or more]   #threads/<i>
│  └─ List "Rows" | Document "Cage" ctx=apprentice_inbox count=N@first   #rows
│     ├─ inbox:    ListItem "<kind>" = «what» — "<state>[ · needs you]" [selected, focused?]   #handoff-<id>
│     ├─ thread:   ListItem «handoff row» [selected?]                  #handoff-<id>
│     ├─ activity: ListItem "<tool or event>" = «detail» — "<time> · <result>"   #<i>
│     ├─ memory:   ListItem «row» {its action (open a file, a version, View whole…)}   #<i>
│     ├─ cage:     (the Document's value is the tier's words)
│     └─ TextInput "Filter" [focused while typed] ctx=text_input [activity]   #filter
└─ Region "Handed over" ctx=apprentice_inbox [while the detail is on screen]   #detail
   └─ Article "<kind>" = «title» — "<state>" [busy while pending] {mouse.apprentice_card}   #card
      └─ Button "Deny" | "View request" | "Approve" | "Import" | … [selected = filled, disabled — why] {mouse.apprentice_button}   #deny | #approve | …
```

- **Chain** = the pane chain (pinned): the list `apprentice_inbox` →
  `list` → `apprentice` (`text_input` first while the filter is typed),
  the detail `apprentice_inbox` → `apprentice`.
- **Drawing.** Every pane, inbox row, thread row, thread tab and memory row
  is placed as its node with the press it always had; the card's rows are
  the window's shared component and the regions it pushes are adopted as
  the card's nodes (`HitMap::adopt_since`, additive).
- **Agents.** Nothing is offered: every action is `Never`, and no card
  button (`Press` of Approve, Run, Deny, Import, …), `send_approve` or
  `send_deny` passes `a11y::allow::agent_may_run`, so `ui_act` cannot
  approve a pending send or import a recipe; the confirm queue stays
  fail-closed (pinned by `no_card_button_is_agent_runnable`).

**Tutorial checklist (ST5 · Apprentice).** `none`: screens unchanged; the
`apprentice` first-visit tour anchors are unchanged regions.

### 17.12 Tutorial checklist (AP7)

- Main tutorial:  none (the Apprentice chapter stays reserved: it needs a model endpoint or an MCP client, `tour.md`).
- First visit:    the existing `apprentice` tour (`assets/tutorial/tours.toml`) is re-anchored, not extended: step (1) the tier, anchor `#apprentice/tier`; step (2) the cage, anchor the `cage` view tab; step (3) handoffs, anchor the `conversation` view tab · "What it hands over waits here and in the inbox; nothing is imported, applied or sent until you press a button"; step (4) memory, unchanged. One new Look step after (3): anchor the `context` view tab · "What the conversation looked at, drawn as the Map draws it." Look only; never opens a card, never asks for a send.
- Live tip:       the owed "leaving the lens denied the request" tip (QA-1938) becomes `apprentice-left-with-pending`: moment = a `lens_left` denial → "Leaving the Apprentice denied the request · `{apprentice.toggle}` comes back to it". The AP6 tip `apprentice-threads-memory` changes its words from "thread view" to "conversation view".
- Practice:       none (needs a model endpoint).
- Last card/help: none on the last card (no chapter teaches the Apprentice, QA-2305); help lists `apprentice.view.conversation`, `.view.context`, `.attach_entity` with their live keys.
- Data and test:  the tour anchors move to tree nodes (`#apprentice/tier`, view tabs); the headless tutorial test resolves them at 80×24 and 160×45; the tip's moment gets a headless test. Built in AP7.

### 17.13 Open points for the user — decided (user 2026-12-19: all five as recommended)

1. **Retire the window and the sheet?** The ask says "instead of the
   drawer"; the 2026-11-18 brief wanted "a small window I can summon over
   whatever I am looking at". *Recommendation:* retire them; the toggle
   opens the lens and goes back (§17.3), and the `about` capture keeps
   "ask about what I am looking at". Keeping both would mean two surfaces
   for one conversation, two focus models and two places a pending request
   can wait.
2. **Default view** `conversation` (recommended) or `inbox` (today's).
3. **Which `Origin` marks model text in the tree.** The enum has `Hexe`,
   `Plugin(id)`, `Target`. *Recommendation:* add `Origin::Agent(name)` in
   ST4's vocabulary (exported `untrusted: true` like `Target`), so a reader
   can tell "the model said" from "the target said"; until then, `Target`.
4. **`context` scope default**: the shown thread (recommended) or all
   threads.
5. **Leaving denies** stays for the lens (recommended, fail-closed); the
   alternative (requests wait behind the chip after leaving) would let a
   request outlive the surface that showed it.

### 17.14 AP7.0 (engine, before the UI)

The only engine change AP7 needs, so the context and activity views are
derived from the existing event model and not a new store: each activity
record (and each handoff `Did` line, and each persisted thread tool line)
carries **`id`** (monotonic per project) and **`refs`**: the entity refs the
call named or returned, as the stable `node_ref` strings of
`entity-graph.md` §3 (`host:`, `endpoint:`, `param:`, `request:`,
`finding:`, `point:` …), at most 16 per call, set by HEXE from the typed
arguments and the typed result (never parsed from prose). Persisted with
the line; an older line without them reads as `refs: []`. No raw bytes, no
new file, no new notice: the existing coalesced `EngineNotice::Apprentice`
carries the snapshot.

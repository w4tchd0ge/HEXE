# HEXE Apprentice rework: build brief

This builds on the lens-shell brief I gave you earlier ("HEXE shell v2 (lens shell): build brief", Phase U). Everything in it still holds: read it again first. This brief adds the Apprentice as its own phase, AP. If your copy of the shell brief has a §13 or items U10 to U12 about the Apprentice, this brief replaces them.

From the shell brief this relies on: frameless panes, overlays that keep a `border_focus` frame on `surface`, the list → peek → open ladder, the context line with its view switcher, the rail from 150 cells, the status line as the one place for keys, the Space menu, and semantic tokens only.

## What I want

1. A small window I can summon over whatever I am looking at.
2. A tab of its own for the Apprentice.
3. This flow: I type `cook a recipe for url encoding the payload twice and then base32 encoding it`, and the Apprentice shows a recipe I can copy as its share string or import with one button.

## What exists today (checked on main at 1486448; do not re-derive)

- **HEXE is only the MCP server** (`crates/hexe-core/src/apprentice/`: `protocol.rs`, `tools.rs`, `notes.rs`, `tier.rs`, `cage.rs`). The model and the conversation live in an external client (`docs/wiki/sub/apprentice.md`, `docs/hexe-spec.md` §11). There is no prompt path inside HEXE.
- **The UI is a right-hand drawer** (`crates/hexe-tui/src/apprentice/`: `mod.rs`, `render.rs`, `actions.rs`, `tests.rs`; snapshots at 44×24). It shows the tier, the connection, the activity log, agent notes with accept / discard / delete, and at Tier 2 the pending sends with approve / deny.
- **`ApprenticeSnapshot`** (`crates/hexe-tui/src/engine/apprentice.rs`) carries `running`, `tier`, `addr`, `clients`, `activity`, `notes`, `quarantined`, `pending`. Nothing else. `Activity` is a tag plus a line of text.
- **Commands and keys:** `ApprenticeCmd::{Toggle, Start, StartTier2, Halt, Accept, Discard, Delete, ApproveSend, DenySend, Zoom, SelectNote, ApprovePending, DenyPending}`. `apprentice.toggle` is `ctrl+shift+a` / `alt+shift+a`, `apprentice.halt` is `shift+f9`, `apprentice.zoom` is `z`, notes are `a` / `enter`, `d`, `x`, sends are `y`, `n`.
- **`cook_recipe`** (`tools.rs`) takes `{ name?, steps[] }`, builds the recipe inside HEXE and returns `RecipeShare { name, steps, share }`. The tool list is `list_tools(tier)`.
- **No screen can import or apply a recipe.** `recipe::share::decode_recipe` is used only in tests. Cauldron N3 to N5 are not built. The library code exists: `hexe_core::recipe::library` (`scan`, `load`, `import`, `save`, `export`, `slug`, `next_free_file_name`), blocking, atomic, 0600, in `recipes/` next to `config.toml`. A scanner check can name a recipe there (`DirRecipeResolver` reads `recipes/<name>.toml`).
- **There is no base32 operation.** `hexe_core::ops` has `base64-encode`, `hex-encode`, `url-encode`, `html-encode`, `unicode-escape` and their decoders, plus gzip and deflate decoding, hashes, case, JSON and find-replace. A `base32-encode` step is refused today.

So my example needs three things that do not exist: a prompt path, an import surface, and a base32 operation.

## Decisions

Decided:
- The drawer goes. The Apprentice gets a window and a lens.
- Everything the Apprentice produces reaches me as a typed card that HEXE builds. Nothing imports, applies or sends without my key.
- The four non-negotiables of spec §11 are hard constraints: local first, isolation, the scope cage in code, retrieval and not ingestion.

Open. These defaults apply unless I say otherwise in this session:
1. **Driver.** The prompt line needs a built-in driver for a local model (AP5, AP6). Write the design note in AP5 and show it to me before any driver code.
2. **Persistence.** Handoffs persist with the agent-notes layer of the project: attributed, diffable, deletable.
3. **Keys.** The existing Apprentice chords stay. Choose the new ones per `docs/ux/keybindings.md` and tell me.
4. **Order.** AP3 needs the lens shell's context line and rail (U2, U5). If they are not built yet, do AP0, AP1, AP2 and AP4 first.

## The design

### 1. Two surfaces, one ladder

The window is the peek of the Apprentice lens, available from any view. The lens is what it opens into.

### 2. The window

- `apprentice.toggle` opens it over the current view and gives it focus. `Esc` hides it. The conversation and its cards stay. `apprentice.zoom` opens the lens.
- From 100 cells: a framed overlay in the bottom-right corner, 68 cells wide and up to 20 rows, on `surface` with a `border_focus` frame (mock A). It covers the corner a view uses least.
- Under 100 cells: a sheet above the status line with a `━` top edge, up to half the rows (mock B).
- Panes underneath draw unfocused and are not dimmed. I am still reading them.
- Top to bottom:
  1. the title edge: ` Apprentice `, then the tier chip and `local` or the endpoint;
  2. the `about` line;
  3. the latest exchange: my prompt after an accent `>`, muted tool lines such as `cook_recipe · ok`, then the cards;
  4. the prompt line with its caret.
- Keys are in the status line, as everywhere else. `Tab` moves into the card's buttons.
- The `about` line names what the question refers to: the request, the node, the selection. These are references that the model reads through the bounded tools. A selection is attached only when I have one, and it is capped.
- While it is hidden, a status-line chip shows the state and the number of handoffs that need me. Clicking it opens the window.

### 3. Handoff cards

A card is built by HEXE from a tool result. It is never rendered from model text.

- **Recipe** (from `cook_recipe`):
  - the name, and the steps numbered in order;
  - a sample and its result, computed by the real engine;
  - the share string, shortened, with its length;
  - `[ Import ]` (default), `[ Copy ]`, `[ Open in Transmuter ]`.
- **Import** asks once and names the file (`recipes/<name>.toml` in the library next to `config.toml`). It writes through `recipe::library` on the blocking pool. On a name collision it offers the next free name. Then a toast names the file and the handoff reads `imported`.
- **Copy** puts the whole share string on the clipboard through the existing clipboard path and its toasts.
- **Open in Transmuter** loads the steps as a Transmuter chain when every step is a codec Transmuter has. Otherwise it is disabled with the reason.
- **Note** (from `add_note`): the text, what it is about, its state. Actions are today's accept, discard, delete.
- **Send** and **Check** (Tier 2): method and URL, or check and point; the cage verdict; the difference from the source request. `[ Deny ]` is the default and Approve acts on release. The confirm queue stays fail-closed.
- **Refusal:** when a tool call fails, the card says what was refused and why in HEXE's words, with what exists instead: `No operation named base32-encode · HEXE has base64-encode, hex-encode, url-encode, html-encode, unicode-escape`. No silent retry.

### 4. The prompt line

Three states:
- **Enabled** when a built-in model is configured (AP6).
- **Disabled** with only an external MCP client: `prompts come from your MCP client · 1 connected`. Cards still arrive.
- **Off:** `Apprentice is off`, naming the live key of `apprentice.start`.

While an answer is running: the spinner from the glyph vocabulary with a label, tool lines appearing as they happen, and a key that stops the answer. `apprentice.halt` stays the panic key for the whole Apprentice.

### 5. The lens

- Views on the context line: `inbox` (default), `thread`, `activity`, `cage`.
- **`inbox`** lists every handoff, newest first, with what still needs me on top: new recipes, quarantined notes, pending sends. Columns: Kind, What, State, Age. Unread rows carry a dot (mock C).
- **The detail** keeps three things for each handoff: Asked (the prompt and its `about` line), Did (the tool calls), Handed over (the card).
- **`thread`** is the transcript. **`activity`** is today's tool-call log. **`cage`** shows the scope the Apprentice is held to and what was dropped.
- Width levels as every lens: rail │ inbox │ detail from 150 cells, inbox │ detail from 100, and under 100 the inbox alone with the peek and `Enter`.
- In the rail the Apprentice sits in the bottom block above Proxy: its name, the count of handoffs that need me, a state dot, the tier and `local`.
- The lens header keeps `your pentest data never leaves this box`.

### 6. Trust rules the look must carry

- The tier is always visible: window title, rail, status line. `info` at Tier 1, `warn` at Tier 2.
- `apprentice.halt` is in the hints whenever the Apprentice runs.
- A model endpoint that is not on loopback is refused unless config allows it, and then the title says so in `warn`.
- Model output is untrusted input, like traffic. Bound it, never panic on it, never let it choose a file path or a key press.
- Content from the target reaches the model through tool results, so assume the model can be steered. That is why tiers, the cage and the confirms are code. Do not weaken any of them to make the flow smoother.

### 7. Tokens

No new colour.

| Element | Token / style |
|---|---|
| window | `surface` ground, frame and ` Apprentice ` title in `border_focus` / bold accent, as every overlay |
| tier chip | `info` bold at Tier 1, `warn` bold at Tier 2; `local` in `text_muted` |
| `about` | label `text_disabled`; references in `text`, with method and names in their syntax roles |
| prompt | `>` in `accent` (as the palette prompt), text in `text`, caret as in text inputs |
| tool lines | name in `text_muted`, `ok` in `ok`, a failure in `danger` |
| card | labels `text_muted`, name bold, sample and result in the `string` role, share string `text_disabled` |
| buttons | default `button(false, true)`; others plain; destructive ones act on release |
| inbox | unread dot `•` in `warn`, kind bold, state in `text` when it needs me and `text_muted` otherwise |
| rail block | active row as any lens; state dot in the tier's colour |

Every state keeps a non-colour cue. Check with `[ui] color = "none"` and in 16 colours.

## Mocks

Exact cell grids, one glyph per cell. Colour is in the token table. The recipe is illustrative.

### Mock A: the window over a wide view, 160×45

The view underneath is only backdrop (here an opened Recast item); the window draws over whatever is active. The window has focus, so the request rule underneath is thin. `[ Import ]` is the default button.

```
 ◆ temporary     │ #11 POST /api/v1/cart to http://127.0.0.1:9000                                                                attempts 1 201  2 400   3 201
                 │─ Request · 276 B ─────────────────────────────────── brief  raw  hex ─│─ Response · 201 Created · 194 B · 2 ms ───────────────  raw  render ─
  Traffic     23 │ 1  POST /api/v1/cart HTTP/1.1                                         │ 1  HTTP/1.1 201 Created
  Held         0 │ 2  Host: 127.0.0.1:9000                                               │ 2  Server: BaseHTTP/0.6 Python/3.13.18
  Map          1 │ 3  User-Agent: Mozilla/5.0 (X11; Linux x86_64) Firefox/131.0          │ 3  Date: Wed, 18 Nov 2026 13:52:07 GMT
  Findings     0 │ 4  Accept: */*                                                        │ 4  Content-Type: application/json
  Signals      0 │ 5  Proxy-Connection: Keep-Alive                                       │ 5  Content-Length: 25
  Jobs         0 │ 6  Cookie: sid=c0ffee1234                                             │ 6  Server: shopd/2.4
                 │ 7  Content-Type: application/json                                     │ 7
                 │ 8▎ Content-Length: 46                                                 │ 8  {"ok": true, "items": -3}
  Bench          │ 9                                                                     │
▸ /api/v1/cart 3 │10▎ {"sku":"A-1001","qty":-3,"coupon":"WELCOME10"}                     │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │ ┏ Apprentice ━━━━━━━━━━━━━━━━━━━━━━━━━━━ Tier 1 read-only · local ━┓
                 │                                                                       │ ┃ about  #23 POST /api/v1/cart · selection qty                     ┃
                 │                                                                       │ ┃                                                                  ┃
                 │                                                                       │ ┃ > cook a recipe for url encoding the payload twice and then      ┃
                 │                                                                       │ ┃   base32 encoding it                                             ┃
                 │                                                                       │ ┃                                                                  ┃
                 │                                                                       │ ┃ cook_recipe · ok                                                 ┃
                 │                                                                       │ ┃ Recipe  url2-base32                                      3 steps ┃
                 │                                                                       │ ┃   1  url-encode                                                  ┃
                 │                                                                       │ ┃   2  url-encode                                                  ┃
                 │                                                                       │ ┃   3  base32-encode                                               ┃
                 │                                                                       │ ┃   sample   <script>                                              ┃
                 │                                                                       │ ┃   becomes  EUZDKM2DONRXE2LQOQSTENJTIU======                      ┃
                 │                                                                       │ ┃   hexe:transmutation:v1:H4sIAAAAAAAC/8tMUbBVUCotyjHS…  114 chars ┃
                 │                                                                       │ ┃                                                                  ┃
                 │                                                                       │ ┃   [ Import ]   [ Copy ]   [ Open in Transmuter ]                 ┃
  Proxy          │                                                                       │ ┃                                                                  ┃
  ● 127.0.0.1    │                                                                       │ ┃ >                                                                ┃
    :8080        │                                                                       │ ┃                                                                  ┃
  Intercept off  │                                                                       │ ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
 Apprentice › Recast, attempt 3 of 3                                                                      Enter send · Tab card · z open · S-F9 halt · Esc hide
```

### Mock B: the window as a sheet, 80×24

```
 Traffic  all · 127.0.0.1:9000   / filter…   2xx 3xx 4xx 5xx  static scope   20
    # Method Path                                  Status  Size      Type  Time
    1 GET    /                                        200   481 ▌    html  2 ms
    2 GET    /static/app.js                           200  3784 ████ js    1 ms
    3 GET    /static/site.css                         200  3770 ████ css   0 ms
    4 POST   /login                                   302   217 ▎    -     0 ms
    5 GET    /account                                 200   441 ▌    html  0 ms
    6 GET    /search?q=hexe&sort=name&page=1          200  2844 ███  html  0 ms
    7 GET    /api/v1/users/42                         200   266 ▎    json  0 ms
    8 GET    /api/v1/users/1                          403   219 ▎    json  0 ms
    9 GET    /api/v1/users/9001                       404   196 ▎    json  0 ms
   10 GET    /api/v1/orders                           200  2299 ██▍  json  0 ms
━ Apprentice ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ Tier 1 read-only · local ━
 about  #11 POST /api/v1/cart
 > cook a recipe for url encoding the payload twice and then base32 encoding it
 cook_recipe · ok
 Recipe  url2-base32                                                    3 steps
   1 url-encode   2 url-encode   3 base32-encode
   sample  <script>  becomes  EUZDKM2DONRXE2LQOQSTENJTIU======
   hexe:transmutation:v1:H4sIAAAAAAAC/8tMUbBVUCotyjHS…                114 chars
   [ Import ]   [ Copy ]   [ Open in Transmuter ]

 >
 Apprentice │ Intercept off           Enter send · Tab card · z open · Esc hide
```

### Mock C: the lens, 160×45

The first inbox row is selected. Rows 1 and 2 carry the unread dot.

```
 ◆ temporary     │ inbox  thread  activity  cage  memory                  2 new │ Recipe url2-base32                                              new · 1 m ago
                 │    Kind    What                           State         Age  │─ Asked ───────────────────────────────────────────────────────────────────────
  Traffic     23 │▸ • Recipe  url2-base32 · 3 steps          new           1 m  │  > cook a recipe for url encoding the payload twice and then base32 encoding
  Held         0 │  • Note    qty accepts negative numbers   quarantined   4 m  │    it
  Map          1 │    Note    stack: nginx 1.24, Python app  accepted     12 m  │  about  #23 POST /api/v1/cart · selection qty
  Findings     0 │    Recipe  html-entity-all · 1 step       imported      1 h  │─ Did 1 ───────────────────────────────────────────────────────────────────────
  Signals      0 │                                                              │  cook_recipe · ok   13:58:02 · 3 steps in, 1 recipe out
  Jobs         0 │                                                              │─ Handed over ─────────────────────────────────────────────────────────────────
                 │                                                              │  Recipe  url2-base32                                                 3 steps
                 │                                                              │    1  url-encode
  Bench          │                                                              │    2  url-encode
  /api/v1/cart 3 │                                                              │    3  base32-encode
                 │                                                              │    sample   <script>
                 │                                                              │    becomes  EUZDKM2DONRXE2LQOQSTENJTIU======
                 │                                                              │    hexe:transmutation:v1:H4sIAAAAAAAC/8tMUbBVUCotyjHS…             114 chars
                 │                                                              │
                 │                                                              │    [ Import ]   [ Copy ]   [ Open in Transmuter ]
                 │                                                              │
                 │                                                              │  The Apprentice cannot import or apply a recipe. Import writes
                 │                                                              │  recipes/url2-base32.toml into your recipe library.
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
▸ Apprentice   2 │                                                              │
  ● T1 · local   │                                                              │
                 │                                                              │
                 │                                                              │
  Proxy          │                                                              │
  ● 127.0.0.1    │                                                              │
    :8080        │                                                              │
  Intercept off  │                                                              │
 Apprentice › Tier 1 read-only · local                                                      Enter open · i import · y copy · d discard · S-F9 halt · Space menu
```

## Phase AP

Add this phase to `PROJECT_CHECKLIST.md` and work it item by item with the definition of done in `CLAUDE.md`.

- **AP0 Spec.** The ux-engineer writes `docs/ux/apprentice.md`: window, sheet, cards, lens, every state with its copy, keys, mouse, sizes. Update `docs/ux/menu-layout.md` §6 and append the decision to `CLAUDE.md`. Settle Open 2 and 3 and say so. No code.
- **AP1 Handoffs.** A typed handoff in the engine: kind (recipe, note, send, check, refusal), what was asked when known, the tool calls, the payload (for a recipe: name, steps, share), a state, a time. `cook_recipe` and a failed tool call record one. `ApprenticeSnapshot` carries them, bounded. Persist per Open 2. This works with today's MCP server and any client.
- **AP2 Window and cards.** `Overlay::Apprentice` becomes the window and the sheet. Cards with Import, Copy, Open in Transmuter, the note actions and the Tier 2 send card. The prompt line in its disabled and off states. The status chip. The drawer and its snapshots go.
- **AP3 The lens.** `inbox`, `thread`, `activity`, `cage`, the rail block. Needs U2 and U5.
- **AP4 base32.** `base32-encode` and `base32-decode` (RFC 4648 §6) as Transmuter transforms with `hexe_core::ops` adapters, since ops add no second codec. Encode emits padding. Decode accepts either case and optional padding. Vectors that must pass: `f` → `MY======`, `fo` → `MZXQ====`, `foo` → `MZXW6===`, `foob` → `MZXW6YQ=`, `fooba` → `MZXW6YTB`, `foobar` → `MZXW6YTBOI======`, and the empty input → empty. Add the round-trip property test the other codecs have.
- **AP5 Driver design note.** `docs/design/apprentice-driver.md`, then stop and show it to me. It must answer:
  - **The endpoint:** an OpenAI-compatible chat API with tool calls and streaming, set by `[apprentice] endpoint` and `model`. Loopback hosts only by default. How a remote one is allowed, and how loud that is.
  - **The loop:** system prompt, the `about` references, tool schemas from `list_tools(tier)`, every tool call through the same `ApprenticeTools` facade as MCP (same activity log, cage, confirm queue and `ToolSource::Apprentice` attribution), and caps on rounds, time and output.
  - **Dependencies:** the existing `net::Client` and `serde_json` should be enough. Justify anything else.
  - **Failure:** unknown tool, malformed tool-call JSON, a dropped stream, a model that never stops. Each ends as a refusal card or a clean stop.
  - **Secrets:** an API key, if a local server wants one, goes through the credential store, never `config.toml`.
  - **Tests:** a local mock endpoint for a tool round trip, streaming, malformed output, stop, and refusal of a remote endpoint.
- **AP6 Driver and prompt line.** Only after I approve AP5.

Acceptance, checked in the real app by keyboard and by mouse:
1. An external MCP client calls `cook_recipe`. A recipe card appears in the window and in the inbox. Import writes the file after one confirm, the file loads through `Recipe::from_toml`, and the handoff reads `imported`.
2. A `cook_recipe` with an unknown operation produces a refusal card that names the operation and lists what exists.
3. After AP4 my example recipe (`url-encode`, `url-encode`, `base32-encode`) turns `<script>` into `EUZDKM2DONRXE2LQOQSTENJTIU======`, in the card's sample and in Transmuter.
4. At Tier 2 a state-changing request appears as a send card with Deny as the default. Closing the window, halting, or quitting denies it.
5. At 80×24 the window is the sheet. `Esc` hides it and reopening shows the same exchange. Nothing breaks at 60×16.
6. With `color = "none"` the tier, the default button and the unread rows are still told apart.
7. After AP6: I type the example prompt in the window and get the card of point 3, with no network connection beyond the configured endpoint.

## Rules of engagement

- `CLAUDE.md` governs: the architecture rules, the conventions, the agents and the definition of done, commits with the item id (`feat(apprentice): … [AP2]`).
- The MCP server keeps working for external clients through every item. The built-in driver is a second client of the same facade, not a replacement.
- Tier 1 touches the target zero times. Keep `tools::exposes_no_target_tool()` true.
- Everything slow is off the UI thread: the library write, the clipboard, the model call. Progress arrives as `EngineNotice::Apprentice`.
- Hostile input: malformed MCP input already cannot crash HEXE. Hold model output and share strings to the same bar, with caps before allocation.
- If something here conflicts with what you find in the code, or an open point blocks you, ask me. Do not guess.

## Start

1. Reread the shell brief, then `docs/hexe-spec.md` §11, `docs/wiki/sub/apprentice.md`, `docs/ux/menu-layout.md` §6 and the code named above.
2. Add Phase AP to the checklist and show me the item list.
3. Do AP0 and show me the spec. Then AP1, AP2 and AP4.

If your copy of the shell brief does not say that Recast keeps request left │ response right, or has no §12 about the Map, it is an older version: tell me and I will give you the newer one.

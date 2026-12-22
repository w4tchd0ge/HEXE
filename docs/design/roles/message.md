# Roles, group A: one HTTP message viewer role

Design note for `[roles-message]` (sweep items R1.2, R2.1, R4.1, R7.1, R2.4, R6.3, R4.4).
Status: **design, no product code yet**. Paths are under `crates/hexe-tui/src/`; line numbers are
from main @ 93e9761dd.

## 1. Inventory (checked against the code)

Every view below already keeps its bytes in an `editor::Editor` (so rule 2 holds everywhere). What
differs is the node, the actions on it, and a hand-written copy of "cut to 256 KiB, draw, place,
set the caret, note the layout, route keys and mouse".

| View | Node today | State and cut | Draw | Keys and mouse | Menu (= Space "Act") |
|---|---|---|---|---|---|
| Traffic › proxy / all, opened exchange | `RequestView{ro}` / `ResponseView`, ctx `editor`, child `TabList "View"` (`tools/traffic_view.rs:491`) | `Loaded` editors, `VIEW_LIMIT` (`tools/proxy/mod.rs:123`); `MsgView` brief/raw/hex (`tools/peek.rs:148`), `DecodedPane`, `RenderPane` | `message::draw` (`traffic_view.rs:1484`) | `editor_action` + own `Click`/`Drag` arms (`proxy/mod.rs:1336,1388,1996`; `logger/mod.rs:1135,1184,1731`) | `menu::editor_entries` (`proxy/mod.rs:2200`, `logger/mod.rs:2160`) |
| Traffic peek | `Document`, not focusable (`traffic_view.rs:515`) | `tools/peek.rs` | `peek.rs` | none (the list keeps focus) | the row's |
| Held | `RequestView{editable}` / `ResponseView` by direction, WS frames too (`tools/proxy/intercept_render.rs:263`) | `intercept.rs:290` | `message::draw` (`intercept_render.rs:623`) | `intercept.rs:1472,1499,1526` | `editor_entries` (`proxy/mod.rs:2251`) |
| Recast | `RequestView{editable}` + `View` tabs + insertion marks; `ResponseView` + `View` tabs raw/decoded/render (`tools/recast/tree.rs:792,857`) | `TabUi` | `message::draw` (`recast/render.rs:529,695,928`) | `tools/recast.rs` | `editor_entries` (`recast.rs:1925`) |
| Ritual template / results | `RequestView{editable}` (`tools/ritual/tree.rs:515`); results `RequestView{ro}` / `ResponseView`, **no** `View` tabs (`:548`) | tab editors | own `ed.render` (`ritual/render.rs:388`) | `route_editor`, drag by geometry (`ritual/mod.rs:2933,3187,3192`) | `editor_entries` (`ritual/mod.rs:3620,3636`) |
| Map, opened exchange | `RequestView{ro}` / `ResponseView`, no tabs (`tools/target/nodes.rs:292`) | card `loaded` editors | own `ed.render` (`target/card_render.rs:1332`) | `exchange_dispatch` (`target/card_ops.rs:613`); **no `Drag` arm in `tools/target`** | the card's |
| Map, request preview | `Document "Request preview"`, focusable, ctx `map_card` (`nodes.rs:317`) | the same card editors, shown through the peek | `draw_preview` (`card_render.rs:981`) | brief/raw only, hex and decoded toast (`card_ops.rs:598`); no caret, no selection | the card's |
| Oracle interaction | `Document "Message"`, ctx `editor`; `TabList "Part"` (`tools/oracle/tree.rs:443-486`) | `Loaded{main,response}`, own `VIEW_CAP` (`oracle/mod.rs:88,1541`), `RenderPane` | own `ed.render` + status (`oracle/render.rs:1314-1353`) | `detail_action` (`oracle/mod.rs:994`); clicks only reach rows (`:649`), **no `Drag`** | the payload menu; Send to Recast only (`:1714`) |
| Canary hit | `Document "Hit detail"`, ctx `editor` (`tools/canary/tree.rs:416`) | one `Editor`, own `VIEW_CAP` (`canary/mod.rs:89,248,309`) | own (`canary/render.rs:813`) | **the editor never gets an action**: no caret, selection, copy or drag (`canary/mod.rs:569,1299`) | hand list (`canary/mod.rs:1216`) |
| Findings evidence | `Document`, `READ_ONLY`, `TabList "Side"` (`tools/findings/tree.rs:906-937`) | `viewer.editor` shared with the editable text fields (`findings/mod.rs:3465`) | own (`findings/render.rs:1331`) | `viewer_action`, `Drag` (`findings/mod.rs:2497,2675`) | hand list incl. `findings.show_in_traffic` (`:3175`) |
| Scanner issue | `Document "Exchange"`, ctx `editor`, `TabList "Stops"` (`tools/scanner/tree.rs:481`) | `EvidenceView` (`tools/evidence.rs`, 548 lines, own `VIEW_CAP`) | own (`scanner/render.rs:2070`) | `evidence.handle`, `Drag` (`scanner/mod.rs:2541-2559`) | hand list (`scanner/mod.rs:2339`) |
| Traffic › sockets | `Document`, ctx `editor` under `websocket_message` (`tools/proxy/websockets/view.rs:225`) | `viewer()` text or hex (`proxy/websockets.rs:228`) | `message::draw` (`view.rs:541`) | `editor_action`, `Drag`, `websockets.hex` (`websockets.rs:672,765,863`) | own |

Corrections to the sweep:
- **R1.2:** Traffic's opened exchange has the `View` tabs too, and it, not Recast, is the richest
  implementation (request `brief raw hex`; response `raw decoded hex render`, each chip its own
  pane). The Map's *opened exchange* is already `RequestView`/`ResponseView`; only its preview is a
  `Document`. Sockets and Held already draw through `message::draw`.
- **R7.1:** confirmed for Oracle, Canary and the Map (both Map viewers). Canary is worse than
  reported: its viewer takes no keys at all.
- **R4.1:** the cause is one line: viewer nodes carry context `editor`, where `space` types
  (`shell/space_tests.rs` `space_rule`: `C::Editor => Types`), also when the editor is read-only.
- **R6.3:** three ids mean "this one exchange" (`canary.hit.show_in_traffic`,
  `findings.show_in_traffic`, `scry.show_in_traffic`); `scanner.open_traffic` and
  `map.show_in_traffic` open a *set* of requests as a Traffic filter. Those are two purposes.
- **R2.1:** `menu::editor_entries` (send-to, the `verbs` registry, Scry, clipboard, copy-as, view
  toggles) is already the shared list; five viewers just don't call it.

## 2. Target design

`RequestView` / `ResponseView` is one role with three parts, all in `ui/roles/message/` (today's
`message.rs` becomes `message/mod.rs`). A tool supplies bytes and where they came from; nothing else.

**State: `message::Pane`** (`message/pane.rs`), one per shown message, owned by the tool:
- the `Editor` (read-only or editable) over the raw bytes, cut once by the role
  (`message::VIEW_CAP` = 256 KiB replaces the four constants; `Pane::cut()` is the full length for
  the "Showing first 256 KiB of …" caveat);
- the shown view: `MsgView` (`Brief | Raw | Hex`, moved from `tools/peek.rs`), the decoded switch
  (`DecodedPane`, moved in; decode stays on the engine's blocking pool) and, when the tool attaches
  one, the `RenderPane`;
- marks (evidence bytes as `Overlay`s, revealed once the layout is known: `EvidenceView`'s logic).

**Data: `message::Exchange`**: `{ history: Option<HistoryId>, target: Option<Target>, request:
Option<HttpMessage>, positions }`. It is what the exchange verbs act on; an absent field disables
its verbs with a reason. The stored record is what is sent, never the viewer's cut or decoded bytes.

**Tree: `message::spec(&Pane, &Exchange, Cx, &mut resolve) -> NodeSpec`** (`message/spec.rs`):
```text
RequestView{editable?} | ResponseView "Request|Response" [focusable, focused?, read-only?]  ctx=editor
   value=«POST /login HTTP/1.1 · 312 B» (Origin::Target, the existing `summary`)
   {recast.send_to, ritual.send_to, transmuter.send_to, scry.send_to, act.copy_as,
    {exchange.show_in_traffic}, leader.open}            all agent=never
   TabList "View"
      Tab "brief"   {view.brief}   read      (request)
      Tab "raw"     {view.raw}     read
      Tab "decoded" {view.decoded} read      (response)
      Tab "hex"     {view.hex}     read
      Tab "render"  {render.show}  never     (response, when a RenderPane is attached)
   + the tool's own children and actions (insertion marks, Cast, Forward, rewrite note …)
```
New id: `{exchange.show_in_traffic}` ("Show in Traffic"), no default chord. Everything else exists.
Send-to resolves to `AppRequest::SendToRecast/SendToRitual` (a preloaded tab, rule 9).

**Dispatcher: `message::handle(&mut Pane, &Exchange, &Action, &mut ToolCx) -> Handled`**
(`message/input.rs`): the view switch (`Action::View`, `ResponseDecoded`, `Render`), caret,
selection and copy (the editor), `Click` / `DoubleClick` / `TripleClick` / `Drag` / `DragEnd` on
its own rect, the wheel, the send-to verbs and show-in-Traffic; `point_at` and `set_layout` for
the host's `on_layout`. A tool calls it for the focused (or pointed-at) pane before its own arms.

**Renderer: `message::draw(node, rect, paint, frame, hits, theme)`** (`message/mod.rs`): the editor,
the brief view or the render page from the paint payload; places `Part::Body`; sets the terminal
caret when `FOCUSED`; notes the layout; draws the status and the cut caveat in the pane's border
(`border::editor_status`). Pure (rule 4). `message::rule_tabs` draws the `View` switch in the
pane's rule through `ui/roles/rule.rs`, as Recast and Traffic do.

**Menu: `message::menu(&Pane, &Exchange, own: Vec<Entry>) -> Menu`**: the tool's own rows, then
`menu::editor_entries` plus Show in Traffic, anchored at the caret. The Space menu's Act group
reads the pane's context menu (`shell/app_quick.rs:605`), so it follows without a second list.

## 3. What moves and what is deleted

| Tool | Moves into the role | Deleted |
|---|---|---|
| Oracle | `Loaded{main,response}` → two `Pane`s; render pane attached | `viewer` closure + `VIEW_CAP`, the editor half of `render_detail` (~40 lines), `detail_action`'s copy and editor arms |
| Canary | `detail: Editor` → `Pane` | own cut + `VIEW_CAP`, `draw_detail`'s body, the viewer half of `context_menu`, `send_hit` |
| Findings | exchange evidence → `Pane` (text fields keep `viewer.editor`) | `evidence_editor`, the evidence arms of `viewer_action` and `Drag`, the hand menu at `:3175`, `send_evidence` |
| Scanner | `EvidenceView` → `Pane` + `Exchange` | **`tools/evidence.rs` whole** except `payload_span` (moves to `scanner/`), `Drag`/`Click` arms, `focused_editor` body |
| Map | card `loaded` editors → `Pane`s for the preview and the opened exchange | `preview_view`, `preview_scroll`, `draw_preview`'s peek call, `exchange_dispatch`'s editor half |
| sockets | `viewer()` → `Pane` (views `text | hex`) | `viewer()`, `editor_action`, the `Drag` arm, `point_at_editor` |
| Ritual results | `request` / `response` editors → `Pane`s | the Results branch of `route_editor`/`editor_at`, its menu arm, the editor part of `render.rs:388` |
| Traffic, Recast, Held | their node building → `message::spec`; `MsgView`, `DecodedPane` handling → `Pane` | `switch_items`, `view_tabs`, the per-tool `set_req_view`/`set_resp_view`/`sync_decoded` twins in Proxy and Logger |

Estimate: about 900–1,200 per-tool lines out, about 600 in for the role and its tests.

## 4. Differences that stay, and why

- **Editable variants** (Recast request, Ritual template, Held): the same `Pane` with a writable
  editor. Insertion points, `§` positions, Cast, Forward/Drop, `Fix Content-Length` and Recast's
  auto Content-Length stay the tool's own actions, appended to the node. `brief` switches an
  editable pane to read-only for as long as it shows, as today.
- **Traffic's peek** stays a `Document`: it is never focused (the list keeps navigating), so it has
  no caret or selection by design. The Map's preview *is* a focus stop, which is why it ports.
- **Not HTTP, so not this role's node:** Oracle's DNS/SMTP interactions, Canary's browser sighting,
  Findings' notes, attachments, job runs and text fields, Scanner's Ran/Seen/Reason cards, Scry's
  diff, Transmuter's panels. Oracle's non-HTTP text still uses a `Pane` (text/hex, selection,
  copy), under a `Document` node with no exchange verbs, so one pane does not change behaviour
  between two rows.
- **WebSocket frames** take the role by direction (to server = `RequestView`, to client =
  `ResponseView`), the mapping Held already uses; views `text | hex` only, no send-to.
- **`render`** is attached where it exists today (Traffic, Recast, Oracle). The other views get
  brief/raw/decoded/hex now; attaching render to them is one line plus the engine-notice
  forwarding, listed as a follow-up so this lane does not grow five lifecycle wirings.
- `scanner.open_traffic` and `map.show_in_traffic` stay: they open a set, not one exchange.

## 5. Key changes a user would notice (the user decides; none is decided here)

1. **Space in a read-only viewer.** The role offers `leader.open` on the node, so the palette and
   `alt+;` reach it as today. Bare `space` needs a default: a context of its own for read-only
   message views (`{leader.open}` on `space`, the editor's other keys inherited) is my proposal.
   Until decided, bare `space` keeps doing nothing there.
2. **Show in Traffic is one id.** `canary.hit.show_in_traffic` and `findings.show_in_traffic`
   (both unbound by default) would be read as legacy aliases of `{exchange.show_in_traffic}`.
   OK to rename, and should it get a chord? (`scry.show_in_traffic` is group D's.)
3. **Sockets hex.** `view.hex` / `view.raw` now work there; `websockets.hex` (`b`, `alt+t`,
   `ctrl+shift+t`) keeps working. Retire it into `view.hex`?
4. **Canary hit detail** gets a caret: arrows, PageUp/Down, Ctrl+C, drag and the wheel act on the
   message (today the pane ignores them).
5. **Map preview:** `view.hex` / `view.decoded` switch the view instead of the toast
   "The peek shows brief or raw · Enter for hex"; it gets a caret and selection.
6. **The pane rule gains the `View` switch** in Oracle, Canary, Findings evidence, Scanner issue,
   Map and Ritual results (it gives way first when narrow). Cell snapshots change there.
7. **Menus and Space › Act:** those viewers list the shared rows after their own. New rows per
   view, e.g. Send to Ritual / Transmuter / Scry and Copy as… in Oracle (its code says "Recast
   only" today: deliberate?).
8. **Intercept.** Held has `Fix Content-Length` and the forward-time update setting
   (`app_intercept_length.rs`). I would not give it insertion points (Send to Ritual covers it).
   Whether its request should show Recast's auto Content-Length toggle on the node is open.

## 6. Port order and tests

One view per commit, `refactor(ui): <view> message via RequestView/ResponseView role [roles-message]`:

0. The role: `Pane`, `Exchange`, `spec`, `handle`, `draw`, `menu` + unit tests. No view changes.
1. Oracle. 2. Canary hit. 3. Findings evidence. 4. Scanner issue (`tools/evidence.rs` goes).
5. Map preview and opened exchange. 6. Sockets. 7. Ritual results.
8. Traffic and Held, then Recast, onto `message::spec` (tree-only: their drawing already goes
   through the role; a tree diff must show ids and actions unchanged).

Per commit:
- **Tree snapshot** of the ported view (`tree__signals__oracle-interaction`,
  `tree__findings__detail-evidence`, `tree__jobs__scans-issues`, `tree__map__surface`,
  `tree__traffic__sockets`, `tree__ritual__results`; new: a Canary hit and a Map exchange) and
  its capture; each changed snapshot named in the report with the reason.
- **Behaviour tests per action, written once against the role** (view switch each way, copy with
  and without a selection, drag-select, triple-click, send-to opens a tab and sends nothing,
  show-in-Traffic, the 256 KiB cut and its caveat, a mark past the cut, non-UTF-8 bytes), plus
  one test per view that the node resolves each action and the drag reaches the pane.
- **A vocabulary test:** every `RequestView`/`ResponseView` node in every tree capture offers the
  same action ids, apart from an allow-list with a reason (the editable extras, sockets).
- **Rule 10:** a test that no send-to, show-in-Traffic or render action passes `agent_may_run`.
- **Budget:** `tools/recast/tree_tests.rs` `budget_build_and_draw` before step 0 and after step 8;
  no regression against 0.38 ms at 200×60.
- `docs/ux/message-views.md` gets the role's tree schema (replacing §1.4's sketch); tutorial
  checklist: none (no new surface). Existing tests stay green; none ignored or deleted.

## 7. As built (phase 2)

Ported, one commit each: Oracle, Canary hit, Findings evidence, Scanner issue, the Map's opened
exchange, sockets, Ritual results. Differences from the plan above:

- **Scanner:** `tools/evidence.rs` stays as the exchange *loader* (the record read, the stale-reply
  and queued-send rules and their regression tests are not viewer code); its viewer half (editor,
  cut, reveal, render, scroll) is gone and it holds a `Pane`.
- **Map:** the opened exchange and the request preview. The preview keeps its glance (`brief`:
  Traffic's peek component with both messages summarised, as `map.md` §7.5 has it); `raw`, `hex`
  and `decoded` on its one switch show the same two `Pane`s the opened exchange uses, drawn by the
  role in the peek's rule and parts, so they take the caret, a selection, copy and the exchange
  verbs, and the tree holds `RequestView` / `ResponseView` under `preview` (finishing round; §5.5
  done). The panes are shared with the opened exchange, so a view chosen in one shows in the
  other, and it is kept from one previewed request to the next.
- **Sockets:** the pane is the role's and `view.raw` / `view.hex` work, but no switch is drawn:
  the filter bar's `hex` chip is the same setting.
- **Row-level send handlers stay** in Canary (`send_hit`), Findings (`send_evidence`) and Scanner
  (`send_to`): they also serve list rows and queue a send until the record or blob is read.
- **Step 8 not done** (Traffic, Held, Recast onto `message::spec`): their view state (`MsgView`,
  `DecodedPane`, the per-pane switch flags, the render view) would have to become a `Pane` first,
  which is a state migration, not a tree diff. **Follow-up:** `PROJECT_CHECKLIST.md`, Follow-ups,
  "roles-message step 8" (about 1–1.5 days): move that state into `Pane` tool by tool (Traffic's
  opened exchange, Held, Recast), build their nodes with `message::spec`, then empty the
  vocabulary test's `NOT_PORTED` list. Recast's `budget_build_and_draw` is the guard.
- **Render view** is not attached to the newly ported viewers.
- Findings evidence now puts the caret on the first highlight (as Scanner and Canary do).

### Finishing round (after the review)

- **Ritual results** draw through `message::draw_pane` / `draw_status` (the brief view and the
  role's caveat now show there); Ritual's `editor_pane` is the template editor's only.
- **Canary** uses `Pane::set_layout`; its private reveal flag is gone. `set_layout` also puts the
  caret back on its mark when the pane's area changes (what Canary did itself), for every host.
- **Verbs:** bytes that are no HTTP message (`Kind::Bytes`: a WebSocket frame, a DNS or SMTP
  interaction) offer no send-to and no save on the node. `save.request` / `save.response` is one
  role verb (the pane's side, whole; the other parts are the menu's Save to file rows) and
  `Exchange::save_source` is every ported tool's `Tool::save_source`. A node with a Traffic row
  carries the request as its `entity`, so the dispatcher adds `graph.pivot_open`.
  `message::tests::verbs_are_handled` runs every verb a ported tool's node offers against that
  tool; one test per tool calls it and a role test fails when a ported tool's tests do not.
- **Scry** takes the shared `view.hex` / `view.raw` (`scry.view_cycle` still toggles).
- `cut()` shares the stored buffer (`raw().slice(..)`); Scanner does not swallow a
  `MessageView` with no record loaded.

# Core workflows (Phase 3 audit, UX)

Owner: ux-engineer. Status: **proposal, 2026-11-14**. Read-only audit of
`main`. Companion to `menu-layout.md` (where things live) and `keybindings.md`
(which chords). Every step shows the **keyboard path / mouse path** and a
status tag:

- **[LIVE]** works on `main` today.
- **[PARTIAL]** substrate exists; UI or wiring missing.
- **[MISSING]** needs new machinery. The cite is the `docs/audit/feature-inventory.md`
  section/row (abbrev. **FI**) or `docs/audit/reference/<x>.md`, plus the code
  location that fights the intended UX where one does.

Chords are the proposed ones; `(k)` = needs the kitty keyboard protocol and
has an Alt/F-key fallback listed in `keybindings.md`.

---

## 1. Capture in the proxy, then pivot to a request

Goal: traffic flows in, the user lands on one interesting request and gets
every sensible next action from it in one keypress.

> **M9b update (2026-11-14): BUILT.** Steps 5–8 are live. The pivots lead the
> context menu's first section on a history row (`ToolView::graph_node` +
> `menu::pivot_entries`, queried off-thread via `EngineHandle::graph().pivots`),
> `.` = `graph.pivot_open`; selecting a pivot navigates/filters/sends
> (`AppState::run_pivot`), and a `Same host`/`FocusNode` pivot opens Target ›
> Graph centred on the node (`View::Graph`). Reverse enrichment shows in the
> Graph view's focused request. Deferred (M9c): the Scan-section rows (scanner
> engine), orchestration-from-node, and a param/cookie token under the caret as
> a node source (QA-1240..1246).

| # | Step | Keyboard / mouse | Status |
|---|---|---|---|
| 1 | Start hexe; Proxy shows an empty state that teaches: `No traffic yet - point your browser at 127.0.0.1:8080 · ctrl+t toggles intercept` | tab bar `Proxy` / `ctrl+.` | **[LIVE]** (`shell.md` empty-state rules) |
| 2 | Browse; rows stream into HTTP history (one `entries` table, `source=proxy`) | wheel, `j`/`k`, `/` filter | **[LIVE]** (FI section 2-4: one store implemented) |
| 3 | Narrow: filter `host:shop.example status:200 method:POST`; sort `s`; highlight `h`; comment `c` | `/`, `s`, `h`, `c` / click header, right-click | **[LIVE]** (`[history]` keymap) |
| 4 | Optionally intercept: `ctrl+t`, edit, `ctrl+f` forward / `ctrl+d` drop | | **[LIVE]** |
| 5 | Stand on the row; press **`.`** (Pivot) | `.` / right-click, `Shift+F10`, `Alt+M` | **[LIVE]** (M9b): pivots lead the context menu's first section (`menu::pivot_entries`), with per-node `Count` chips |
| 6 | Popup rows: **Send** (Recast, Ritual, Comparer, Transmuter), **Scan** (Quick scan, Insertion mode), **Related** (same host / param / session), **Evidence** (finding, canary hit, Oracle payload), **Enrich**, **Orchestrate** | click row, `enter`, digit | Send rows **[LIVE]** (`recast.send_to` `ctrl+r`, `ritual.send_to` `ctrl+i`, `transmuter.send_to`, `comparer.send_to`). Scan rows **[MISSING]** (scanner engine). Related/Evidence/Enrich **[MISSING]**. Orchestrate **[PARTIAL]** for hosts/services only |
| 7 | Choose **Open in Recast** (`ctrl+r`): a Recast tab opens preloaded; nothing is sent | `ctrl+r` / row | **[LIVE]** (rule 9) |
| 8 | Jump along an edge: Related > `Finding #3` opens Findings; `Same host (14)` opens Target > Graph centred on the host | `enter` / click | **[LIVE]** (M9b): `FocusNode`/`FocusService` → `View::Graph`; `FilterHistory` → Logger; `OpenFinding` → Findings tab (exact-row select is M9c, QA-1240) |

What the user sees on the status bar at step 5: `POST /api/login · ⏎ open · . pivot · ctrl+r Recast · ctrl+i Ritual · F9 points`
(quick actions for the current selection, per the status-bar brief).

Code-shape issues for this flow:

- **No edge substrate.** `entries` has no `parent_id` / `origin_ref` /
  `session_id` (`crates/hexe-core/src/history/schema.rs:26-58`), so "Related:
  same session" and "resend of #198" cannot be computed; "same host/param"
  can (index scan). Show only derivable rows; do not render greyed placeholders
  for edges that do not exist.
- **Finding -> request is free text** in another DB
  (`findings/model.rs:228-235`, `Origin.reference`). The Evidence row for a
  request needs the reverse lookup (findings that cite this row) which has no
  index.
- **The popup generator is service-only** (`actions/registry.rs:286`,
  `actions_for(service, host, env)`), so the same popup cannot yet be built
  for a request node.
- Hover over plain request text is not a hit region (`hit.rs:119`), so "stand
  on a param" is only possible through insertion mode (flow 2) or a
  selection.

Review checklist: obvious (empty state, status hints) yes; mouse parity via
row menu yes; discoverable via palette `Pivot: Open node actions`; consistent
(`.` is also the pivot key in every list); 80x24: popup is a centred list, rows
scroll.

---

## 2. Hover, insertion mode, quick scan

Goal: from a request, reveal attack points, pick one, fire a scoped
check, read the result.

| # | Step | Keyboard / mouse | Status |
|---|---|---|---|
| 1 | Focus a request pane (history row selected, Recast editor, Logger message) | `tab`, click | **[LIVE]** |
| 2 | **Reveal points**: press `F9` (`Alt+G` fallback); or hold **Ctrl** and move the pointer over the request; or click the `Points` chip. The status bar shows `INSERTION` and points get `[ ]` brackets | `F9` / Ctrl+hover / chip | **[MISSING]** hover/reveal UI (FI section 5 "Ctrl-reveal"). Point discovery itself is **[LIVE]** (`insertion/discover.rs:69,75`). Overlay drawing is **[PARTIAL]**: `OverlayKind::Insertion` exists for Ritual (`editor/mod.rs:148-175`); needs a `Candidate` kind and per-point hit regions (`hit.rs:119`) |
| 3 | Points shown are context-aware: query/body params, cookies, path segments, JSON values, multipart bodies | | **[PARTIAL]**: only these 8 flat kinds, **values only** (`insertion/mod.rs:40-57`). **Not discoverable yet**: param/header/cookie **names**, JSON **keys**, `header:Host`, custom-vs-standard headers, XML (FI "Context taxonomy" rows). The Host and framing headers are in `SKIPPED_HEADERS` (`discover.rs:15`) |
| 4 | Move: `tab`/`shift+tab`, arrows, or hover. The legend row names the point: `header.value:custom X-Forwarded-For` | | **[MISSING]** (label is a shim today: `QueryParamValue` -> `param.value`) |
| 5 | Open the dropdown: `enter`/`space`/click | | **[MISSING]** |
| 6 | Dropdown **Quick scan for** lists checks whose contexts intersect the hot point's (a join, not magic) and an optional `+ recipe` | digit / click | **[MISSING]**: no checks registry, `plugin/scanner.rs:33` is metadata only; engine "not built" (`plugin/scanner.rs:5`); recipes exist but in the divergent JSON format (FI section 7). Until then rows render **disabled with a reason** (`scanner not built`) |
| 7 | Mark more points (`m`, `a` for the whole class); `s` scans, `shift+s` scans all points (confirm) | | **[MISSING]** |
| 8 | Scope + confirm: out-of-scope target shows the standard confirm (Cancel default); in-scope runs after a one-line summary `Path traversal x 40 payloads at param.value id · 2 control requests` | `y` / `enter` | **[PARTIAL]** scope primitives **[LIVE]** (`scope/mod.rs:289`); the flow around a scan **[MISSING]** |
| 9 | Calibration runs first (original value + 1-2 benign controls); progress in the Scanner tab and status chip `Scan 4/12` | | **[MISSING]** (FI "Mandatory calibration") |
| 10 | Result: matcher verdict (confidence, evidence, form matched) as an Issue; `inconclusive` when a required capture is missing | `ctrl+shift+s` (k) / `alt+shift+s` Go to Scanner; chip | **[MISSING]** verdict model; spec and the reviewed design disagree on its shape (6 matchers vs 3 detectors, FI section 5 DIVERGENT table). **Resolve before building the Evidence pane.** |
| 11 | Act on the issue: `findings.create_from` (`ctrl+shift+b`), Send to Recast/Ritual | | Findings/Recast/Ritual rows **[LIVE]** |
| 12 | Leave: `esc` or `F9` | | **[MISSING]** |

Fallback value of the live path today: steps 1-3 can be approximated by
selecting a value and `Ctrl+I`, which sends the request to Ritual with that
selection as a position (**[LIVE]**, `insertion::from_selection`,
`classify_selection` `insertion/mod.rs:179,205`). The new UI should keep this
working inside insertion mode (`ctrl+i` with kitty; `alt+i` on legacy
terminals, because legacy `Ctrl+I` is `Tab`, `keybindings.md` C4).

Code-shape issues for this flow (ranked):

1. **Flat `InsertionKind`** (`crates/hexe-core/src/insertion/mod.rs:40`) vs the
   hierarchical `a.b.c` taxonomy the dropdown join, `rewrite` addressing and
   `header.value:custom` all rely on. A label shim covers 8 kinds only;
   everything else needs discovery to change (foundation F3,
   `dependencies.md`).
2. **No byte-level hover**: `HitTarget::hoverable()` excludes panes
   (`hit.rs:119`), and `Overlay` carries no point id and is re-sorted by
   span (`editor/mod.rs:168-175,514`).
3. **No bare-Ctrl event**: `REPORT_ALL_KEYS_AS_ESCAPE_CODES` is off
   (`terminal.rs:118-124`) so "press Ctrl" is delivered only as a modifier on a
   mouse event; keyboard must have its own key (`F9`).
4. **Pluggable detectors absent** (`discover_with` is a fixed function,
   `discover.rs:75`; plugin boundary reserves checks/detectors but not point
   detectors).
5. **Checks registry and scanner engine absent**, so the dropdown's main job
   (the join) has nothing to join against.

Review checklist: obvious (mode chip, legend row, hint line); mouse parity
(chip, hover, click, Shift+click mark) and keyboard parity complete without
the Ctrl gesture; terminals that eat Ctrl+click (xterm) still have `F9`;
80x24: legend moves to status bar, dropdown scrolls.

---

## 3. Bind tabs, then a Recast race

Goal: bind several request tabs into an ordered group, choose a send mode,
fire them (sequentially or as a single-packet race), read the timing.

| # | Step | Keyboard / mouse | Status |
|---|---|---|---|
| 1 | Open requests in Recast tabs (`ctrl+r` from history; `ctrl+n` new; `ctrl+w` close; `f2` rename) | | **[LIVE]** (`recast/tab.rs:288 RecastTab`) |
| 2 | **Bind**: tab menu `Bind to group`, or the bind icon on the tab label; bound tabs get an order number `①②③` and a shared group underline | menu / click icon | **[MISSING]** (FI section 8 "Bind multiple request tabs": no group model; `grep bind` finds nothing; no `recast.bind*` action) |
| 3 | Order the group: drag a tab, or tab menu `Move earlier/later` (not `alt+left/right`: those are Recast history, `keymap.default.toml:173-174`) | drag / menu | **[MISSING]** |
| 4 | Pass data between tabs: in tab 1's response select a value, `Capture as {{csrf}}`; in tab 2 a request point `Use {{csrf}}` | selection menu rows | **[MISSING]** (FI "Capture ... {{name}}", "rewrite.point"; closest code: Ritual grep-extract, `ritual/grep.rs`, display-only) |
| 5 | Pick the **send mode** chip: `single`, `sequence (1 conn)`, `sequence (N conns)`, `parallel (single packet)` | click chip / palette | **[MISSING]** (FI "Four send modes"; `SendPlan` absent) |
| 6 | For race: set `parallel = 30`, `sync = single_packet` in the group options; confirm summary `Race: 30 parallel to shop.example:443` (Cancel default) | `shift+f5` cast group | **[MISSING]** (no sync barrier anywhere, FI "single-packet race ... entirely absent") |
| 7 | Cast: `ctrl+space`/`f5` still casts the **current tab only**; `shift+f5` casts the group in its mode | | single cast **[LIVE]** (`recast/engine.rs:302`), group cast **[MISSING]** |
| 8 | Results: per-tab response view plus a **Group results** strip (order, status, length, time delta, which connection) with `ctrl+shift+,/.` stepping responses | | **[MISSING]** |
| 9 | Everything lands in the one store with `source=recast` and (target) `origin_ref=<group/tab>` so Logger and Canary see it | | rows **[LIVE]** (`source=recast`); `origin_ref`/`parent_id` **[MISSING]** (`history/schema.rs:26-58`) |

Code-shape issues:

- **Decision 2 is unbuilt**: the "one shared step/send primitive" does not
  exist; Recast and Ritual each drive `net::Client` directly
  (`crates/hexe-core/src/net/client.rs:253,337`; `recast/engine.rs:302`,
  `ritual/runner.rs`). The bind UI is blocked on foundation F2 (send plan), and
  building the UI first would bake in Recast-only semantics that the scanner's
  sequence checks then cannot share.
- **Per-tab send API**: `RecastEngine::send(set, tab)` takes one tab;
  `RecastTab` has no group id (`recast/tab.rs:288`). The UI state for a bound
  group should live in the **engine model**, not only in the tab strip, or
  persistence (`recast.json`) will not round-trip.
- Ritual's `concurrency`/`Delay` are not the spec's `parallel`+`sync`
  (`ritual/runner.rs:94,77`); do not expose them as race controls.
- Keymap: `ctrl+shift+space` is unavailable for group cast (it collapses to
  `ctrl+space` = single Cast, a banned collapse), hence `shift+f5`
  (`keybindings.md` C15).

Review checklist: obvious (bound badge, mode chip names what Cast will do);
mouse parity (menu, drag, icon, chips); discoverable (palette, tab menu);
80x24: mode chip collapses to the glyph, group strip below the response.

---

## 4. Create a Canary, inspect reflections across surfaces

Goal: mint a token, paste it into requests anywhere, see every place it came
back and in which encoded form, without re-sending anything.

| # | Step | Keyboard / mouse | Status |
|---|---|---|---|
| 1 | Go to Canary: `ctrl+shift+m` (k) / `alt+shift+m`, tab bar, or the `Canary` status chip. Empty state: `No canaries yet - n creates one, then paste it into any request` | | **[MISSING]** (FI section 10: no module, no `cnry_` token, no tab; `ToolId::ALL` is `[ToolId; 14]`, `tools/mod.rs:110`) |
| 2 | `n` New: label `admin-id-probe`; token `cnry_7fQ2xZ` is generated, copied, and **armed** | `n` / `+ New` | **[MISSING]** |
| 3 | Choose forms: default preset (raw, url, url-all, double-url, base64, hex, html-entity, unicode-escape); add a chain `base64 -> url_encode` | `a` / chip `+chain` | **[MISSING]**; the transforms **[LIVE]** (`hexe_core::transmuter` `Transform`), recipes **[LIVE]** in JSON (`recipe/`), chains-as-match-forms wiring **[MISSING]** |
| 4 | Insert it where you test: in any editable request, `Insert Canary...` from the context menu, the insertion dropdown (`c` on a point), or the palette | menu / `c` in insertion mode | **[MISSING]**; compare `oast.insert_payload` (`ctrl+shift+y`) which is **[LIVE]** for Oracle. **UX gap: no default chord** (`keybindings.md` section 3.1 note); fires the "armed token" |
| 5 | Send/browse normally (proxy, Recast, Ritual, scanner, later Apprentice); every row is matched **at insert time** by one automaton over all active canary variants | | **[MISSING]**: no insert-time matcher; hook exists at `HistoryStore::insert` (`history/store.rs:202`), no `aho-corasick` dependency (`reference/canary.md` sections 3, 8) |
| 6 | The status chip `Canary 3 new` rises; open the tab | click chip | **[MISSING]** |
| 7 | **Hits table**: `# source direction location form -> where it came back`, e.g. `#204 proxy  req Cookie raw -> resp body base64` | `j/k`, `t` cycle source | **[MISSING]** |
| 8 | Toggle forms live: `1`-`9` or click chips, the hit table re-filters instantly | | **[MISSING]** |
| 9 | Add a new form mid-engagement (`a` -> `hex`): a **retroactive sweep** runs over existing blobs with a progress chip, then the form is promoted to indexed | | **[MISSING]** (two-tier matching, FI section 10) |
| 10 | `enter` on a hit: request and response with the matched span highlighted in the form that matched; `ctrl+shift+,/.` flips request/response | | highlight overlay **[PARTIAL]** (`OverlayKind::Match`, `editor/mod.rs:148`); the rest **[MISSING]** |
| 11 | Pivot (`.`) from a hit: Open in history / Recast, Create finding, Open in Graph | | pivot **[MISSING]**; findings **[LIVE]** |
| 12 | Optional: the same token as an Oracle payload (`Insert Canary + Oracle`) | | **[MISSING]** (FI section 9 "Canary token doubling as Oracle payload") |

Code-shape issues:

1. **No insert-time matcher and no listener API on the store.**
   `HistoryStore::insert` (`history/store.rs:202`) is the single choke point
   every producer passes, which is the right place, but it returns summaries
   and has no subscriber. Matching must be done without slowing the proxy path
   (rule 5): run it on the store writer thread against the already-in-memory
   blobs.
2. **Hits cannot ride `EngineNotice` as a stream.** The fanout coalesces to
   `Resync` under backpressure (`engine/notice.rs:150`, `engine/fanout.rs`),
   so a per-hit event would be dropped silently. The UI counter must be a
   re-queried `count since last seen`.
3. **No stored hit record.** The spec's evidence/hit-record format is still
   `[open]` (`hexe-spec.md` section 12; FI "Matcher evidence"). The Canary
   table schema should be agreed with Findings and Apprentice first; a
   single-pair vs parallel response-set shape affects the table columns.
4. **Blobs are inline, not content-addressed** (`history/schema.rs:64-68`), so
   the retroactive sweep reads every duplicate; fine at 100k rows, noticeable
   at millions. Surface that in the sweep progress chip rather than hiding it.
5. Source vocabulary mismatch: store `ToolSource` has `ritual`/`extension`/
   `tool:*` and no `apprentice` (`history/mod.rs:85-98`); the Hits `source`
   filter must use the **store's** values, not the spec's four.

Review checklist: obvious (empty state, `n`); mouse parity (chips, buttons,
rows); discoverable (palette `Canary: ...`, menu rows, help); consistent (list
keys as `[history]`, `ctrl+shift+,/.` main-sequence); 80x24: list above hits,
forms as one chip row.

---

## 5. Drive the Apprentice, scope-caged

Goal: let a local LLM read the engagement, propose actions, and (only when
the user allows) send in-scope requests, while the cage is visibly enforced by
code.

| # | Step | Keyboard / mouse | Status |
|---|---|---|---|
| 1 | Configure: Settings > Apprentice: local model endpoint (loopback by default), tier (`1 read-only` / `2 can send`). A non-loopback endpoint shows the `warn` banner `traffic leaves this machine` | | **[MISSING]** (FI section 11: zero MCP/LLM code) |
| 2 | Define scope (as today): Target > Scope include/exclude | `a`/`e` in Scope | **[LIVE]** (`scope/mod.rs`) |
| 3 | Open the drawer: `ctrl+shift+a` (k) / `alt+shift+a`, or the status chip. Empty state: `Apprentice is off - set a local model in Settings > Apprentice` | | **[MISSING]** |
| 4 | Ask: `i` focuses the prompt; `enter` sends. **Tier 1**: agent calls `query_history`, `get_entity`, `list_insertion_points`, `cook_recipe`, `add_note`; **touches the target zero times**. The conversation shows retrieved row counts, not bodies | | **[MISSING]**; backing operations exist un-exposed (`history/query.rs`, `insertion::discover`, `recipe/`; `reference/apprentice.md` section 2). `get_entity` has no unified node (FI section 4) |
| 5 | The agent's notes appear in a separate **Agent notes** layer (never mixed with operator notes); recipes come back as `hexe:transmutation:v1:...` strings for the user to import | `enter` inspect | **[MISSING]** (no agent-notes layer; share format absent, FI section 7) |
| 6 | **Tier 2**: the agent proposes `send_request`; it lands in **Proposals** with `in scope` / `out of scope` computed in code. Out-of-scope proposals are shown struck through, `blocked: out of scope`, and are never executable | | **[MISSING]** as a cage; the scope primitive is **[LIVE]** (`scope/mod.rs:289,380`; Recast refuses out-of-scope, `recast/template.rs:844`) |
| 7 | Approve: `y` on the proposal opens the confirm dialog with the exact request (Cancel default); `ctrl+r` instead opens it in Recast to edit first | `y` / `[Approve]` / `ctrl+r` | **[MISSING]** |
| 8 | The request goes out on the **agent path** (separate listener/port 8081, `source=apprentice`), is stored, and appears in Proxy/Logger with the agent chip colour and in Canary hits | | **[MISSING]**: one proxy listener, no `apprentice` source, `port` column is the target port (`history/schema.rs:39`, `history/mod.rs:85-98`) |
| 9 | Watch the **Cage** strip: allowlist + `blocked N` counter; click a blocked entry to see why | | **[MISSING]** |
| 10 | Halt at any moment: `shift+f9` (`f21`), the Halt button, or the status chip. It stops the agent loop, cancels in-flight agent requests, drops the proposal queue to `quarantined`, and never asks | | **[MISSING]** |
| 11 | Review quarantine: agent-created items (notes, recipes, proposed findings) stay marked until the user accepts or deletes them | `y` / `n` | **[MISSING]** |

Code-shape issues (top blocker for the Apprentice, and the biggest of this
document):

1. **`EngineHandle` is not a `Command` channel.** The TUI calls methods that
   return a `RequestId` and answer later as an `EngineNotice` on **one**
   bounded, coalescing channel (`crates/hexe-tui/src/engine/mod.rs:463-476`,
   `engine/notice.rs:150`). CLAUDE.md rule 1's `Command` enum does not exist
   (`dependencies.md` divergence D). The spec says "the MCP tools ARE the graph
   actions" and "the agent presses the same keys"; but keys are `Action`s,
   TUI-side. An MCP server needs a **request/response, multi-client engine
   surface** it can own (own reply channels, own cancellation, per-call
   scope). Without it, the MCP server must either reach through the TUI's
   `EngineHandle` (a second consumer fighting the single notice stream) or
   duplicate engine calls. Fix: introduce the engine-level command API
   (what rule 1 promised) and make both the TUI and MCP layers thin callers.
2. **The cage cannot be the operator proxy's scope mode.** Out-of-scope CONNECT
   is a blind tunnel today, not a drop (`proxy/session.rs:817`); the agent
   needs a `send_request` path that **refuses** before any socket opens, and a
   `source`/port tag on the row. Build a second entry (not a prompt rule).
3. **The Halt key must not travel the notice channel.** It sets an atomic on
   the cage that the agent loop and in-flight sends poll; a coalesced or
   backlogged `EngineNotice` queue must never delay it.
4. **No `Context::Apprentice`; the drawer must not inherit the active tool's
   chain** (otherwise `ctrl+enter`, `f5`, `ctrl+f` act from the prompt;
   `keybindings.md` C11, C12).
5. **Privilege widening is never a keystroke**: `apprentice.tier` has no
   default chord, lives in Settings (J5 writer, `docs/ux/settings.md`), and a
   change takes effect only for new sessions.

Review checklist: obvious (tier + cage + Halt always visible); mouse parity
(Approve/Reject/Halt buttons); discoverable (status chip, palette
`Apprentice: ...`); nothing hidden: every agent action is listed in
Proposals or the conversation; 80x24: drawer is a full-screen overlay with the
same panes stacked.

---

## 6. Dependency view: what each workflow waits on

| Foundation (`dependencies.md`) | Flow 1 | Flow 2 | Flow 3 | Flow 4 | Flow 5 |
|---|---|---|---|---|---|
| F1 store v2 (`parent_id`, `origin_ref`, `session_id`, `apprentice` source) | related/lineage rows | `origin_ref` on scan rows | origin of casts | hits per source | agent audit trail |
| F2 send-plan primitive | | sequence checks | **blocks the whole flow** | | `send_request` |
| F3 hierarchical taxonomy + pluggable detectors | | **blocks the dropdown join** | `rewrite.point` | | `list_insertion_points` |
| F4 matcher evidence / hit-record format `[open]` | | Evidence pane | group results | hit table | proposals |
| Scanner engine (H1) | scan rows | **blocks steps 6-11** | | scanner source | `run_check` |
| Canary matcher (insert hook + automaton) | | | | **blocks the flow** | |
| Engine command API (rule 1) | | | | | **blocks the flow** |

What can ship **without waiting**, in an order that earns trust (each slice is
usable alone):

1. Pivot popup on hosts/services/requests with derived rows only (flow 1),
   `.` and the menu section; reuses `menu.rs`.
2. Insertion-mode reveal over the **existing 8 kinds** with the label shim and
   disabled scan rows (flow 2 steps 1-5), including `Send to Ritual` and
   `Insert Oracle payload` rows. It is useful on day one because it makes
   `Ctrl+I` discoverable.
3. Canary tab with insert-time matching of the default forms (flow 4), since it
   needs only the store hook and `aho-corasick`.
4. Scanner tab passive results, then active checks.
5. Recast bind UI **after** F2; do not ship a Recast-only binding model.
6. Apprentice Tier 1 (read-only) after the engine command API; Tier 2 last.

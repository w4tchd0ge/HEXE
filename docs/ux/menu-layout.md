# Menu & layout model (Phase 3 audit, UX)

Owner: ux-engineer. Status: **proposal, 2026-11-14**. Read-only audit of `main`;
no application code changed. Inputs: `docs/hexe-spec.md`,
`docs/audit/feature-inventory.md`, `docs/audit/reference/*.md`, existing UX
docs (`shell.md`, `interaction.md`, `editor.md`, `keymap-no-alt.md`). The
shared rules in those files stay in force; this file only adds surfaces and
records where today's code fights them.

> **Update 2026-11-18 (U0, lens shell).** For `[ui] shell = "lens"`, §1 (the
> top-level tab set) and §2 (the tab/body skeleton) are **superseded by
> `docs/ux/shell.md` Part 1**: there is no tab bar; the 15 `ToolId`s are
> reached through lenses (rail, context line), the bench and the Space menu
> (`shell.md` L13). Everything else here (attachment points, pivot, drawer,
> mouse-parity matrix) still applies. The classic shell keeps §1–§2 as written.

Legend: **LIVE** = built today. **NEW** = needs new code. **PARTIAL** =
substrate exists, UI/wiring missing. Cites are `path:line` on `main`.

---

## 1. Proposed top-level tab set

Today: 14 tools, `ToolId::ALL` (`crates/hexe-tui/src/tools/mod.rs:110`):
Dashboard, Proxy, Recast, Ritual, Target, Scanner, Transmuter, Scry, Logger,
Findings, Tools (Jobs), Oracle, Extensions, Settings. The tab strip already
scrolls with clickable `‹ ›` markers when it overflows (`ui/tab_bar.rs:1-8`;
all tools fit only from ~117 columns), so adding one tab costs nothing at
80x24 beyond one more scroll step.

Proposed (15 tabs, **one** new tab; everything else attaches to existing ones):

| # | Tab | Status | Role in the spec |
|---|---|---|---|
| 1 | Dashboard | LIVE | tasks, event log, **Apprentice/scan/canary badges** (NEW rows) |
| 2 | Proxy | LIVE | capture, intercept, WebSockets; the "hover a request" home |
| 3 | Recast | LIVE (single cast) | spec §8; **bound tabs + send modes NEW** |
| 4 | Ritual | LIVE | attack tool; shares insertion points with Scanner |
| 5 | Target | LIVE | Site map / Services / Scope / Credentials + **Graph view NEW** |
| 6 | Scanner | **placeholder** (`tools/scanner.rs:1-60`, two empty panes) | scan tasks + issues; spec §5-6 |
| 7 | Transmuter | LIVE | spec "Transmutations" (live payload workbench, Cauldron recipes) |
| 8 | Scry | LIVE | diffs |
| 9 | Logger | LIVE | all-source view of the one store |
| 10 | Findings | LIVE | |
| 11 | Tools | LIVE | external FOSS tool jobs |
| 12 | Oracle | LIVE (client only) | OAST; interactsh backend |
| 13 | **Canary** | LIVE (M7) | cross-surface token reflection (spec §10) |
| 14 | Extensions | LIVE | |
| 15 | Settings | LIVE | |

Placement rationale: Canary sits next to Oracle. Both answer "where did my
token go" (Oracle out-of-band, Canary in-band) and share the "armed token"
habit (copy/insert a token, then watch). `tab.select.N` is unbound by default
(`keymap.default.toml:70-81`) so renumbering breaks no default; users who bound
`tab.select.N` themselves see the shift (mention in release notes).

Not tabs, by design:

- **Apprentice** is a **window** summoned from anywhere (built in AP2; the
  right-hand drawer is gone; a lens of its own follows in AP3, section
  6.2). It is an operator that assists *whatever tab you are on*. The title shows
  the running **trust tier**: `apprentice.start` brings it up at **Tier 1**
  (read-only, the default), `apprentice.start_tier2` at **Tier 2** (scope-caged
  send — a deliberate, separate opt-in that exposes `send_request`/`run_check`).
  At Tier 2 a **Pending sends** section lists each state-changing request held
  for operator confirmation with **Approve** (`apprentice.send_approve`, `y`) /
  **Deny** (`apprentice.send_deny`, `n`) controls; every agent send is caged in
  code (dropped if out of scope before it leaves the box) and recorded as
  `source = apprentice`, `listener_port = 8081` — never mixed with operator rows.
- **Graph / pivot** is a **view** of Target plus a **popup** reachable from any
  node (section 7). The spec says the graph is "a view, not a system"
  (`hexe-spec.md` section 2); the UI follows: no Graph tab.
- **Render** is the Raw | Render response toggle (`render.toggle`), not a tab.
  **Cauldron** (`docs/ux/cauldron.md`, proposed) is not in `ToolId::ALL`; if
  built it should be a Transmuter sub-view, not a 16th tab.
- The lexicon says "Transmutations"; the tab is titled **Transmuter** today
  (witch-theme rename, CLAUDE.md). Keep it; "transmutation" names the unit
  (a transform), "Transmuter" the tool. Not a UX defect.

Optional (not required): group the strip with thin separators
(`Capture | Act | Know | Craft | System`) once 15 tabs scroll at 120 columns.
Order within groups is the table order above.

---

## 2. Screen skeleton (unchanged chrome, new slots)

```
 Dashboard  Proxy  Recast  Ritual  Target  Scanner  Transmuter ...  Canary   <- tab bar (scrolls)
+- pane A --------------------+- pane B -----------------------+- Apprentice (drawer, NEW) -+
|                             |                                |  agent log / proposals     |
+-----------------------------+--------------------------------+----------------------------+
 mode/context | quick actions for the selection | intercept * | scope | Apprentice o | Canary 3
```

Existing rules hold (`shell.md`): rounded panes, accent/thick focus border,
exactly one focused pane, 1-cell gutters, hit regions recorded at render
(rule 4). Additions:

- **Status bar** gains three right-aligned chips, each clickable, each hidden
  when the feature is off: `Apprentice ● running` / `○ idle` (click = open
  drawer; the running state is always visible, even with the drawer closed),
  `Canary 3 new` (click = Go to Canary, filtered to new hits), `Scan 4/12`
  (click = Go to Scanner). Chip priority when width is short: intercept state,
  Apprentice, scope, Scan, Canary (drop from the right).
- **Mode chip** (left): `INSERTION` appears whenever insertion mode is active
  (section 4). Same slot the Intercept/History view uses today, so the user
  always knows which "mode" owns bare keys.
- **Apprentice sizing** (AP0; the drawer was 36 to 40%): the window is 68 wide x up to
  20 rows from 100 columns, a sheet of up to half the rows below; `Esc` hides. Below the existing minimum size the "terminal too
  small" state wins; nothing new draws.

---

## 3. Where each existing and new surface attaches

| Surface | Host | New panes / views | Status |
|---|---|---|---|
| Proxy HTTP history, Intercept, WebSockets | Proxy | + `Insertion` reveal on the request pane; + "Pivot" rows in row menu | LIVE + NEW |
| Recast request editor | Recast | + Insertion reveal; + **bind** strip (tabs marked bound, order, send-mode picker) | NEW (binding is Missing, `docs/audit/reference/recast.md` section 3) |
| Ritual template editor | Ritual | already shows `OverlayKind::Insertion` for manual positions | LIVE |
| Scanner results | Scanner | `Scan tasks` (list) / `Issues` (list) / **Issue detail** (request/response editor with the point overlay, matcher evidence, calibration controls) | NEW (engine Missing) |
| Quick-scan dropdown | Any request pane in insertion mode | popup | NEW |
| Canary | Canary tab | `Canaries` (list) / `Forms` toggle strip / `Hits` (table) / `Hit detail` (editor with form highlight) | NEW |
| Armed-token insert | Any editor | context-menu row `Insert Canary...`, palette, insertion dropdown | NEW |
| Apprentice | Drawer | `Conversation`, `Proposals` (queue), `Scope cage` (read-only allowlist + counters) | NEW |
| Graph | Target > Graph | `Facets` / `Nodes` / `Neighbors` (+ trail breadcrumb) | NEW |
| Pivot popup | Any node (row, token, selection, insertion point, finding) | popup list of next actions | NEW |
| Findings, Logger, Scry, Oracle, Jobs, Extensions, Settings | own tabs | Logger source chips gain `apprentice` and `scanner` (the `logger.filter.scanner` id exists already, `keymap.default.toml:518`) | LIVE (+ one chip) |

Consistency rules for everything new:

1. Every new tab has a `PaneSpec` with an **empty state that teaches the next
   step** (`tools/scanner.rs` already models this; reuse the pattern). Canary:
   `No canaries yet - n creates one, then paste it into any request (Insert Canary...)`.
   Apprentice: `Apprentice is off - local model not configured. Settings > Apprentice`.
2. Every new action is an `Action` with an id, title and category (rule 3) so it
   is in the palette and the generated help.
3. Every keyboard path has a mouse path (table in section 8).

---

## 4. Insertion mode: Ctrl-reveal + context dropdown on the Editor overlay

### 4.1 What exists (substrate, all LIVE)

- Points: `hexe_core::insertion::discover` (`insertion/discover.rs:69`),
  `discover_with` (`:75`), validated set `InsertionPoints` (`insertion/mod.rs:247`).
- Draw: editor byte-span overlays. `Overlay { span, kind }` and
  `OverlayKind::{Insertion, Match, Custom, Change}` (`editor/mod.rs:148-175`),
  `Editor::set_overlays` (`editor/mod.rs:505`) clamps and sorts by span. Ritual
  already paints manual positions with `OverlayKind::Insertion`.
- Mouse: `MouseAt` carries `mods` (`action.rs:39-40`), so a Ctrl-held pointer
  position is already deliverable to the Action layer.

### 4.2 What is missing (and shape problems)

| # | Gap | Code reference | Effect on the design |
|---|---|---|---|
| I-1 | No hover layer over request **bytes**. Hover resolves only controls: `HitTarget::hoverable()` excludes `Pane` (`hit.rs:~119`), and the editor surface is a single `Pane` hit region. | `hit.rs:20-28`, `hit.rs:119` | Need a per-point hit region: `HitTarget::Point { tool, pane, index }` recorded by `editor/render.rs` for each visible overlay cell run (a wrapped point = several rects). |
| I-2 | `Overlay` is `Copy` with only `span` + `kind`; no point id, no context label, no marked/hot state. `set_overlays` **re-sorts by span** (`editor/mod.rs:514`) so a host cannot map overlay index back to its own point list. | `editor/mod.rs:168-175,505-514` | Add `OverlayKind::Candidate { hot, marked }` and let the host keep `Vec<(Span, PointId)>`; resolve by span lookup, not index. Keep `Insertion` for committed positions (Ritual) so the two are visually distinct (section 4.5). |
| I-3 | `InsertionKind` is a **flat 8-variant enum**; the dropdown join needs hierarchical labels (`param.value`, `header.value:custom`, `header:Host`, `body.json.key`). Names (`param.name`, `header.name`, `cookie.name`, `body.json.key`) are **never discovered as points**; Host is in `SKIPPED_HEADERS` (never offered); no custom-vs-standard header split. | `insertion/mod.rs:40-57`, `insertion/discover.rs:15,94-130,257` | A label shim (`QueryParamValue` -> `param.value`) gets the dropdown working for the 8 existing kinds only. Context-aware reveal ("custom headers for 403 bypass", Host injection, key injection) **needs discovery to emit the new labels** (foundation F3, `dependencies.md`). Ship the shim first, flag labels the shim cannot produce as "not offered yet" rather than faking them. |
| I-4 | Discovery is a fixed function, not a registry of detectors, so community GraphQL/JWT/protobuf points cannot plug in. | `insertion/discover.rs:75`; `plugin/scanner.rs` reserves checks and detectors but not point detectors | UI must not hard-code the list of point kinds; read labels from the returned points so plugin detectors appear free later. |
| I-5 | There is **no checks registry** to join against ("checks whose contexts intersect the point's context"). | `plugin/scanner.rs:33` `CheckMeta` metadata only; engine "not built" (`:5`) | Until H1 the dropdown can only list: Send to Ritual (live), Add to Ritual positions (live), Transmute selection (live), Insert Canary (NEW, cheap), Copy as... The scan rows render disabled with reason `scanner not built` (interaction.md section 6, disabled rows keep a reason). |
| I-6 | A bare **Ctrl press is not delivered**. hexe requests only `DISAMBIGUATE_ESCAPE_CODES | REPORT_ALTERNATE_KEYS` (`terminal.rs:121-124`; `REPORT_ALL_KEYS_AS_ESCAPE_CODES` is deliberately off), and legacy terminals never report modifier-only keys. | `terminal.rs:118-124` | The literal "press Ctrl" gesture cannot be the only trigger. Primary triggers are a keyboard chord and **Ctrl held during pointer motion/click** (modifiers ride the SGR mouse report, `MouseAt.mods`). Do **not** turn on `REPORT_ALL_KEYS` just for this; it changes plain-key reporting for every tool. |
| I-7 | Ctrl+click is **not reliably delivered**: xterm opens its own menu on Ctrl+left-click; some emulators eat Ctrl+right-click. Shift+mouse bypasses reporting in most terminals. | n/a (terminal behaviour) | Ctrl-hover/click is a *bonus* path; the keyboard path must be complete on its own, and a visible chip (`Points`) must give a mouse path with no modifier at all. |
| I-8 | Keymap has no `Insertion` context; `Context::ALL` is a fixed `[Context; 33]` with no `Scanner`/`Insertion`/`Canary`/`Apprentice`. `is_text_entry()` is hard-coded to `Editor | Palette | TextInput`. | `keymap/mod.rs:43-140,261-266` | Add `Context::Insertion` (not text-entry; see 4.4), plus `Scanner`, `Canary*`, `Apprentice`, `Graph`. |

### 4.3 Entering and leaving the mode

One concept, three equivalent entries (keyboard / pointer / menu):

| Entry | Gesture | Notes |
|---|---|---|
| Keyboard | `insertion.toggle` = **`F9`** (fallback `Alt+G`) on a focused request pane or a selected history row | Works in editors (chord, passes the text-entry stop) and lists. Why not Ctrl+letter: see `keybindings.md` section 4 (all remaining `Ctrl+letter` collide with the legacy collapse of a shipped `Ctrl+Shift+letter` primary). |
| Pointer | **hold Ctrl while moving over a request pane** (reveal on motion with `mods.ctrl`), or click the `Points` chip in the pane header | Latches: stays revealed until Esc, a click outside, or leaving the pane, so releasing Ctrl does not flicker (we cannot see the release, I-6). |
| Menu / palette | `Insertion: Reveal insertion points`, first row of the pane's context menu and of the Pivot popup | |

Applies to **request** panes only: Proxy history/intercept request, Recast
request, Logger message, Scanner issue request, Findings evidence request,
Scry item, Oracle HTTP interaction request. Response panes show
`Points apply to the request` as a toast. Read-only hosts reveal and offer the
"send to" rows only (no in-place edit rows).

### 4.4 The mode itself (modal, but cheap to leave)

```
+- Request ------------------------------------------------------------ INSERTION -+
| POST /api/user/[42]?[id]=[7]&sort=[name] HTTP/1.1          <- [..] = candidates   |
| Host: shop.example                                                                |
| X-Forwarded-For: [127.0.0.1]                                                      |
| Cookie: sid=[abc123]                                                              |
|                                                                                   |
| {"role":"[user]","profile":{"age":[31]}}                                          |
+- param.value  id=7 --------------------------------------------------------------+
| Tab/Shift+Tab next point  Enter actions  s quick scan  m mark  Esc leave          |
+-----------------------------------------------------------------------------------+
```

- **Rendering**: every discovered point is an `OverlayKind::Candidate` (dim
  accent underline + bracket glyphs `[ ]` so colour is not the only cue, theme
  token `insertion`); the **hot** point (hover or keyboard cursor) uses the
  inverted `insertion_fg`; **marked** points add a leading `+`. Committed Ritual
  positions keep `Insertion` and show `¤`.
- **A point legend row** under the pane names the hot point: `<context label>
  <name>=<value>` (e.g. `header.value:custom X-Forwarded-For`) -- the label
  *is* the taxonomy key, so users learn the vocabulary the checks use.
- **Chain**: while active the focus chain swaps `Editor` for `Insertion`
  (`insertion > recast/proxy/...  > global`). `Insertion` is **not** a
  text-entry context (I-8): typing does nothing, `?` still opens help, and bare
  keys are free for the mode. Chords (F-keys, Ctrl-chords) still fall through.
  The buffer is read-only for the duration, so no edit can drift the spans.
- **Leaving**: `Esc`, `F9`, a click outside the pane, or running an action that
  moves focus (Send to Ritual etc.). Entering never alters bytes (rule 2).
- **Stale spans**: points are recomputed when the message changes
  (`EditorView` revision); a mark on a point that no longer exists is dropped
  with a toast `3 marked points no longer exist`.

### 4.5 The dropdown = a join

`Enter` / `Space` / click on the hot point opens a popup anchored at the point
(menu anchoring rules, interaction.md section 5.8):

```
 param.value  id=7
 +--------------------------------------------+
 | Quick scan for                             |
 |   > Path traversal (unix)         high     |   <- checks where contexts ∩ {param.value}
 |     SQL injection (error)         high     |
 |     Reflected XSS                 medium    |
 |     + recipe: double-url-upper...          |   <- optional transmutation chain
 | Recast / Ritual                            |
 |   Send to Ritual with this point  Ctrl+I   |
 |   Add point to Ritual                      |
 | Canary                                     |
 |   Insert Canary...                         |
 |   Insert Oracle payload           Ctrl+Shift+Y |
 | Transmute value...                         |
 | Pivot on value "7"                    .    |
 +--------------------------------------------+
```

- Rows under **Quick scan for** are generated as `checks.filter(contexts ∩
  point.context)`; none match -> the section header shows `no checks for
  <label>` (never an empty popup). Check order: severity, then most recently
  used. The row that ran last is also bound to `s` (quick-scan again).
- **Recipe suffix**: `+ recipe...` opens the recipe picker over
  `recipe::library`; chosen recipe becomes part of the scan row label
  (`Path traversal + double-url-upper`).
- **Multi-point**: `m` marks; with marks, the section reads `Quick scan N points`
  and scans each marked point with the chosen check (spec: one insertion step
  per sequence check, so a sequence check with N marks is refused with a reason
  row, not silently using the first).
- **Scope gate**: scan rows and any send are checked against scope before they
  run (rule: respect scope, confirm before firing); an out-of-scope target
  shows the existing confirm dialog (Cancel default), never auto-sends (rule 9
  stays: send-to-tool opens a tab, only an explicit scan action fires traffic,
  and that always passes the scope check).
- Disabled rows keep a lowercase reason (`scanner not built`, `read-only`,
  `out of scope`).

### 4.6 Mapping to code

| New piece | Where it attaches | Notes |
|---|---|---|
| `Action::InsertionToggle` / `InsertionNext` / `Prev` / `Open` / `Mark` / `QuickScan` | `action.rs` (+ `*Cmd` payload per `action.rs:18-29` pattern) | ids `insertion.*` |
| `Context::Insertion` | `keymap/mod.rs:43-140`, `Context::ALL` count, `legacy.rs` untouched (new name) | not text-entry |
| `OverlayKind::Candidate` | `editor/mod.rs:148` | + theme tokens `insertion_cand`, `insertion_hot` (`theme.md` semantic names only) |
| `HitTarget::Point` | `hit.rs:45` | `hoverable()` true only while insertion mode is active, else the editor `Pane` rule is unchanged |
| Reveal state `Option<InsertionView>` | `Editor` host (Recast/Proxy/...) | pure data in `AppState`; render stays a pure function (rule 4) |
| `context_label(&InsertionPoint)` shim | `hexe_core::insertion` | temporary until F3 taxonomy |
| Join | `hexe_core` (scanner registry) | returns `Vec<CheckMeta>`; UI never filters by hand |

---

## 5. Scanner results surface (Scanner tab)

> **BUILT (M6, 2026-11-14).** Insertion reveal is `F9`/`Alt+G` (or hover/click), not bare Ctrl
> (I-6/I-7 confirmed: modifier-only keys aren't delivered). The dropdown join, the `HitTarget::Point`
> byte region (`Editor::point_cells`), `OverlayKind::Candidate`, the scan runner wiring
> (`EngineHandle::scan_quick`, scope always attached) and the three-pane results tab (Scan tasks /
> Issues / Issue detail) all ship. The reveal state is the app-level `tools::insertion::InsertionView`
> attached via `ToolView::insertion_host`/`insertion_target` (Recast request + Proxy history detail).
> Deferred: multi-point marks→scan-all, recipe suffix, Intercept-request reveal, filtering/sort.

Today: two empty panes `Scan tasks` / `Issues` (`tools/scanner.rs:6-26`),
`ToolId::Scanner` exists, no `Context`, no category. Layout (80x24 first):

```
+- Scan tasks ----------------+- Issues --------------------------------------+
| ● path-traversal  3/40  run |  high  Path traversal  /api/file?name  conf 0.9|
| ○ sqli-error      done  2   |  med   Reflected XSS   /search?q       conf 0.6|
| ○ proto-pollution inconcl.  |  inconclusive  Proto pollution ... capture missing
+-----------------------------+-----------------------------------------------+
+- Issue detail:  Request | Response | Evidence | Calibration ------------------+
```

- Task states include **inconclusive** (spec: required capture missing =
  `inconclusive`, distinct from clean). Never collapse into "no issue".
- `Evidence` shows matcher id, confidence, form matched, baseline vs control vs
  test (single pair **or** a response set; the evidence format is the spec's
  open item, `hexe-spec.md` section 12: **UI must not freeze a layout for it**;
  give the pane a generic "key / value / sample list" renderer first).
- `Request` pane draws the fired point with `OverlayKind::Insertion`, same glyph
  as Ritual, so scanner and Ritual read alike (rule 7, one insertion model).
- Issue row actions: Create finding (`findings.create_from`, LIVE), Send to
  Recast/Ritual (LIVE), Re-run, Mark false positive.
- Entry points: the quick-scan dropdown (4.5), a Pivot row on a request/host
  (section 7), and `Scan this request` in the history row menu.

Status: **NEW**. Engine missing (`feature-inventory.md` section 5 rows
"Scanner engine itself"; `plugin/scanner.rs:5`). The tab can ship as
**passive-results-only first** (it already advertises "Passive checks run on
proxied traffic", `tools/scanner.rs:11-12`, but nothing runs them -- fix the
copy until they do; an empty state that lies breaks rule 1 of the review
checklist).

### 5.1 Scan tasks: what they keep, Rerun, Rerun with changes… (Q0, 2026-11-18)

*(The Scanner section lives here, not in a new file: §5 is the Scanner results
surface and these rows, keys and the form are part of it.)* Brief:
`docs/design/lens-shell-additions.md` (design §5, mock 4). Engine design:
`docs/design/scan-tasks.md` (Q5, approved and built 2026-11-18; this spec assumes each
recommendation there). Under the lens shell the tool is **Jobs › `scans`**
(`shell.md` L25 item 3): context line ` Jobs  tools  scans · 3 tasks`,
`1 running` right-aligned; the rail's bench lists the same tasks. Classic keeps
the `Scanner` tab.

**Task row.** A task keeps what it ran (the request, the point, the check, the
recipe if any, the run options; `scan-tasks.md` §2). The list shows it:

| Column | Content | Style |
|---|---|---|
| marker (2) | `▸` cursor; `+` when marked (Mark rows) | as lists (`shell.md` L6, L22) |
| `#` (3) | the task's number in the project | `text_muted` |
| state glyph (1) | **at every width** (Q5 review): `↻` running (`accent`), `✓` done (`ok`), `?` inconclusive, `–` n/a, `■` cancelled (`text_muted`), `✗` rejected (`danger`), `!` interrupted (`warn`) — the Jobs/rail vocabulary; the `plain` glyph set uses letters `r d ? - c x i`. The glyph alone tells the states apart (colour is the second signal, so `color = "none"` loses nothing) | as listed |
| Check (flex, ≥ 16) | the check's name; a rerun adds a compact parent reference after it, `↻3` (`text_muted`; plain `re3`), kept whole: the name is what gets cut (`Reflected inp… ↻3`). A cleared parent reads `Rerun of #3 (cleared)` in the Ran card | `text` |
| Point (flex) | the taxonomy label and name: `param.value q`, `body.json.value qty`, `header:Host`; cut with `…` and always followed by a one-cell gap | `text` |
| Requests (9) | `14/60` sent / budget | `text`; `text_muted` while running |
| Issues (7) | `1 MED` (count and worst severity, severity token) or `0` | severity colour; `0` `text_disabled` |
| State (12) | `running`, `done`, `inconclusive`, `n/a`, `cancelled`, `rejected`, `interrupted` | `running` bold `text`; `rejected` `warn`; others `text_muted` |

Columns shed from the right as the list narrows: the State word first, then
Issues, then Point; `#`, the state glyph, Check and Requests always stay.
*As drawn (Classic, tasks beside Issues):* below 120 columns the tasks list
is 42% of the row and shows `#`, glyph, Check and Requests (Point from
~117); from **120 columns** it takes half the row and Point and Issues show;
the State word joins from about 138 columns (under the lens shell the rail's
width comes off first, so each step comes later). Below 80 columns the panes
stack and the full-width list shows every column from ~70. Mock 4 (80×24) omits `#`; the `#` column is added by Q0 because a rerun
names its parent by number.

**Issues of a reloaded task.** Issue rows are not kept across a restart
(only the counts and the run's history rows are; the rows are still in
Traffic under `scan:<id>`). With the cursor on a reloaded task whose title
counts issues, the Issues pane says so instead of `No issues yet`:
`1 issue · its rows are in Traffic` (bold), `Open them: <scanner.open_traffic
key>` (a click target too) and `Issue rows are not kept after a restart`; when
the pane lists other tasks' issues, one muted line after them reads
`#1 · 1 issue · its rows are in Traffic · t opens them`; `Enter` on the task
toasts the same. *(Choice, Q5 review: the message, not persisted issue
rows: a row needs its name, confidence, context, payload and evidence span,
not only `HitRecord` ids, and the Traffic filter already shows every probe
of the run.)*

**Issues and the evidence [UA2].** An issue row reads ` sev conf #txn
payload [point]` (the payload escaped and cut with `…`, the point dropped
first when narrow) so the probes of one check differ; the selected
issue's check names the pane (`Issues (6) · Reflected input: …`). The
Issue detail is a read-only message viewer: it opens on the side the
evidence is in with the caret on the matched bytes (`match` overlay),
scrolls and selects like any editor, and `Alt+←/→` switch the probe
request (its payload marked: the bytes that differ from the task's
template around its point) and the response; the title names the side
shown, the footer the other one and `^R recast`. `Ctrl+R` / the Ritual key
and the menu rows open an issue's probe (a task's kept base request) in a
new tab, never sent. `t` on an issue lands on its evidence row in Traffic
(filtered to `scan:<id>`), on a task on its first probe, selected and
shown. `Alt+F` on an issue prefills the check's title, severity, tags,
description and remediation.

**What it ran** is shown, not only kept: with the cursor on a task and the
detail pane showing no issue, the detail pane shows the **Ran** card:
`Request #14 GET /search?q=… · Point param.value q = <script> · Check
reflected-probe · Recipe none · Max requests 60 · Calibrate on, 2 samples ·
Shared cookies on · Target http://127.0.0.1:9000`, then the verdict line. A
request that has no history row reads `edited copy of #14` (a scan fired from
a Recast draft) and a deleted row `copy kept with the task`.

**Actions on a task** (each an `Action`, in the palette, the context menu, and
the keys below):

| Action | Id | Key | Rule |
|---|---|---|---|
| Open | `scanner.open` | `Enter` | issue/task detail (as built) |
| Rerun | `scanner.rerun` | `r` | the same scan again, **as it was**, after the usual scope check; a new task `… ↻3`; disabled while running (`still running`), or while the target is out of scope (`out of scope · add it in Map › scope`) |
| Rerun with changes… | `scanner.rerun_edit` | `shift+r` | opens the form (below), filled from the task |
| Cancel | `scanner.cancel` | `delete` | running only; asks first (as built) |
| Clear finished | `scanner.clear_finished` | `x` | as built |
| Open its requests in Traffic | `scanner.open_traffic` | `t` | Traffic filtered to `scan:<id>`; the run's own rows only |
| Pivot | `pivot.open` | `.` | the point/request node's pivots |

The context menu (right-click, `shift+f10`) lists them in this order, the
disabled ones with their reason. `r`, `shift+r` and `t` are bare letters in
a list (not text entry). With Mark rows active (`shell.md` L22), Rerun, Cancel
and Clear apply to every marked task, Rerun after one confirm (`Rerun 3
scans?`); Rerun with changes, Open in Traffic and Pivot are disabled `acts on
one task`. A rerun never replaces the first run: both stay listed; clearing
the parent keeps `↻3` on the row and the Ran card reads `Rerun of #3 (cleared)`.

**Rerun with changes… (mock 4).** A modal form, ` Rerun scan `, `surface`,
thick `border_focus` frame, title right-hand caption `was 14 of 60 requests ·
1 issue`, centred; the task list underneath dims. Width 62, 15 rows at
80×24 (it fits 60×16 as 56 × 14 with the note row dropped). Fields, in Tab
order, labels `text_muted`, values `text`, the selected field a selected row
(`▸` and the selection band):

| Field | Control | Choices and rules |
|---|---|---|
| Check | dropdown `▾` | the checks that join the chosen Point (`CheckRegistry::checks_for_point`); `as run` / `current` appear when the check changed on disk (`reflected-probe · changed since this run ▾`); an intrusive check is listed only while `[scanner] intrusive_checks` is on |
| Point | dropdown `▾` | the points discovered on the base request (`param.value q = <script>`); changing it re-joins the checks; if the chosen check no longer fits: `not for header:Host` (`danger`), `[ Run ]` disabled |
| Recipe | dropdown `▾` | `check default`, `none`, then saved recipes (`recipes/*.toml`) |
| Max requests | number | 1 to 1000; typed digits, `↑ ↓` ±1, `Shift` ±10; above the check's own value it reads `60 · check says 40` |
| Calibrate | toggle + number | `on` / `off`, then `2 control samples` (0 to 8) while on; `off` with a `diff` or `anomaly` check shows `diff and anomaly need calibration · they will not fire` (warning, not blocking) |
| Shared cookies | toggle | `on` / `off` |
| Target | text field | **editable** (user decision 2026-11-18, overrides the read-only line here): `scheme://host[:port]`, then its live scope state `in scope` / `out of scope` (`danger`) / `not a target`; out of scope disables `[ Run ]` with the reason; the scope is checked on the edited target, as it is now, before anything is sent (the runner checks every probe again) |

A dropdown opens a list under its field (`Enter`/`Space`/click on `▾`; `←/→`
step the value in place; letters jump; `Esc` closes the list first). *Built
(Q5):* the list is drawn by the form itself, not the app's context-menu
overlay (that one anchors to the context line and takes no field anchor);
same keys and clicks. Number and toggle keys as above; `←/→` flip a toggle.

**Changed fields are marked** with a leading `▎` in `warn` (plain `*` in the
`plain` glyph set) **and** the old value after the new one in `text_muted`
(`Max requests  5  ▎ was 60`), so the mark survives 16 colours and `none` (the
words `was …` are the non-colour cue). Unchanged fields carry nothing. The foot
note `Changed fields are marked. The first run stays listed.` is `text_muted`.

**Buttons:** `[ Run ]` (default, `button(false, true)`; runs with the form's
values; with no field changed it is the same as Run as it was and says so
in the status line), `[ Run as it was ]` (ignores edits: the same as Rerun),
`[ Cancel ]` (also `Esc`; discards the edits). `Enter` on a field moves to
the next; `Enter` on a button runs it; `Tab` / `Shift+Tab` cycle; status line
`Rerun scan │ Intercept off      Tab next field · Enter run · Esc cancel`
(the form names itself like a window, `ToolView::modal_window`; the keys are
the live bindings of `focus.next`, `confirm` and `cancel`, the last kept at
every width).
A click on a field selects it, on `▾` opens its dropdown, on a button runs it
on release (dialog buttons).

**Per-run options override the check's `[check.run]` for that run only; the
check file is never edited** (acceptance 8; engine: `RunOverrides`, the
check's clone). A max-requests value above the check's own, or a changed
check, asks nothing extra; an **intrusive** check or one needing a confirm
as the first run did asks again (`Rerun with intrusive check X?`, Cancel
default).

**States and copy.**

| State | Copy |
|---|---|
| no copy (request over 1 MiB, QA-1745: never kept, in memory either) | Ran card `not kept (over 1 MiB) · a rerun reads row #14`; Rerun reads history row #14 at run time (toast `Rerunning #1 from history row #14 · its request was not kept`), Rerun with changes… disabled (`Rerun reads its history row`); row gone: the new task is `rejected` `The request was not kept (over 1 MiB) and history row #14 is gone` |
| no copy and no row | Rerun disabled: `the request was not kept (over 1 MiB) and has no history row` |
| loading the base request / discovering points | fields show `loading…`, `[ Run ]` disabled |
| request row deleted | `Request #14 is gone from history · the copy kept with the task is used` |
| check deleted | Check reads `not found`, pick another; `[ Run ]` disabled |
| check changed since | `changed since this run`; choices `as run` (default) / `current` |
| point not found after a change | `not for <label>` as above |
| target out of scope | `out of scope`; `[ Run ]` disabled; `Rerun refused · target out of scope` toast on `r` |
| intrusive checks turned off | `Rerun refused · intrusive checks are off in Settings` |
| invalid number | the field reads `1 to 1000` in `danger` under it; `[ Run ]` disabled |
| engine not ready | `The engine is still starting · try again` |
| a rerun is rejected at run time (scope changed) | the new task is `rejected` with the runner's reason in State and the Ran card |

**Mouse and keyboard parity.** Every row action is in the right-click menu;
a double-click on a row is Open; the form and every button are click and key;
a task row's `↻3` is not a link (the Ran card names the parent and
`Go to parent` is a palette/menu row only). Sizes: 80×24 mock 4; 120×40 and up
the form keeps 62 wide, centred; 60×16 as above; below 60×16 the too-small
state. `color = "none"`: marked fields use `▎`/`*` and `was …`; the selected
field is the reverse band; the default button is filled (reverse).

**Tutorial checklist (§5.1: scan tasks, Rerun, Rerun with changes…).** Keys are
action ids, never chords (`tour.md` §6.3).
- Main tutorial:  chapter 6 (Scan), step 7 (a Look after the issue steps): `button(scanner.rerun)` on the task · A scan can run again from its task, with other settings if you like. · `tutorial.next`. Ships with Q5; until then the chapter ends at step 6. Chapter 6 steps 2 and 3 also depend on this section's Jobs › `scans` view and the rail/status `scan activity` region (`tour.md` §7).
- First visit:    Jobs: run a tool on a target (look) · HEXE shows the command first · output stays here and scans are its `scans` view
- Live tip:       a scan finishes while the user is elsewhere → The scan is done. The navigation menu, then the bench.
- Practice:       Run the scan again with a recipe · hint: Rerun with changes, from the scan's task. · done when: a second task exists with a recipe (`task state is`, Q5)
- Last card/help: `scanner.rerun` — run the same scan again; `scanner.rerun_edit` — rerun with changes
- Data and test:  the steps are in the tutorial data and the tutorial test passes

*Status (Q5 built, 2026-11-18):* the tutorial engine (Q6) and its data do not
exist yet, so Q5 adds no tutorial data. **Owed by Q6/Q8:** chapter 6 step 7
(anchor: the selected task row, `HitTarget::Row { pane: 0 }` of the Scanner,
or the `scanner.rerun` row of its right-click menu; completes on
`scanner.rerun` / `tutorial.next`), and the practice task "Run the scan again
with a recipe" whose state check is *a task exists whose parent is set and
whose spec's recipe is `Named`* (`ScanTask::parent` +
`ScanSpec::recipe`, both in `EngineHandle::scan_tasks()`).

**Built (Q5, 2026-11-18).** Tasks persist in the project
(`<project>/scanner/tasks.jsonl`, `docs/design/scan-tasks.md` "Built"); a
task that was running when HEXE closed lists as `interrupted`. The task list
keeps its two-pane layout (tasks | issues over the detail); at 80 columns the
tasks pane is about 33 cells, so Point, Issues and State shed there and show
from about 120 columns. Issue rows are not persisted: a reloaded task shows
its issue count from its record, its issues are in its rows in Traffic.
`scanner.go_parent` (Go to the scan it reran) is a palette/menu row with no
key.

---

## 6. Canary tab and Apprentice (window and lens)

### 6.1 Canary tab (BUILT, M7)

> Built 2026-11-14 (`tools::canary`). The code-shape blockers below are resolved: the insert-time
> matcher rides the generic `history::InsertObserver` hook (`HistoryStore::set_insert_observer`,
> plus streaming `for_each_message` for sweeps); `aho-corasick` is a dependency; `ToolId::Canary`
> and its `match` arms exist. The hit badge is "count since last shown, re-queried" (no per-hit
> push), as the blocker note advised. `Insert Canary…` into an editor is deferred to a follow-up
> (the token is copied on create; paste it anywhere).

```
+- Canaries -------------+- Forms ------------------------------------------------+
| ● cnry_7fQ2xZ admin-id |  [x]raw [x]url [x]url-all [x]b64 [ ]hex [x]html +chain...  |
| ○ cnry_Lm9aQ1 csrf-x   +- Hits  (12)  raw 5  b64 3  url 4 -----------------------+
|                        |  #204 proxy   req Cookie  raw      -> resp body b64      |
|                        |  #231 recast  req ?id     raw      -> resp hdr  raw      |
|                        |  #7f2 scanner ...                                         |
+------------------------+-----------------------------------------------------------+
| Hit detail: request | response, matched span highlighted in the form that matched    |
```

- **Left**: canary list (token, label, active dot). `n` creates and copies the
  token (`cnry_...`), the new token is *armed*.
- **Forms strip**: toggle chips, live re-filter of the hit table (spec: "re-filters
  the hit view instantly"). A custom chain is added from the Transmuter chain
  picker; adding one triggers the retroactive sweep with a progress chip
  (`sweeping 41k/120k`) -- never blocks the UI (rule 5).
- **Hits table**: columns `# source direction location form -> where it came back`.
  `source` comes from the store's `ToolSource` (proxy/recast/ritual/scanner/
  apprentice/extension); Logger's source chips and Canary's filters must share
  one vocabulary.
- **Hit detail** reuses the response/request editor with a read-time overlay
  (`OverlayKind::Match` today, a `CanaryHit` kind later) -- no bytes mutated.
- **Insert Canary...** is in every editor's context menu, the insertion
  dropdown, and the palette (4.5); the token is inserted as one undo step like
  `oast.insert_payload`.
- Status chip `Canary 3 new` counts hits since the tab was last viewed.
- **Scrolling (UA1, CANARY-01, 2026-11-26).** The token list and the hits
  table scroll so the selected row stays in the pane; the wheel scrolls them
  without moving the selection; rows off screen are named on the pane's
  border (rule under the lens) as `↑ N above · ↓ N more` (CONV-14).
  Tutorial checklist: none (pure fix; no step, tour, tip, practice task or
  last-card row). Regression: `tools/canary/tests.rs`
  `the_lists_scroll_with_their_selection_at_80x24`.

Code-shape blockers (flagged, not worked around):

| Blocker | Cite |
|---|---|
| **No insert-time matcher.** The one hook is `HistoryStore::insert` (`history/store.rs:202`), with no listener API; and there is no `aho-corasick` dependency. | `docs/audit/reference/canary.md` sections 3, 8 |
| **No push path for hits.** `EngineNotice` (`engine/notice.rs:150`) has no Canary variant and the fanout **coalesces to `Resync` under backpressure**, so a per-hit stream would silently drop. Design the badge as "count since last seen, re-queried" not "events received". | `engine/notice.rs:150` |
| `ToolId::ALL` is a fixed `[ToolId; 14]` array; every `match ToolId` in the tree needs a Canary arm. | `tools/mod.rs:110` |
| Blobs are inline, one per entry, no dedupe: retroactive sweeps re-read every blob. | `history/schema.rs:64-68` |

### 6.2 Apprentice: window and lens (AP0, 2026-11-18; built in AP2/AP3)

> **Post-ST rework [AP7], build after ST5:** `apprentice.md` §17 makes the
> lens the one Apprentice view (`conversation`, `inbox`, `activity`,
> `context`, `cage`, `memory`, `run`) and, as recommended there, retires the
> window and the sheet: `apprentice.toggle` opens the lens and goes back.
> This section describes what runs until AP7 is built.

> **As built in AP2 (2026-11-18):** the window and the sheet replace the
> right-hand drawer (`crate::apprentice`, `Overlay::Apprentice(Window)`,
> `Context::Apprentice`, plus `Context::ApprenticePrompt` for AP6's prompt). The
> window shows the tier chip, the `about` line, the latest exchange's tool lines
> and cards (Recipe with Import / Copy / Open in Transmuter, Note, Tier-2 Send and
> Check, Refusal) and the prompt line in its disabled / off state; the status-line
> chip replaces the `APPRENTICE` chip while it is hidden. Toggle `Ctrl+Shift+A` /
> `Alt+Shift+A`, halt `Shift+F9` / `F21`. The server is off by default and
> loopback-only. **AP3 adds the lens.** The full spec is `docs/ux/apprentice.md` (the user's brief:
> `docs/design/apprentice-rework.md`); this section is the layout summary.

**Two surfaces, one ladder.** The window is the peek of the Apprentice lens,
available from any view; the lens is what it opens into (`apprentice.zoom`).

```
width >= 100  window: framed overlay, bottom-right, 68 wide, up to 20 rows
              ┏ Apprentice ━━━━━━━━━━━━━ Tier 1 read-only · local ━┓
              ┃ about  <what the question refers to>                 ┃
              ┃ > <prompt>                                           ┃
              ┃ cook_recipe · ok                                     ┃
              ┃ Recipe  url2-base32                         3 steps  ┃
              ┃   [ Import ]   [ Copy ]   [ Open in Transmuter ]     ┃
              ┃ >                                                    ┃
              ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
width <  100  sheet: above the status line, ━ top edge, up to half the rows
lens          inbox  thread  activity  cage     (rail | inbox | detail from 150)
```

- **Window**: `surface` with a `border_focus` frame; panes underneath draw
  unfocused and are not dimmed (the user is still reading them). Top to
  bottom: title edge with the tier chip (`info` Tier 1, `warn` Tier 2) and
  `local` or the endpoint; the `about` line; the latest exchange (prompt, tool
  lines, handoff cards); the prompt line. `Esc` hides it (a hidden window
  denies every pending send); `Tab` moves between the prompt and the card.
- **Handoff cards** are built by HEXE from typed tool results, never from model
  text: Recipe (Import / Copy / Open in Transmuter), Note (Accept / Discard /
  Delete), Send and Check (Tier 2: `[ Deny ]` is the default; Approve acts on
  release), Refusal (what was refused and what exists instead).
- **Lens**: `inbox` (Kind, What, State, Age; unread dot; needs-me on top),
  `thread`, `activity` (today's tool-call log), `cage` (the scope the agent is
  held to and what was dropped). The Apprentice also has a block in the rail
  above Proxy (name, count, state dot, `T1`, `local`) and the header line `your
  pentest data never leaves this box` (worded by connection state).
- **Trust** (spec section 11): the tier is always visible; `apprentice.halt`
  is in the hints whenever it runs; the cage is code; agent traffic is tagged
  `apprentice` (distinct source chip in Proxy history, Logger and Canary hits);
  agent notes are a separate layer, never the operator's comment column; a
  non-loopback model endpoint is loud (`warn`) and refused unless config allows
  it.
- **Handoffs persist** with the agent-notes layer (`<project>/apprentice/
  handoffs.jsonl`); a pending send is never restored as pending (fail-closed).

---

## 7. Graph / pivot as a navigation concept

> **Status (M9b, 2026-11-14): BUILT.** The derivation layer
> (`hexe_core::graph`) and **both UI surfaces** are built. The **pivot popup
> §7.2** leads the context menu's first section on Proxy/Logger rows, Findings
> and Target hosts/services (`ToolView::graph_node` + `menu::pivot_entries`,
> `.` = `graph.pivot_open`); the **Target › Graph view §7.3** is `View::Graph`
> (`tools/target/graph.rs`). The reverse-enrichment panel shows in the Graph
> view's focused request. Deferred to M9c: orchestration-from-node that
> auto-fires tools and pipes results back (the `Orchestrate` pivots exist as
> data, scope-gated), and a full visual node-link canvas.

**Rule: stand on a node, press one key, see every sensible next action.**
The graph is not a screen you go to; it is what the *context menu* of every
node knows. Two surfaces, one data source.

### 7.1 Node kinds a user can stand on (and where)

| Node | Where the user is "standing" on it | Source today |
|---|---|---|
| Request/response (transaction) | history row, Logger row, hit row, issue row, Recast tab | `history` LIVE |
| Host / service / port | Services tree, Site map origin | `assets`, `sitemap` LIVE |
| Path / endpoint | Site map node, discovered URL row | `sitemap`, `assets` LIVE |
| Param (name, value) | insertion point, Site map param row | `insertion` LIVE (values only, I-3) |
| Cookie / JWT | insertion point (cookie), Transmuter JWT view | partial |
| Finding | Findings list | `findings` LIVE (separate DB) |
| Canary / canary hit | Canary tab | NEW |
| Credential | Credentials list | `creds` LIVE |
| Oracle interaction / payload | Oracle table | LIVE |
| Insertion point | insertion mode | PARTIAL |

### 7.2 The pivot popup

> **[UX-01-08, 2026-12-02]** The pivot section stays the context menu's
> first section (orchestrator decision on `ux-loop/iter-01/roadmap.md` §4.2).
> The menu is titled with the thing it acts on (`request #204`, not `Pivot ·
> request #204`); a right press on a control (a column header, a chip, a
> button) opens that control's own menu with no pivots of the selected row.
> The section is **seven rows high from the first frame** (`menu::PIVOT_ROWS`):
> `Pivot · loading…` and blank rows until the pivots land, filled in place;
> fewer pivots leave blank rows, more put the rest under `More pivots ▸`,
> none says `No pivots here`, so no row below ever moves under the pointer.
> A menu that is only pivots reserves nothing.
> **[UX-02-07, 2026-12-02]** The pivot order is unchanged; only the reserved
> height changes: once loaded, a section with no pivots is the one row `No
> pivots here` (the rows below move up once, when the answer lands), so a
> menu on a thing with no pivots (a finding without a request, a task) is
> not seven blank rows taller. Reason: the Findings list menu hid Export and
> Import under `▾ N more` at 80x24 (`ux-loop/iter-02/roadmap.md` UX-02-07).
> Every list with a header also has `Columns and sort…` (`list.column_menu`)
> in its row menu, the palette and a provisional key (UX-01-02).
> **[UX-03-02, 2026-12-06]** Under the lens shell the Traffic and Logger
> row menus open their first section after the pivots with ` Peek`
> (`traffic.peek`, its live key; `Close peek` while open), at every width; the
> Space menu's Traffic block gains `peek` and, while a message view is
> open, `view: brief · raw · hex` (letter-less). Reason: at 80x24 the peek
> had no mouse route (`ux-loop/iter-03/roadmap.md` UX-03-02).

`pivot.open` = **`.`** on any list/read-only pane, and the **first section of
the context menu** (`Shift+F10` / `Menu` / `Alt+M` / right-click) everywhere,
including editors where bare `.` is text. It lists grouped next actions for the
node:

```
 Request #204  POST /api/login  shop.example  200  
 +----------------------------------------------+
 | Send            Recast  Ritual  Scry     |
 | Scan            Quick scan...  Insertion mode|
 | Related         Same host (14)  Same param `id` (6)  Same session (3)
 | Evidence        Finding #3 (origin)  Canary cnry_7f hit  Oracle payload
 | Enrich          this host: 445 open (nmap)   cookie `sid` decodes as JWT (alg=none)
 | Orchestrate     Run on host: nxc... ffuf...
 +----------------------------------------------+
```

- Rows are **derived**, each with a count so the popup doubles as the
  reverse-enrichment readout the spec asks for (section 4: "this host also has
  445 open").
- Selecting a **Related** row opens the Graph view focused there (7.3), or, for
  a single result, jumps straight to the object (finding -> its request:
  Findings detail, Proxy row).
- The popup is the same `menu.rs` widget (`menu`, `Context::Menu`, hit rows
  `MenuRow`); no new popup system. Rows are generated by a **node-kind-generic
  action registry** (7.4).
- **One action, one name, listed once (as built, QA-2321, 2026-11-20).** A
  pivot that runs a command the tool menu already offers is the same command:
  where the context menu has `Send to Recast` / `Send to Ritual` / `Send to
  Scry (request)`, the pivot section leaves its `→ Send to …` rows (and the
  `→ Open in Recast (for insertion points)` row, which also only opens Recast)
  out (`menu::pivot_entries_for`, `pivot_equivalent`). A pivot-only menu (the
  Graph view) keeps one row per command, named by the action's palette title
  (`→ Send to Recast`, never `→ Cast in Recast`: nothing is cast, rule 9).
  Every menu a test opens through the app is checked: no two enabled rows run
  the same action, and a pivot row with an equivalent carries its title.

### 7.3 Target > Graph view (BUILT, M9b; wide form M9c)

> Built as a single scrollable pane (the 80×24 "stacked list + neighbours
> strip" form below 120 cols): the focused node's title, its typed neighbour
> groups with `Count` chips, reverse-enrichment lines, a breadcrumb trail and
> facet counts on the bottom border. `Enter` drills in, `Esc`/`←` goes back,
> `Ctrl+Shift+,`/`.` and `→` step the trail.
>
> **M9c — the wide three-column form** is used from 120 cols with a focused
> node: left = vertical breadcrumb (clickable crumbs) + focused node + facet
> counts; middle = the neighbour/enrichment list (the selectable rows); right =
> the selected row's detail and the request's reverse enrichment. It falls back
> to the stacked column below 120 or on the flat host list; the list rows and
> selection are identical in both, so navigation never drifts. **Breadcrumb
> crumbs are clickable** in both forms (a crumb → that trail depth).

A fifth Target sub-view next to Site map / Services / Scope / Credentials:

```
+- Facets -----------+- Nodes (host: shop.example) --------+- Neighbors of  req #204 -----+
| Hosts        12    | > POST /api/login          req       | -> param  user=alice  (name,value)
| Endpoints   140    |   GET  /api/orders          req       | -> cookie sid         (JWT)
| Requests    9k     |   service 443/https  nginx 1.24      | <- finding #3   (origin)
| Params      88     |                                      | <- canary hit cnry_7f (b64)
| Findings     3     |                                      | -> parent  req #198  (resend of)
| Canaries     2     |                                      | -> host    shop.example
+--------------------+--------------------------------------+------------------------------+
 trail: shop.example > req #204 > finding #3      Alt+Left/Right back/forward
```

- **Stand** = select a node; `Enter` re-centres (the node becomes the middle
  list, its edges the right list). `.` opens the pivot popup for the standing
  node. A **breadcrumb trail** keeps the path; `Ctrl+Shift+,`/`.` (fallback
  `Alt+Left/Right`, the tool's "main sequence" pair per `interaction.md`
  section 3) go back/forward.
- The right pane is grouped by **edge type**, so "finding -> request is just one
  edge type" is visible.
- Mouse: click a node to stand, double-click to re-centre, click a breadcrumb,
  right-click for the popup. Wheel scrolls.
- 80x24: three panes collapse to a **stacked list + neighbors strip**; Facets
  become the title chip.

### 7.4 Code-shape problems for the graph (flagged)

| Problem | Cite | Consequence |
|---|---|---|
| **No edge substrate in the store.** `entries` has no `parent_id`, `origin_ref` or `session_id`; the spec's edges ("mutation of", "produced by") cannot be shown. | `history/schema.rs:26-58`; storage ref | Neighbors for a request can only be derived edges (same host/param/cookie/finding-by-reference). "Resend of" / "produced by scan step" rows stay **absent**, not guessed. Foundation F1. |
| **Finding -> request is a text field** (`Origin.reference`, e.g. `"#42"`) in a different database. | `findings/model.rs:228-235` | Pivot from a finding parses a string; a renumbered/deleted history row breaks it silently. Resolve through `add_evidence_from_history` copies (`findings/store.rs:862`) when present; otherwise show `origin unavailable`. |
| **Four SQLite files** (hxhi/hxfi/hxas/hxoa) with their own ids: node identity = `(kind, store, id)`, not a global id; nothing can be a graph-wide primary key. | storage ref | The Graph view must carry typed handles; selection state cannot be a bare `i64`. |
| **Action registry is service-only**: `actions_for(service, host, env)`. | `actions/registry.rs:286` | The popup's "Orchestrate" section can be live for hosts/services today; every other node kind needs a registry generalisation. Until then those sections are hidden (not disabled), so the popup is never mostly greyed out. |
| **Hover/selection targets are control-only** (I-1). | `hit.rs:119` | A node inside a text pane (a param inside a request) is reachable only through insertion mode or a selection, not by hovering plain text. |

---

## 8. Mouse parity matrix (every new action has a pointer path)

| Action | Keyboard | Pointer |
|---|---|---|
| Reveal insertion points | `F9` / `Alt+G` | hold Ctrl + move over request pane; `Points` header chip; menu row |
| Next / previous point | `Tab` / `Shift+Tab`, arrows | hover (hot), click selects |
| Open point dropdown | `Enter` / `Space` | click a point; right-click a point |
| Quick scan (repeat last) | `s` | dropdown row; `Quick scan` chip |
| Mark point | `m` | Shift+click a point |
| Leave mode | `Esc` / `F9` | click outside the pane; click the `INSERTION` mode chip |
| Go to Scanner / Canary | `Ctrl+Shift+S` / `Ctrl+Shift+M` (`Alt+Shift+` fallbacks) | tab bar; status chip |
| New canary / copy token | `n` / `y` in Canary list | `+ New` button; token row click |
| Toggle form chips | `1`-`9`, `0` all | click chips |
| Insert Canary | menu / palette | context-menu row; dropdown row |
| Apprentice window (AP2; the drawer until then) | `Ctrl+Shift+A` / `Alt+Shift+A` | status-line chip (click); rail block state row; Space menu `a` |
| Apprentice lens (AP3) | `z` (card/list focus), `Alt+Z` (prompt focus) | rail block name row; chip menu; palette `Go to Apprentice` |
| Import / copy / open a recipe card | `i` / `c` / `o` | card buttons; inbox row menu |
| Apprentice halt | `Shift+F9` (`F21`) | `S-F9 halt` hint (acts on release); chip right-click menu |
| Approve / reject proposal | `y` / `n` (list focus only) | `[Approve]` / `[Reject]` buttons |
| Pivot | `.`, context-menu key | right-click row; `Pivot` chip |
| Graph back / forward | back `Esc`/`←`/`Ctrl+Shift+,` (`Alt+Left`), forward `→`/`Ctrl+Shift+.` (`Alt+Right`) — note `.` alone is Pivot, not forward | click breadcrumb; `‹ ›` buttons |
| Bind Recast tabs | `recast.bind` (palette), tab menu | tab menu `Bind to group`; bind icon on the tab label |

---

## 9. Behaviour at 80x24, 200x60, and below the minimum

- **80x24**: Canary = list + hits stacked (Forms as a one-line chip row);
  Scanner = tasks/issues side by side, issue detail a full-screen pane
  (`Enter`/`Esc`); Graph = stacked; Apprentice = the sheet (12 rows); the
  insertion legend row drops to the status bar. Status chips drop by priority
  (section 2).
- **200x60**: every three-pane layout shows all panes; the Apprentice window stays 68x20 (bottom-right), the lens detail takes the room (`apprentice.md` section 11).
- **Below minimum**: existing "terminal too small" state; insertion mode and
  popups close, state is preserved (rendering is a pure function of state).

---

## 10. Live vs new summary

| Piece | Live today | New |
|---|---|---|
| Tab strip, scrolling, mouse | yes | +Canary tab |
| Editor byte-span overlays | yes (`OverlayKind::Insertion/Match`) | `Candidate` kind, point hit regions |
| Point discovery | yes, 8 flat kinds, values only | hierarchical labels, names, Host/custom headers, plugin detectors |
| Ritual positions overlay | yes | shared glyph with Scanner |
| Context menu / popup widget | yes (`menu.rs`) | Pivot + dropdown rows |
| Command palette / `?` help | yes, generated from keymap | new actions auto-listed once they are `Action`s |
| Scanner tab | empty placeholder | everything |
| Canary | nothing | everything (+ `aho-corasick`, insert hook) |
| Apprentice | nothing | everything (+ MCP, cage path, `apprentice` source) |
| Graph/pivot | nodes, edges, pivot popup, Graph view (M9b built) | orchestration-from-node, node-link canvas (M9c) |
| Recast bound tabs / send modes | single cast only | binding UI + modes (gated on F2 send plan) |

Review checklist (per `ux-engineer` brief) outcome for this plan: (1) every new
tab has an empty state (section 3); (2) every action keyboard+mouse
(section 8); (3) nothing hidden: palette, help, status chips, header chips;
(4) consistent: lists use `[list]` bare keys, editors use chords only;
(5) 80x24 and 200x60 addressed in section 9.

## 11. Dropdown menus and their shortcut style [UA7] — build after ST5

The rule is `interaction.md` §8.2 (mnemonic letter in the Go to menu's
`letter_style`, chords in `key_label()`, keys in footers set off from their
verbs). This is the inventory it applies to, read from the code on main
`91d6daea` (2026-12-19): every surface below opens an `Overlay::Menu`
drawn by `ui/menu.rs`, so one renderer change reaches all of them.

| Menu | Opened by | Built in |
|---|---|---|
| Pane context menus (Traffic, Recast request/response, editors, lists) | right press, `{nav.context_menu}` | `app.rs::open_menu`, each tool's `context_menu()` |
| Pivot popup (`.`) and the pivot rows of every context menu | `{graph.pivot_open}`, right press on an entity | `app.rs`, rows from `hexe-core` `graph/pivot.rs` |
| Recast: tab menu, method picker (K1), group mode chip, template change, Render view | bar buttons, rule items, tab right press | `tools/recast.rs`, `tools/recast/template.rs`, `render_view::menu_entries` |
| Insertion dropdown and families menu | point click, `Enter` on a hot point | `tools/insertion/mod.rs` |
| Quick Cast list (with footer) | `{scan.quick_cast}` | `tools/quick_cast.rs` |
| Map / Target: row menus, `Run ▸`, services, batch picker, certificate names, Edit command choices | row right press, buttons | `tools/target/{mod,run,batch,surface_ops,cert_names,edit_command}.rs`, `tools/target/services/menu.rs` |
| Findings tool menus (row, status choice) | row, status field | `tools/findings/mod.rs` |
| Transmuter and recipe menus | step rows, pickers | `tools/transmuter/{mod,recipe/mod}.rs` |
| Scry, Canary, Apprentice inbox, Extensions rows, plugin tab actions | row right press | `tools/{scry,canary,apprentice,extensions,plugin_tab}/mod.rs` |
| Settings menus, Hooks menu (with a title chip) | row right press | `tools/settings/mod.rs`, `hooks/app.rs` |
| Stats-bar and status-chip menus (project name, Apprentice chip), the Apprentice `about` menu | click / right press on the chip | `app.rs`, `apprentice/app_window.rs` |
| Tutorial and project-picker menus | their rows | `tutorial/app_*.rs`, `project_picker.rs` |

Plus one dropdown with its own renderer: the **findings dropdown** under the
stats bar (`ui/findings_menu.rs`, `Overlay::Findings`), whose bottom-edge
key line gets the footer rule of §8.2. The quick menus (`ui/quick_menu.rs`)
are the reference and do not change. Checklist: **UA7**, `depends: ST5`.

## Tutorial checklist (pivot rows listed once, QA-2321, 2026-11-20)

- Tutorial step: none new (no step names the removed `→ Cast in Recast` row;
  the Traffic chapter's pivot steps use `.` and the Related rows).
- First-visit tour: none. Live tip: none. Practice task: none.
- Last card/help row: none.

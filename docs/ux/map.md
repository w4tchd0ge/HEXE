# Map lens spec: the surface tree and the node card [U8] [U9]

The tree (U8) and the card (U9) are built: sections 19 and 20 say how. Source of truth: `docs/design/lens-shell.md`
(Decisions point 5, §12, mocks 9 to 12, "Where the fifteen tabs go", U8 and U9),
approved by the user on 2026-11-19 **as written**. Where the later shell
decisions change a mock, this doc says so (section 16 lists every difference).
The shell rules it leans on: `shell.md` L2 to L8 (grid, width levels, panes,
focus, context line, peek), L10 to L12 (rail, Space menu, status line), L18
(header rule), L19 to L22 (quick menus, modes), L25; keys: `keybindings.md`
§3.9, §3.10, §3.11; the existing Target behaviour: `target.md` §3, §5, §15, §16
(its keys and copy stay unless stated).

**Rules that apply to this whole doc**

- **The peek key is `v`, not `p`** (user-confirmed 2026-11-18, `shell.md` L17).
  The mocks' `p peek` reads `{map.peek}` below, whose suggested chord is `v`.
- **Every other key is an `{action.id}` placeholder.** No default chord is
  chosen here; new action ids and the chords the mocks suggest go on the one
  provisional table, `keybindings.md` §3.11 (rows added with this doc). Existing
  Target chords stay as built (`a e u r i n x / .` and the tree keys).
- **Header rule L18:** a header never repeats the bytes under it. The card's
  request preview is headed `#id · source · time of day`, not the request line.
- The lens shell is the only shell (ST0): the five old Target views
  (Site map, Services, Graph) are the Map's surface; Scope and Creds stay.

---

## 1. What it is, and where it attaches

The Map is the lens that answers "what is out there, and what do I know about
it?". Today that is three trees over the same hosts (Site map, Services, Graph)
and two lists (Scope, Credentials). The Map is **one tree and one card**:

- the **tree** (view `surface`): host, then service (port and protocol), then
  the path tree of an HTTP(S) service; each row says what it is, how much
  traffic it has seen, the mix of answers, and whether a finding sits on it;
- the **card**: everything HEXE knows about the selected row, as titled
  sections of rows that are either nodes (drill in) or actions (run through
  the ordinary scope-confirm and argv-review path), plus a preview of the
  selected request.

It attaches as the **Map lens** (`lens.map`, rail row `Map` with the host count,
navigation menu `m`, Space menu Go `m`). The lens opens `ToolId::Target`; **no
tool, config key or keymap context is renamed** (CLAUDE.md, Lens shell). Under
the lens shell the views `sitemap`, `services` and `graph` stop being views;
their palette actions (`target.show_site_map`, `target.show_services`,
`target.show_graph`) remain as **aliases that open `surface`** (`show graph`
also moves focus to the card), so no chord or palette habit breaks.

What the Map replaces, pane by pane:

| Today (Target) | In the Map |
|---|---|
| Site map tree (`[sitemap]`) | the path part of the tree |
| Services tree (`[services]`) and its Details pane | host and service rows; the card |
| Site map's Contents, Request and Response panes (the deck) | the card's Requests section, the preview, the opened exchange |
| Graph view (M9b, wide form M9c) | the card, its drill-in and breadcrumb |
| Discovered-URL table (L6, `[service_urls]`) | stays, reached from a service card's `URLs` row |
| Scope list, Credentials list | stay, as the views `scope` and `creds` |

## 2. Views and the context line

Views on the context line (L7), in this order: `surface` (tree and card),
`scope` (the rule list as it is today, frameless), `creds` (the credential list
as it is today). The title ` Map ▾` shows here only without a rail.

```
 ◆ acme   │ surface  scope 2  creds 1   / filter…     in scope  hide:404  hide:static   3 hosts
```

- **Counts sit next to the names** (L7 rules for a padded view item): `scope 2`
  = enabled rules (`scope` with no count when there are none), `creds 1` =
  stored credentials (`creds` alone when none, or `creds –` when the keychain is
  unavailable, with the reason in that view). `surface` carries no count; the
  right side's count is the tree's: `3 hosts`.
- **Right side**, left to right: the quick filters (chips) then the count.
  Chips: `in scope`, `hide:404`, `hide:static` (all three exist today as
  `target.filter.*` actions), and `clear` while any filter is active. The
  services state chips (`open`, `closed`, `filtered`) stay **palette-only**
  (`target.services.filter.*`); they were a services-pane idiom and would
  crowd the line.
- **Count** is hosts (`3 hosts`); with a filter that hides some, `2 of 3 hosts`;
  ` hosts` is the first piece to give way (like ` flows`), then the number
  alone stays. The count never drops.
- **Give-way** is the L7 order: the ` hosts` suffix; the view switcher
  collapses to the active view (a menu on click); gaps narrow; chips from the
  right (`hide:static`, `hide:404`, `in scope`; `clear` last of the chips);
  the idle prompt `/ filter…`; the filter text is cut with `…` (never under 10
  cells) before the chip and the count are the last two things left.
- **Hit targets** (each is a palette action): title ` Map ▾` → navigation menu; view
  item → `target.show_*` (`surface` = `target.show_site_map`, `scope` =
  `target.show_scope`, `creds` = `target.show_credentials`); a collapsed
  switcher → `shell.view_menu`; a chip → its filter toggle; the prompt →
  `nav.search`; the count: plain text.
- `in scope` with no enabled include rule changes nothing on screen, so it
  toasts `No scope rules · every item stays` (existing T14 copy).
- **Under 100 cells** the line is the same single row (mock 11): chip, views,
  prompt, chips, count.

The card column has its own context line (section 8). In the opened exchange
and under 100 cells with a peek, see sections 10 and 11.

## 3. The tree

### 3.1 Hierarchy

`host` → `service` → (HTTP or HTTPS only) `path tree`.

- **Host row.** One row per host. A host is the **join** of an asset host (nmap
  or an import; addresses, validated names) and a traffic host (what history
  calls `host`): they are one row when the traffic host equals an asset host's
  address or **validated** name (the rule of `target.md` §15.5: an unvalidated
  PTR name never joins and never labels). A host seen only in traffic
  (`cdn.acme.test`) or only in a scan is still a row.
  Label: the host's best name (`actions::target_name`: the host's best
  validated name, else its first address, the same spelling the tools use),
  bold. Detail: the address (`192.0.2.10`), `+N` for more addresses, `· down`
  in `warn` when the asset state is not `up`.
- **Service row** under its host: `port name` (`443 https`, `22 ssh`,
  `53/udp dns`; `/tcp` is implied and not drawn), then product and version.
  A service of a traffic-only host is synthesised from the traffic
  (`443 https` from the origin's scheme; no product). A service whose HTTP
  scheme appears with both `http` and `https` on one port is **one** row (rows
  are by port); the scheme is a per-request fact in the card.
- **Path rows** only under an HTTP or HTTPS service: the path tree
  `hexe_core::sitemap` builds today per origin (query strings never make
  nodes; params become `?name` detail). Other services are leaves.
- **`/`** (requests to the bare root) is the first path row, label `/`.

Indent is 2 cells per level (host arrow at cell 3, service arrow at 5, first
path level at 7; a leaf aligns its label with where an arrow's label would
start), capped at a third of the tree's width; deeper levels stop indenting and
show their depth as part of the label truncation rules (section 3.4). The first
path level (a direct child of the service) is drawn with a leading `/`
(`/account`, `/api/v1`); deeper segments are drawn bare (`cart`, `users`,
`42`), as in mocks 9 to 12.

### 3.2 Compact folders

A **chain of single-child folders collapses into one row** (`/api/v1` for
`api` then `v1`). A node joins a chain only while it has exactly one child, no
requests of its own (`own == 0`), no finding, and is not a service or host. A
chain **unfolds by itself** as soon as an intermediate node earns a row (a
request of its own arrives, a finding is attached, a second child appears). The
merged row stands for its deepest node: the card, expansion memory and
selection key are the deepest node's; `→`/`←` on it expand and collapse the
whole chain. The label is the segments joined with `/`; it keeps the leading
`/` of its first segment.

### 3.3 Row anatomy

```
col 0   1   2   3      arrow col                      label                     right block (16)
 ▸      ●       ▼      (arrow, then a space)          443 https  nginx 1.24.0   23 ▄▄▄▄▄▄ HIGH
marker  scope   gap
```

| Cells | Part | Style |
|---|---|---|
| 0 | selection marker `▸` | focused tree: `accent` bold on the `selection` band; unfocused: `text_muted`, no band in 16 colours and `none` (L6) |
| 1 | scope marker (section 3.6) | `text_muted` |
| 2 | gap | |
| 3 + 2·depth | arrow `▼` expanded, `▶` collapsed, blank for a leaf, then one space | `text_muted`; a click toggles |
| label | host bold; service, path `text` | an out-of-scope host (and its rows, while marks show) `text_muted` |
| detail | after two blank cells | `text_muted` |
| right block | `Req`, `Status`, `Sev.` (section 3.5) | below |

**Detail text by row kind** (`text_muted`, cut with `…` first when the row is
short; the label is never cut before it):

| Row | Detail |
|---|---|
| host, expanded | the address, `+N` |
| host, **collapsed** | the address, then its **open ports inline**: names when at most three and they fit (`22 ssh · 80 http · 443 https`), else numbers (`22 80 443 8080 +3`) |
| host with one traffic-only service | `443 https` (mock 9, `cdn.acme.test`) |
| service | product and version (`nginx 1.24.0`), the redirect note (`redirects to 443`, from a 301/302 to the same host's other port), `· not browsed` when an HTTP service has no request yet, `filtered` or `closed` when the state is not `open` (state in `warn` for `filtered`), `not in last scan` (the existing copy) |
| path, requested | its methods in the order `GET HEAD POST PUT PATCH DELETE OPTIONS`, then others as `+M`; then `?name ?name` for query parameter names (at most 3, then `+N`) |
| path, **unseen** | `unseen · <source> <status>` (section 3.7) |
| folder of static files only (`all_static` over its subtree) | `N files`; it starts collapsed and shows `▶` (mock 9 draws none; it has children, so it gets an arrow) |

### 3.4 Columns, widths and give-way

The right block is fixed, right-aligned in the tree column, with one free cell
at the very right edge:

```
Req(3)  1  Status(6)  1  Sev.(4)   free(1)     = 15 cells + 1
```

- **`Req`** is the number of requests at or below the row, right-aligned in 3
  cells. When any host total reaches 1 000 the column is **4 cells for the whole
  tree** (derived from the largest root total, so it never changes while
  scrolling): `1234`; from 10 000 `12k` ... `999k`; from 1 000 000 `1.0M` ...
  `9.9M`; then `10M+`. The card always shows the exact number (or `N+`). A row
  with no requests (an unseen path, a service never browsed) draws nothing in
  `Req` or `Status`.
- **`Status`** is section 3.5; **`Sev.`** is section 3.5.
- **Label area** = tree width − 1 (free) − block − 1 (gap before the block).
  When the minimap is drawn (section 3.8) the block and gap move left by 2.
- **A row never has less than 36 cells of label area.** Columns drop **as
  whole columns** (header and cells) when the area would go below 36:
  **`Status` first, then `Req`, then `Sev.`**. (`Sev.` is last because it
  carries the finding signal; `Req` before it because the card has the exact
  number.)

| Terminal width | Level | Rail | Tree column | Card column | Label area (no minimap) | Right block |
|---|---|---|---|---|---|---|
| 60 | one column (tree) | no | 60 | peek or opened card | 43 | all |
| 80 | one column | no | 80 | peek or opened card | 63 (61 with minimap) | all |
| 99 | one column | no | 99 | peek or opened card | 82 | all |
| 100 | tree │ card | no | 56 | 43 | 39 | all |
| 120 | tree │ card | no | 57 | 62 | 40 | all |
| 149 | tree │ card | no | 71 | 77 | 54 | all |
| 150 | rail │ tree │ card | 17 + 1 | 62 | 69 | 45 | all |
| 160 | rail │ tree │ card | 17 + 1 | 62 | 79 | 45 | all |
| 200 | rail │ tree │ card | 17 + 1 | 62 | 119 | 45 | all |

The tree/card widths are Traffic's list/exchange widths (`shell.md` L3: list
`max(56, ⌊0.48·W⌋)` in two columns, 62 in three) so a lens switch does not move
the separator. The separator is the splitter (`HitTarget::PaneGutter`,
`[layout.target]`, `Shift+F11` family): dragging clamps the tree to at least
44 and the card to at least 36. At the **minimum tree width 44** only `Sev.`
survives (label area 38). With a 4-cell `Req` the thresholds each move up by 1.
The tree never needs to drop a column at any default width above.

**Truncation inside a row:** detail first (`…`), then the label (`…`, never
under 12 cells), then the arrow indent stops growing. Labels and details are
untrusted text: every cell goes through the escape model (`target.md` §15.5);
a hostile 300-cell name is cut, never wraps.

**Header row** (the context line is the pane header; the tree has no rule): a
column-header row sits directly under the context line, on `bg`, `text_muted`:
`Host, service, path` at cell 2 and `Req Status Sev.` over the block, exactly
as in the mocks. It is chrome row 1 (the tree body starts on row 2 of the
column; at 80×24 that is 21 tree rows above the status line).

### 3.5 `Status` and `Sev.`

**`Status`**: 6 cells of `▄`, one **status class per cell**, left to right
`2xx` `3xx` `4xx` `5xx` (only classes present), proportional to the subtree's
requests, **at least one cell per present class**. Allocation (deterministic):
`cells = max(1, round(6·n/N))` for each present class; while the sum exceeds 6,
take a cell from the class with the most cells (ties: the later class); while
it is under 6, give one to the largest. Mock 9's `shop.acme.test` (16/1/5/1 of
23) is therefore `3·1·1·1`; `cart` (3/0/1/0) is `4·2`. 1xx and "no response"
(failed, dropped, in flight) count with `2xx` (neutral): they are not an answer
class.

| Class | truecolor / 256 | 16 colours | `none` and plain-glyph mode |
|---|---|---|---|
| 2xx | `border` | bright black | n/a |
| 3xx | `info` | cyan | n/a |
| 4xx | `warn` | yellow | n/a |
| 5xx | `danger` | red | n/a |

Neutral when fine, coloured when not (brief). **Non-colour cue** (`shell.md`
L15 fallback): with `[ui] color = "none"` or `[ui] glyphs = "plain"` the cell
shows the **worst class as text** (`5xx`, `4xx`, `3xx`) left-aligned in the 6
cells, and stays blank when everything is 2xx. The bar's class order is the
second cue in 16 colours.

**`Sev.`**: the existing 4-cell severity badge (`theme.severity`: `CRIT`,
`HIGH`, `MED `, `LOW `, `INFO`; the colour is a second cue, the word is the
first). It shows on the **node that owns the finding**, and on an **ancestor
only while that ancestor is collapsed** (then it shows the worst severity of
its subtree). The moment a parent is expanded the badge leaves it and sits on
the owner row(s): a badge never appears twice on one visible path. Findings
that cannot be placed on a path or service (section 15 gap G6) sit on the host.

### 3.6 Scope markers

The marker lives in cell 1. It shows **only while at least one include rule is
enabled** (with none, nothing is "in scope" and a dot would claim a state
`target.md` §15.2 already refuses to claim); the `in scope` chip toasts then.

| Glyph | Meaning | Plain fallback | Colour |
|---|---|---|---|
| `●` | in scope | `*` | `text_muted` |
| `○` | partly: not itself, but something below it is | `o` | `text_muted` |
| `×` | excluded by an exclude rule | `x` | `text_muted` (the row's label also draws `text_muted`) |
| (none) | out of scope; the label draws `text_muted` | | |

**Inheritance.** A host always carries its own marker when it has one. A
service or path shows a marker **only when its scope differs from its
parent's** (an in-scope child of an out-of-scope host `●`; an excluded child of
an in-scope host `×`; a service inside an in-scope host shows none). So a fully
in-scope host reads as one `●`, not a dot on every row. An out-of-scope host
(and everything below it that has no marker of its own) draws in `text_muted`.
The marker's colour is `text_muted` per the brief's token map (today's Target
draws it `ok`; the Map follows the brief). Its **text** twin is the context
line's `in scope` and the card's `Scope` row, so no state is colour-only.

### 3.7 Unseen rows

An endpoint a tool discovered that has no request yet (an `ffuf` hit stored as
a discovered URL, `hexe_core::assets` `DiscoveredUrl`, and the existing
`SiteMap::discover` path for it) draws its **label and detail in
`text_disabled`** with the detail `unseen · <source> <status>` (`unseen ·
ffuf 403`). The word `unseen` is the non-colour cue. `<source>` is the tool
that stored it (`ffuf`; an ffuf report import reads `ffuf import`); the status
is the tool's recorded status. An unseen row has no `Req`, `Status` or
`Sev.` cell (a finding on it would be a request-less finding and sits on its
parent). It is a full row: selectable, a card (Facts, Next), `a`/`e` scope
actions apply; its Requests section reads `no requests yet`. When a request to
it is later seen (`SiteMap::insert` counts it), the row turns requested in
place. A link found by reading a page (`unseen · link`) is **not** built (gap
G5, open question 3).

### 3.8 Minimap

When the tree is clipped (more visible rows than the viewport) the **last
column** is the minimap (shared helper with Traffic's, `shell.md` L8): each
cell is `▀`, fg = the upper slice, bg = the lower slice; a slice is the visible
(flattened, currently expanded) rows it stands for. **Its ticks mark rows
that carry a `Sev.` badge** (including a collapsed ancestor's rolled-up one):
`danger` for `CRIT`/`HIGH`, `warn` for `MED`; every other slice is `text_muted`
inside the viewport and `border` outside it. (Traffic's minimap marks status
classes; the Map's marks findings, per the brief.) 16 colours: inside the
viewport `text`, outside `border`, ticks keep their colours (`shell.md` L8
low-colour rules). `none`: not drawn. It costs 2 cells (a gap and itself):
mock 11 draws it in the last column with two blank cells before it. **A
minimap cell is a control:** a click scrolls the tree so the cell's middle row
sits mid-view, selection unchanged (the Traffic rule). Hover region per cell.

### 3.9 Selection, expansion, memory

- Selection and expansion are remembered by **node key** (`(host-key, port,
  path)`, deepest node for a merged chain), not by row index, so they survive a
  rebuild, a filter change, a rescope and a live insert. A selected row that
  disappears (deleted history, a filter) falls to the nearest visible row
  above, then below. Session memory only (nothing on disk; a project switch
  resets).
- **First open** (nothing remembered): in-scope hosts expand to their services
  and path folders, while the visible tree stays under 60 rows (deeper levels
  stay collapsed), the rest collapsed; with no include rule only the host with
  the most requests expands. The first selected row is the first host.
- `*` expands everything below the selected row (at most 20 000 rows; a toast
  says when it stops short, as today). A folder with more than **2 000**
  children shows its first 2 000 and a last row `… N more · filter to narrow`
  (`text_muted`); the flattened tree is capped at 50 000 rows with the same
  kind of row.
- **Filter** (`nav.search`): case-insensitive words, all must match, against a
  row's label **and** detail (host name, address, port, `port/proto`, service
  name, product, version, OS of a host, path, methods, `?param`); `name:http`
  (or `service:`) keeps services whose name starts with `http`. A match shows
  with every row above it (ancestors expand automatically) and everything below
  it, the Site map rule. The filter is a view filter: it never changes the
  stored data and never changes `Req` or `Status`. Chips and the filter combine
  with AND. Enter keeps the text; `Esc` restores what the field opened with;
  blur keeps it (`target.md` §3.4).

### 3.10 Tree states (copy)

| Situation | Copy (centred in the tree area; `Headline` bold) |
|---|---|
| nothing known (no history, no scan) | `No hosts yet` / `Browse through {proxy.listener}` / `or import an nmap scan with {target.services.import}` / `Hosts, services and paths appear here` |
| first build running | `Loading the map…` |
| build failed | `Map unavailable` / the error, worded / `{target.rebuild} try again` (palette: Rebuild site map) |
| filter matches nothing | `No matching rows` / `N hosts hidden by the filter` / `{nav.search} edit · {target.filter.clear} clear filters` |
| scope chip on, nothing in scope | `Nothing is in scope` / `Add a rule: {target.scope.include}` |
| map full (200 000 nodes or the label budget) | last row `Map full · showing the first 200 000 items` (`warn`) |
| no assets store (no project) | hosts from traffic only; no message |
| a host only scanned, never browsed | its HTTP services read `· not browsed` |
| assets read failed | the traffic part still shows; context line chip `scan data unavailable` (`warn`), `{target.rebuild}` retries |

`{proxy.listener}` is the existing placeholder for the listener address
(`127.0.0.1:8080`); at 80×24 the line breaks before it exactly as `target.md`
§3.5 does today.

### 3.11 Method rows (EG5, `entity-graph.md` P2, answer `expand`)

A path whose **own** requests (or whose requests plus a tool's discovered URL)
used **two or more methods** gets an arrow and opens into **one row per
method**, two cells deeper. A path with one method is exactly as before (no
arrow, the method as detail), and the first open never opens a leaf's method
rows. A **folder** with such requests of its own (P2: "a path with two or
more methods") lists its method rows **before** its child paths, at the same
depth; the first open, which opens folders, shows them with the folder.
The path row keeps its sums (`Req`, `Status`, `Sev.`, detail `GET PUT
DELETE`); a method row shows its own rows: their count, their status mix and
the worst finding whose request used that method. A method a tool found and
no request used reads `unseen · <tool> <status>` in `text_disabled` (the world
keys a discovered URL under `GET`), never as a method in the path's detail.

```text
 Host, service, path                          Req Status Sev.
         ▼ 42  GET PUT DELETE                   3 ▄▄▄▄▄▄
             GET                                1 ▄▄▄▄▄▄
             PUT                                1 ▄▄▄▄▄▄ MED
             DELETE                             1 ▄▄▄▄▄▄
```

- **Order:** `GET HEAD POST PUT PATCH DELETE OPTIONS`, then every other method
  alphabetically by its bytes (`OTHER` among them).
- **Bounds:** a method is bucketed as the world buckets it (a valid token of at
  most 16 bytes, case kept, else `OTHER`); the seven standard methods are
  always kept apart, at most 16 others, later ones count under `OTHER`.
- **Keys and mouse:** a method row is a tree row (`Row` hit target); `→`/`←`,
  the arrow click, a double click and `*` open and close the path as any
  folder; `←` on a method row goes to its path; a double click on a method
  row opens its card (a leaf). No new action or key.
- **What it hands on:** the selection is the path plus the method
  (`PathAt::method`); Show in Traffic and the pivot's "requests under" add
  `method:<M>` (not for `OTHER`), so the row's count is what opens; Send to
  Recast / Ritual take the newest request with that method. The card asks
  the world for the **method's own endpoint** (`endpoint:<M> <origin><path>`,
  EG5 §7.6); the pivot's graph node stays the path's until the pivot popup
  switches to entity refs.
- **Chips:** `hide:404` / `hide:static` hide a method row as they hide a
  path, when **every** one of its rows is a 404 / a static asset (an unseen
  row has none and stays); a path whose method rows are all hidden is hidden
  as a path is. The path row's `Req`, `Status` and detail keep counting every
  row (today's rule: a shown row sums what is under it, hidden or not).
- **Case:** a method is kept as sent (`get` is its own row). Show in Traffic
  from a method row whose method has a lower-case letter must hand it on as
  `method:=get`, which the Logger reads exactly; a typed `method:get` still
  reads `GET`. *(EG5 D2: the Logger reads `method:=…`; the writer,
  `HistoryFilter::logger_text` in `graph/pivot.rs`, still writes
  `method:get` and is owed a one-line change.)*
- Compact folders never swallow a method row; the classic shell's Site map
  is unchanged.

## 4. Keys and mouse for the tree

Existing Target keys stay. A new keymap context **`[map_tree]`** sits innermost
for the tree under the lens (it inherits `[sitemap]`, `[services]` and `[list]`;
a user's rebinds of the old contexts keep working), and `[map_card]` for the
card. New action ids are provisional (section 17, `keybindings.md` §3.11).

| Capability | Action (existing unless marked new) | Keyboard (as built) | Mouse |
|---|---|---|---|
| move | `nav.up`/`down`, page, home/end | arrows, `j k`, PgUp/PgDn, Home/End | click a row; wheel scrolls without moving the selection |
| expand / first child | `target.expand` | `→`, `l` | click `▶` |
| collapse / parent | `target.collapse` | `←`, `h` | click `▼` |
| expand all below | `target.expand_all` | `*` | menu |
| toggle | n/a | n/a | **double-click a row** |
| **open** | `nav.confirm` | `Enter` | n/a |
| peek the card (under 100); focus the card (100+) | **new** `map.peek` | `v` (confirmed) | click the peek hint |
| these requests in Traffic | **new** `map.show_in_traffic` | the mocks suggest `t`; chord on the §3.11 table | menu row, card Next row |
| include / exclude / undo scope | `target.scope.include` / `.exclude` / `.undo` (hosts and services use `.include_host` / `.exclude_host`, resolved by node kind: one key, the existing ids) | `a` `e` `u` | menu |
| run a tool on a service | `target.run_action` | `r` (opens `Run ▸` for the service) | menu; card Next rows |
| scan with nmap / import a scan | `target.services.scan`, `target.services.import` | `n`, `i` | menu |
| pivot | `graph.pivot_open` | `.` | right-click |
| filter | `nav.search`, `target.filter.clear` | `/`, `x` | click the prompt |
| show a URL's discovered table | `target.urls.open` | `Enter` on the card's `URLs` row | click it |
| layout | `layout.pane_grow/shrink`, `split_toggle` | `Shift+F11` family | drag the separator |

**`Enter` opens; it no longer toggles.** The Site map and Services trees use
`Enter` to toggle expansion today. In the lens Map `Enter` is "open" (the
mock's hint is `Enter open`, and it is what Traffic does): at 100+ cells it
moves focus to the card, under 100 it opens the whole card. Expansion is
`→ ←`, the arrow click, the double click and `*`. This changes a Target key's
meaning under the lens only; it is open question 1.

**Right-click and the context menu** on a row: the pivot section first
(`graph.pivot_open`'s rows, loaded off-thread with a muted `loading…` row, as
built in M9b), then **Scope** (Include, Exclude, Remove from scope (asks),
Undo scope change), **Run ▸** (a service: its matching actions, disabled rows
with their reason, `! intrusive` kept; exactly `RunRows::group`), **Show in
Traffic**, **Copy** (address, host:port, URL, name: the existing rule that
copies the address, the tool name and never a PTR name), **Expand / Collapse**,
**Show discovered URLs** (an HTTP service, or any service once it has URLs:
ST0.d). Everything in the menu is an
`Action` and in the palette.

**Mark rows (L22).** The Map's tree does **not** take marks in v1: the mode row
reads `this list has no marks` (disabled). Marks are for lists of the same kind
of object (requests, recast items, scan tasks); a tree of mixed host, service
and path rows has no single "act on N" verb set. The card's `Requests` section
is a list of requests and **does** take marks later (a follow-up; its actions
would be the Traffic set of L22). Until then the Map is in the "any other list
refuses" case, with the existing copy.

## 5. Status line (L12)

- **Left.** With a rail: `Map › shop.acme.test:443/api/v1/cart` (lens in bold
  accent; the node's full key, the path cut from the **left** with `…/` when
  long, the host never cut). Without a rail: the node's short label (`cart`,
  `445 smb`, `shop.acme.test`; mocks 10 to 12). A selected unseen row reads
  `…/debug · unseen`. A view other than `surface`: `Scope › 2 rules`, `Creds`.
  In an opened card: `Card › cart`.
- **Middle:** `│ Intercept off` / `Intercept on · N pending` (never drops).
- **Right: the hints, per pane** (key from the live keymap, verb lowercase, the
  first deliverable chord; L12 give-way: the pane's primary action drops last,
  `^Q quit` takes leftover room, a hint is never a bare key):

| Pane | Hints in order (action → verb) |
|---|---|
| tree | `nav.confirm` open · `target.scope.include` include · `target.scope.exclude` exclude · `target.run_action` run · `map.show_in_traffic` traffic · `graph.pivot_open` pivot · `nav.search` filter · `map.peek` peek |
| tree, a batch running (ST0.d) | `target.services.stop_batch` **stop batch** first, then the tree's hints |
| tree, a service with a finding source (ST0.d) | the tree's hints with `findings.create_from` finding after `run` |
| tree, peek open (under 100) | `map.peek` **close peek** (kept, like `v close peek`) · `nav.confirm` open · `target.run_action` run |
| card | `nav.confirm` **follows the selected row**: `run` on a Next row, `why` on a disabled one, `open` on a node, request, finding, `+N more` or URLs row, `retry` on the error state · `map.reveal_value` reveal (on a masked row, once bound) · `nav.cancel` back · `map.show_in_traffic` traffic · `graph.pivot_open` pivot |
| preview pane | `nav.confirm` open exchange · `nav.cancel` back · `view.raw` raw |
| `scope`, `creds` | as built (their own contexts) |

  The pinned tail `^P palette · Space menu` is unchanged. At 80 columns the line
  reads (keys per the live keymap) `Enter open · v peek · a include · r run ·
  Space menu` (mock 11, with `v` for `p`).
- A toast replaces the hints, as everywhere.

## 6. Space menu and navigation menu

**Navigation menu (` Go to `, L20).** The Map row (`m`) shows the host count
(`–` before the first count, `0` in `text_disabled`). **No Map-specific rows
are added.** The tools Recast, Ritual, Transmuter, Scry remain in the right
column as built. The views are reached by the context line and palette
(`Show site map` / `Show scope rules` / `Show credentials`).

**Space menu (L11, L24).** Go `m` is Map with the host count. The **Act on**
group follows the selection kind (the U6 rule: a verb the selection's menu does
not offer is disabled with its reason):

| Selection | Act on rows (actions; letters stay as the `[leader]` map has them, and the Map rows below take **provisional letters the user decides**, `keybindings.md` §3.11) |
|---|---|
| endpoint with requests | recast (`recast.send_to`, on the card's selected request, else the newest), ritual, scan points, compare, transmute, copy as, make finding: the existing rows, acting on that request |
| host, service, endpoint (always) | Include in scope, Exclude from scope, Run ▸ (`target.run_action`, services), Requests in Traffic (`map.show_in_traffic`), Pivot (`graph.pivot_open`, Find group `.` as built) |
| unseen row | the scope rows and Run; the request verbs read `needs a request` |
| a host | request verbs read `not for a host`; a service `not for a service` |

The Act group has at most six rows (L11): for a host, service or unseen row it
shows the five Map rows above (Include, Exclude, Run, Requests in Traffic,
Pivot) and the request verbs are not drawn (they are listed disabled only for
an endpoint without a request). The menu's `Act on <selection>` title names the
node (`Act on /api/v1/cart`, `Act on 445 smb`).

## 7. The card

The card is the **graph view of the selected node** (`hexe_core::graph`),
drawn as titled sections. It shows the **standing node**: the tree's selected
row, or, after a drill-in to a node that is not in the tree, that node (section
9). It is a read view; its rows are nodes or actions.

### 7.1 Anatomy

```
 /api/v1/cart                          endpoint · shop.acme.test:443 · in scope     <- the card's context line
─ Requests 4 ────────────────────────────────────────────────────────────────────  <- a section rule, `border`
 #11  POST  201   193 B  proxy
 ...
─ Next ───────────────────────────────────────────────────────────────────────────
 ...
─ #23 · recast · 13:46:10 ──────────────── 194 B · 4 ms   brief  raw ─             <- the preview rule (L18)
```

- **Context line.** The node's title on the left (`text` bold, truncated with
  `…` last, never under 8 cells), `kind · where · scope` right-aligned
  (`text_muted`; the scope word `in scope` / `out of scope` / `excluded` /
  `partly in scope`; with no enabled include rule the scope word is omitted).
  `where` is the origin or host the node sits on (`shop.acme.test:443`); it is
  **not drawn when the title already contains it** (mock 12: `445 smb on
  fs01.corp.acme.test ... service · in scope`). Give-way: `where`, then the scope
  word, then the kind; the title is last.
- **Section rules** use the pane-rule vocabulary of L5 (`─ Title N ─` in
  `border`, title `text`, count `text_muted`, no `━` since a section is not a
  pane; a section header is not focusable). The count is the bounded count
  (`N+`, see 7.4). **A section with nothing in it is not drawn.**
- **Rows.** Content starts one cell in. A row is a **node** (a name, a muted
  detail, a bounded count where it summarises) or an **action** (its label, a
  muted note). The selected row carries `▸` (`accent` + `selection` band while
  the card has focus; `text_muted` and no band otherwise; L6). Fact rows are
  label (12-cell `text_muted` column) and value; they are not selectable.
- Text is untrusted (`target.md` §15.5): escape model, wrap with a hanging
  indent at the label column up to 3 rows, then `…`.

### 7.2 Sections by node kind

Sections come from the existing graph layer (neighbour groups by `EdgeKind`,
`PivotGroup::{Send, Scan, Orchestrate}` as Next, enrichment) plus the asset
rows; items marked **(gap)** need the additions of section 15.

**Host** (mock 10): `Facts`, `Services N`, `Findings N`, `Credentials N`, `Next`,
`Imports N`.
- *Facts* (fact rows): `Address` (all addresses), `Names` (validated first, with
  the source: `shop.acme.test certificate`; an unvalidated name `! name ptr ·
  unverified` in `warn`), `OS` (`Linux 5.0 - 6.2  nmap guess`, accuracy), `Seen`
  (`Nov 17 10:02 to Nov 18 13:52 UTC`), `Scope` (**the reason**, not the state
  the context line already says: `rule *.acme.test`; out of scope `no rule
  includes it · tools ask first`; excluded `rule <text> · tools never run`
  (gap G8)), `State` only when not `up`, `Notes` when set.
- *Services*: one row per service: `port  name  product version`, with `· N
  requests` and the `Sev.` badge for an HTTP service with traffic; `Enter`
  drills into the service (the tree selection follows).
- *Findings*: `SEV  title` rows (`Enter` opens the finding in the Findings
  lens), *Credentials*: `label  kind  who` rows (credentials whose host hint
  names this host; `Enter` re-centres on the credential node).
- *Next*: section 7.3. *Imports*: `file  date · 1 new service` rows (the
  existing import records; the selected row shows its command line cut to
  the pane under it). [UA2, MAP-03] `Enter` (or a second click) unfolds the
  whole command, wrapped, at most 4 lines (the last cut with `…`), or
  `no command recorded in this file`; `Enter` again folds it. The footer
  says `Enter more` / `Enter fold` on an import row. The card scrolls so
  the unfolded lines stay in view.
- *Traffic-only host* (QA-2263): `Services N` lists the services the tree
  synthesised from its traffic, `443  https  not scanned · N requests`, each
  drilling in like a scanned one.

**Service** (mock 12, compact): `Facts` (Product, Version, TLS, Banner extras,
tool results such as SMB signing, scripts count; the existing detail data of
`target.md` §15.4), `URLs N` (HTTP only: `412 found · 3 new`, `Enter` opens the
discovered-URL table), `Findings N`, `Credentials N`, `Jobs N` (`#9 nxc: smb
enumeration  Nov 17 10:30 · done`, `Enter` opens that job in Jobs, selected
with its Output shown; F4), `Next`, `Seen`.
Credentials are host-level today (gap G11); they show with a muted `on host`
until a service-level result exists.

**Endpoint** (mock 9): `Requests N`, `Params N`, `Cookies N`, `Findings N`,
`Next`.
- *Requests*: `#id  METHOD  status  size  source` rows, newest last, up to 25
  (`+N more · map.show_in_traffic` opens all in Traffic). A Recast attempt
  shows the params that changed against its parent (`qty -3`; gap G12). The
  selected request is the one previewed (7.5). The method column folds when
  every shown row has the same method (a muted crumb in the rule: `Requests 4 ·
  POST`).
- *Params*: `taxonomy  name  value` (`body.json.value  qty  3 values: 3 · 0 ·
  -3`), at most 24. *Cookies*: `name  value` (cut to 24 cells) `in N requests
  on this host`. *Findings*: `SEV  title  F-n  evidence #id` (the title gives
  way first; the label stays).
- **Masked values (QA-2253, fix round).** A param, cookie or change-note value
  is cut to 24 chars and drawn `••• (N)` (N its full length) when the name
  sounds secret (`hexe_core::apprentice::observer::secret_name`, the
  Apprentice observer's name list by word parts: password, pass, pwd, token,
  secret, session, sid, auth, key, csrf, jwt, …), when the value looks like a
  secret (`observer::secretish`: JWT-like, long digit runs, mixed letter/digit
  tokens of 12+, 64+ chars, `@`), and **always for a cookie**; the same for a
  generic card's param-value and JWT rows (and their crumb). The row's muted
  note says how to show it: `<map.reveal_value> reveal`, or `click reveals`
  while the action has no chord (the note is the click target); revealed rows
  stay revealed for the session (`click hides` masks again; the compact peek
  under 100 cells always draws them masked: reveal in the whole card). The raw value
  stays where it always was (the preview, the opened exchange). Credential
  rows never carry a secret.

**Unseen endpoint** (QA-2263): `Facts` (`Source  found by ffuf 200 · not
requested yet`, `Seen` the tool's first and last find, `Scope`) and `Next`
(`request it · send to Recast`: the discovered-URL table's Send to Recast,
preloaded, never sent). No card is ever blank: an answer with nothing in it
reads `Source  nothing recorded here yet`.

**Counts past a bound** (QA-2265): a section's last row is `+N more` when the
remainder is exact (the tree's count for Requests) and `more…` when the rule
says `N+`; on a tree node the Next row's `these N requests in Traffic` uses
the tree's exact count too.

**Generic kinds** (reached only by drill-in): Param, Cookie, JWT, Credential,
Session: the existing neighbour groups by `EdgeKind` (`appeared in`, `value`,
`decodes as JWT`, `same session`, ...) with their `Count`, plus Next. **Request,
Finding and Insertion-point rows never become the card's standing node:**
`Enter` on a request opens the exchange (7.5), on a finding opens it in the
Findings lens (`OpenFinding`), on an insertion point turns on insertion mode
(`insertion.toggle`) for that request.

### 7.3 Next

Next lists what the **existing `ActionRegistry` and availability probe offer
for this node** (`PivotGroup::Orchestrate`, plus Send and Scan pivots), one row
per action; it is the Run ▸ menu laid out on the card, **never a second runner**.

- **Row:** the action's label (`nmap: service scan`), a muted note: the
  service it applies to when the node is a host (`on 8080`), `intrusive` marks
  an intrusive action with `!` in `warn` before the note (`! intrusive`, the
  existing `INTRUSIVE_TAG`), the Send/Scan rows carry their count (`7 checks
  match body.json.value`).
- **Disabled with its reason** (gap G9): an action that cannot run draws
  `text_disabled` with the reason as its note: `needs nmap · not installed`,
  `needs nmap · checking…` (the tool check is still running; the card is
  asked again when it is done, QA-2979), `needs credentials`, `excluded · tools
  never run`. `Enter` or a click on it toasts the reason and runs nothing. `none`
  colour: the reason text is the cue.
- **Out of scope, not excluded (as built, U9 fix round; decided: it matches
  the rest of the app):** the row stays **runnable** and carries the muted
  note `asks first · not in scope` (words, so it reads without colour); `Enter`
  goes to the ordinary run, which asks the scope question before anything is
  queued. (The earlier `not in scope · add it first` reason is not used.)
- **Enter / click** on a row runs it through the ordinary path: `Orchestrate`
  rows via `AppRequest::OrchestrateRun` → `Target::orchestrate_with` →
  `RunRows::run_action_by_id` (prepare, scope-confirm, argv review, job), the
  Send rows as Send-to-tool (opens a tab, **sends nothing**), `scan points` via
  the insertion mode. An out-of-scope target cannot be fired without the
  existing confirm; an intrusive action keeps its destructive-default confirm.
- **Keys.** The rows show **no key** of their own: the mocks' leading `r`, `F9`,
  `^R`, `^I` were each one row's accelerator, which would be false for
  `target.run_action` (it opens the Run ▸ menu, not the first action). The
  section's rule carries the one hint instead: `─ Next · {target.run_action}
  run ▸ ─` (dropped when the rule is short), and request cards show the
  direct actions' live chords as a muted right-aligned note only when the key
  runs **exactly that row** (`{recast.send_to}` on `recast #23`, `{ritual.send_to}`
  on `ritual on qty`, `{insertion.toggle}` on `scan points on #23`,
  `{map.show_in_traffic}` on `these 4 requests in Traffic`).
- Order: Scan, Send, Orchestrate, then `these N requests in Traffic`. No
  `Next` section on a node with nothing to offer (it is not drawn).

### 7.4 Counts and bounds

All counts are the graph layer's bounded `Count`: exact below the cap, `N+`
above it (`Caps::count_cap` 500; a 100k-row param never hangs the card). Each
group shows at most `neighbor_sample` 25 rows and a last `+N more` row that
opens the full set in Traffic (requests) or Findings. Params and cookies per
request are capped at 24. The tree's `Req` is the in-memory `SiteMap` aggregate
(exact); the card never recounts it. **EG5 fix round:** the card's `Requests N`
rule, its `+N more` and the Next row `these N requests in Traffic` all count
from the one answer that lists the rows (the answer's section total), so a
live answer is never overruled by an older tree; the tree's exact `Req` only
replaces a bound it reaches (`500+` while the tree knows 612).

### 7.6 The card on the world (EG5, `entity-graph.md` P1–P6, as built)

The card asks the world read API (`EngineHandle::graph().entity_card(EntityRef)`,
answered by `EngineNotice::Entity`; it shares the card-abort slot, so a newer
request still aborts the one in flight) instead of the old store derivation.
What it asks for: the host or port of the selected row (the world joins a
host's names itself, P1, so no `also_hosts` list goes with it), the path of a
path row, and for a **method row** that method's own endpoint. The old API
stays in the tree, unused, until its deletion lane.

- **Title (P2).** A path with **one** method is that endpoint: the title reads
  `POST /api/v1/cart` (method first, never cut before the path); a path with
  several reads `/api/v1/users/42` with the kind `path`, and its card's first
  section is `Methods N` (`GET  1 request`, `DELETE  unseen · ffuf 403` in
  `text_disabled`, the worst finding's badge), `Enter` drilling into that
  method's endpoint card (the trail crumb `PUT /api/v1/users/42`). The title is
  read from the tree, so it never changes when the card lands.
- **Facts order (P1, P4, P5).** Who it is (`Address`, `Names` one row per
  name with its source, `· claimed` for PTR and certificate names, `· seen in
  traffic`; `Joined by name … (source · claimed): scan + traffic`; `Not
  tracked as a host · <reason>`), the user's `Tags` (muted, `#tag`) and `Note`
  (three lines, then `…`), the old card's facts
  in their order (`Product`, `OS`, `State`, `Source`, …), then where it came
  from: `Tech` (one item per row, `name version · where read`, `· claimed` for
  a header, three then `+N more`, an item equal to `Product` left out by the
  engine), `Seen` (`first to last UTC · N requests` except on a host), `Sources`
  (three, then `+N`), `Scope` (the reason only; no row without an enabled
  include rule; `rule <text> · tools never run` in `warn` when excluded),
  `Canary` (`N endpoints reflect a canary`). Where the spec's mocks disagree
  (P1 shows `Sources` before `Seen`, P4 after), P4's table wins.
- **Tags and Note are buttons (EG5b, `entity-graph.md` P5b).** On a host,
  service, endpoint or param card the `Tags` and `Note` rows are always drawn
  and selectable (an empty one shows a muted `click to edit` while selected);
  `Enter` or a click opens the tags dialog (`graph.tag_add`) or the note
  dialog (`graph.note_edit`) on the card's entity. They are never where a card
  starts (the first selection skips them while another row exists). The
  right-click menu ends with an `Edit` group (`Tags…`, `Note…`), and the
  palette lists `graph.tag_add`, `graph.tag_remove` and `graph.note_edit`; no
  default chord (`keybindings.md` §3.11). They are the same tags requests have
  (TAGS, `proxy-history.md` §20): one list of names, one rename. The tag shows on the open card
  through the live refresh, without reopening it.
- **Sections (P3, P4).** An endpoint's `Params` rows read `location  name
  value summary` with a right-aligned muted `+N elsewhere` (part of the row: a
  click drills to the param); a param's card has `Values`, `Same name elsewhere
  N` (`METHOD /path  location  N requests`), `Requests`, `Canary`, `Findings`,
  `Next`; a service card's `Cookies N` lists the port's cookies (`in N
  requests`; the world keeps no value, so none is shown); the endpoint's
  `Canary N` sits after `Params` (P4's table; the wide mock that shows it
  first is read as illustrative): `label  cnry_…  N hits  response  last #id`,
  the label read from the Canary tab's snapshot when the card lands; `Enter`
  opens the Canary tab (it cannot select a hit by endpoint, so only the tab
  opens). Every world value is escaped and cut at 48 cells.
- **EG5 fix round (`entity-graph.md` §10, QA-EG5-3/5/6/10).** Text: every
  card value (world and old rows) goes through the project escape model, the
  Graph view's and the editor's: a control byte reads `\x1b`, a tab `\x09`, a
  bidi or zero-width character `\u{202e}`; nothing is dropped and nothing
  turns into the card's own ` · ` separator; the 48-cell cut never splits an
  escape. Title: the meta gives way first (`where`, then the scope word, then
  the hints) with the whole title `GET /search`; the method drops only when no
  meta leaves room. Requests rows pad `#id` and the method to the section's
  widest (`#7    GET     200`, `#114  PUT     200`); a Methods row carries the
  status of its newest listed request (`GET     1 request  200`). The rule
  folds the method column (`Requests 4 · POST`) only for the whole set: an
  endpoint's own requests, a path with one method, or a list with nothing
  hidden (`GET` and `get` are two methods). `Seen` shows one time when first
  and last read the same (`Nov 27 17:01 UTC`). A cookie row reads `in 1
  request on this host`. A **folder** row (a path never requested itself,
  with requests below) has the kind `folder` and the fact `Folder  not
  requested itself · N requests below`, never `Not tracked per method` (that
  note stays for a path past the per-method cap). Live: Next rows are keyed
  by their action and target, not by the label naming the newest request, so
  a newer request never marks `recast #16` or `insertion points on #16` with
  `+`; a selected request that a live update pushes out of the newest sample
  stays in the list (after the section's last request) with the note `kept
  while selected`, so the selection and the preview stay on it; it goes at
  the next update once the selection has left it.
- **Live (P6).** A world change (`GraphChanged`, gated by `tools::live::
  RefreshGate`, deps: everything the card shows) and the old store
  invalidations re-ask the standing node **live**: nothing dims, the answer is
  parked and applied between frames, at most twice a second, never during a
  wheel burst over the card, a dialog, the filter being typed or the opened
  exchange. Lines are followed by a stable key (section + what the line stands
  for): survivors keep their order (`live::merge`), the selected line keeps
  its screen row (when the card scrolls; a card that fits stays at its top), a
  line that went away hands the selection to the nearest survivor above, then
  below. A new line carries `+` (`ok`) in the marker column until the next key
  or click or 8 s; a selected new row's note says `new`. New lines below the
  viewport show `N new ↓` (`↑` above) on the card's context line, before
  `kind · where · scope`, which give way first; the badge is a button
  (scrolls to the first new line, selection unchanged). A click resolved
  against the frame before an update acts on the line it hit (rule 3; the
  replaced generation's keys are kept for that). While the world reads
  history, `↻ reading history` shows there after 400 ms and every count of the
  card carries `+` (`Requests 12+`, `these 12+ requests in Traffic`); a failed
  live re-ask keeps the card on screen. Not held by the card (it cannot see
  them): a pressed mouse button and an open menu; the click itself is safe by
  the line keys.
- **Not built here.** Narrow give-way of single fact rows (`Sources` first,
  then `Seen`'s count, then `Tech` items) beyond the usual cut with `…`; the
  `tags unavailable` context-line state (the read API carries no overlay
  status); P5b editing. (The optional method step of the Map chapter is built:
  the example session sends GET, PUT and DELETE to `/api/v1/users/42`.)

### 7.5 Request preview and the opened exchange

With room the **lower part of the card previews the selected request** in
brief view (mock 9) so reading a request does not leave the Map.

- Shown when the card's selected row is a request (or the Requests section's
  first row on an endpoint with focus on the card is a request) and the card
  leaves **at least 7 rows** under the sections (rule + 6 content); the
  sections get their content height up to 60 % of the body, the preview the
  rest. Otherwise no preview and the sections scroll.
- It is the Traffic **peek component** (`tools/peek.rs`, `tools/brief.rs`),
  read-only, never an editable buffer (rule 2): request and response in one
  pane, one rule, split by the dashed `┄` rule; **side by side from 110 cells
  of the card's width** (200×60: card 119) per `shell.md` L17 item 2.
- **Rule (L18, the exchange header):** `#23 · recast · 13:46:10 UTC` on the
  left (`#id` bold, source `text_muted`), the response's `194 B · 4 ms` on the
  right before the view switch `brief  raw`. The request line and the status
  are **in the body** (line 1 of each message), so they are not in the rule;
  the status joins the right side only while the response's line 1 is off
  screen. The request's method and path are **not** in the rule (the mock's
  `#23 POST /api/v1/cart ... 201 Created` repeated both).
- **Views (the message role, R7.1):** the switch on the rule is `brief  raw
  decoded  hex` (`decoded` only with a response). `brief` is the glance
  above. `{view.raw}` and `{view.hex}` show both messages in that view and
  `{view.decoded}` the response decoded, drawn by the message role
  (`message-views.md` §1.4) in the same rule and parts: the focused message
  has a caret, a selection, copy and the exchange verbs; a click picks the
  message. They are the panes the opened exchange shows, so a view chosen
  there shows here too, and it stays from one previewed request to the next.
  Before, `view.hex` and `view.decoded` answered with a toast (`Enter for
  hex`).
- The preview pane takes focus by `Tab` from the card (then its rule is `━ ▸`
  in `border_focus`, the card's `▸` goes `text_muted`; exactly one cue). Arrows
  and the wheel scroll it; `Enter` (or a double click) **opens the exchange**.
- **Opened exchange** (L4): request │ response, 50/50, over the whole body
  (the tree and card are not drawn; from 150 cells the rail stays, the list
  gives way: L3). `Esc` returns to the Map with the same tree row, card row
  and preview as they were. It is Traffic's opened-exchange component fed by
  the same off-thread record load; **it does not navigate to Traffic** and does
  not touch Traffic's selection. `view.brief`/`raw`/`hex` and Cast Settings
  work as in Traffic.

## 8. The card column's context line and drill-in

- **Drill-in.** `Enter` (or a click) on a node row re-centres the Map on it:
  **if the node is in the tree** (a host, service, path or unseen row) the tree
  selection follows (ancestors expand, the row scrolls into view) and the card
  shows it; **otherwise** (a param, cookie, JWT, credential, session) the
  card's context line grows a **breadcrumb trail**.
- **Trail.** The context line's left part becomes `‹ shop.acme.test › cart ›
  qty`: the last 3 titles, the standing one in `text` bold, earlier ones
  `text_muted`, older ones collapsed into `…`; the `‹` and each crumb are hit
  targets (`map.back`, `GRAPH_CRUMB` → go to that depth). `kind · where ·
  scope` drops first when the line is short. Depth cap 32.
- **Back.** `Esc` in the card goes back one node (`map.back`, `nav.cancel`),
  forward `map.forward`; with no trail `Esc` returns focus to the tree. The
  trail keeps the saved row per depth (the Graph view's QA-1265 behaviour).
  Moving the tree's selection **resets** the trail (the tree is the authority;
  the trail exists only while the standing node is not the tree's selection).
- **Left/right** in the card are not drill keys (they would fight the tree's);
  the card has `Enter` (go) and `Esc` (back) only.

## 9. Width levels and the peek under 100 cells

| Width | Layout |
|---|---|
| 150+ | rail │ tree │ card |
| 100 to 149 | tree │ card |
| under 100 | the tree alone; `{map.peek}` toggles the card as a **peek** under it; `Enter` opens the whole card |

- **Under 100**, the peek is Traffic's one-column peek (`shell.md` L8): the
  tree keeps at least 4 rows under its header, the peek takes `min(10, rows
  available − 5 − 1)` content rows (8 at 60×16); under 3 it does not open and
  toasts `Too short for a peek`; the selected row stays on screen on open and on
  every move.
- **The peek's form is compact** (mock 12): no section rules; each section is
  a **label column of 9 cells** (`Product`, `SMB`, `Findings`, `Creds`, `Jobs`,
  `Seen`, `Next`) with its first entry on the row and further entries on the
  following rows (a long list is `+N`); `Next` flows its actions on one wrapped
  line separated by ` · ` (`! intrusive` kept). The peek's rule is the card's
  context line: `─ 445 smb on fs01.corp.acme.test ──── service · in scope ─`.
  For an endpoint the peek shows its newest request's `#id · source · time`
  rule and brief body, then the Requests, Params, Findings and Next rows as
  space allows (Findings and Next first).
- **`Enter`** under 100 opens the **whole card** over the body (full sections,
  preview if it fits); `Esc` returns to the tree, same selection and peek. At
  100 to 149 `{map.peek}` moves focus between the tree and the card (as
  Traffic's peek key does there). Crossing a level keeps the selection, the
  expansion and the focused kind of pane.
- Row budget at 80×24: row 0 context line, row 1 column header, row 23 the
  status line: **21 tree rows closed**. With the peek open (4 chrome rows: context
  line, column header, the peek's rule, status line; the compact peek has no
  dashed rule) the peek is 10 content rows, leaving **10 tree rows**. At 60×16:
  13 tree rows closed; the peek's content is `min(10, 16 − 5 − 1)` = 8 rows,
  leaving 4 tree rows (the list keeps at least 4).

## 10. Focus cues (L6)

Exactly one cue on screen. Stops in Tab order: **rail, tree, card, preview**
(the preview only while shown). Overlays unfocus everything.

| Surface | truecolor / 256 | 16 colours | `none` |
|---|---|---|---|
| tree, focused: selected row | `selection` band, `▸` bold `accent` | reverse + bold + `▸` | reverse + bold + `▸` |
| tree, unfocused: selected row | band stays, `▸` `text_muted` | no reverse, `▸` only | no reverse, `▸` only |
| card, focused: selected row | the same row cue | reverse + bold + `▸` | reverse + bold + `▸` |
| card, unfocused: its selected row | `▸` `text_muted`, no band | `▸` only | `▸` only |
| preview pane, focused | rule `━` `border_focus`, `▸ Title` bold `accent` | `━`, `▸`, bold | `━`, `▸`, bold |
| minimap, section rules, context line | never carry focus | | |

The tree's **reverse bar** is the only reverse bar on screen: when the card or
preview has focus the tree's row keeps only `▸`. The card's context line and
section rules carry no focus state.

## 11. Mouse parity (hit targets)

Every control has a recorded hit region and a palette action.

| Control | Hit target | Action |
|---|---|---|
| view title, view items, collapsed switcher, filter chips, prompt, crumbs of the card trail | `HitTarget::Button` | `shell.go_menu`, `target.show_*`, `shell.view_menu`, `target.filter.*`, `nav.search`, `map.back`/crumb |
| tree row | `HitTarget::Row{tool, pane: tree, index}` | select; double-click toggles; right-click opens the menu |
| arrow `▶ ▼` | `HitTarget::Button(TreeToggle)` | `target.expand` / `collapse` |
| minimap cell | `HitTarget::Button` | scroll (section 3.8) |
| card row (node or action) | `HitTarget::Row{tool, pane: card, index}` | select; click runs `Enter` (drill, open, run; a disabled row toasts its reason) |
| section rule | not a target | |
| `+N more` row | `Row` | open in Traffic / Findings |
| `URLs` row | `Row` | `target.urls.open` |
| preview rule's view switch, preview pane | `Button`, `pane(card, preview)` | `view.brief`/`raw`; `Enter`/double-click opens the exchange |
| tree/card separator | `HitTarget::PaneGutter{tool, boundary 0}` | drag; `Shift+F11` family; Resize panes mode |
| status-line hints | the existing hint buttons | their actions |
| wheel over the tree, card, preview | scrolls that pane; never moves a selection |

Hover uses `hovered()` (underline in 16 colours and `none`). Right-click on a
card row opens the same pivot-first menu as the tree row for that node. A click
outside an open menu closes and is swallowed.

## 12. Cost rules: what is aggregated, cached, bounded, invalidated

Nothing is aggregated, queried, joined or sorted in `render` (rule 4). `render`
draws the visible rows of a cached `Vec<Row>` and the last card.

**What exists and is reused**

- `hexe_core::sitemap::SiteMap` is already an incrementally maintained
  aggregate: per node `requests` (at or below), `own`, `StatusSet`, `MimeSet`,
  params, `not_found`, `static_rows`, `newest`, `ScopeMark`; built off-thread
  by the engine (paged, 2 000 rows a page), kept current on the UI tick from
  `HistoryAdded` (O(depth) per row), bounded (200 000 nodes, 64 deep, 32 params
  a node; discovered nodes have their own 100 000-node budget).
- The asset tables (`hosts`, `services`, `discovered_urls`) are small
  (thousands of rows) and read off-thread over the F5 indexes (`services_port`).
- The graph layer (`EngineHandle::graph()` → `EngineNotice::Graph`) is the card's
  source, bounded by `Caps`, run off-thread, answered by request id.

**What is added (section 15)**: per-class status counts and method sets on
`NodeStats` (O(1) per insert); a pure **join** of the site map with the asset
hosts and services into a `SurfaceTree` (host-key → services → path nodes; built
off-thread and re-derived only on a change below); a **severity roll-up** from
one bounded findings query; one **bulk discovered-URL read**.

**Caches and who owns them**

| Cache | Owner | Built | Invalidated by |
|---|---|---|---|
| `SiteMap` + counts | TUI view model (as `tree.rs` today) | engine build, then live inserts, debounced rows refresh 100 ms | history delete / clear (`Applied::Rebuild`: rebuild), scope change (`rescope`) |
| `SurfaceTree` join (hosts, services, unseen nodes, scope marks) | TUI view model | off-thread on open and after the events on the right | import / scan / job output ingest (assets change), discovered-URL change, scope change, history rebuild |
| severity roll-up | engine, off-thread | one query over the findings summaries (cap 5 000 findings) + a batched row lookup for their paths | findings change events, debounced 500 ms |
| visible `Vec<Row>` | TUI view model | on selection/expansion/filter change and at most every 100 ms under live traffic | any of the above; never per frame |
| card | TUI, last 32 cards keyed by `NodeId` | `EngineHandle::graph()` off-thread | a generation counter bumped by any invalidation above; stale replies dropped by request id |

**Rules.** (1) The card keeps the last answer on screen while a new one is
loading (title updates at once, body dims `text_muted` with `Loading…` on its
first row), as Traffic's preview does. (2) Filtering a large map runs on the
engine off-thread with a cancel flag like the history facets (a new filter
cancels the one in flight); the tree shows the last picture until the answer
lands. (3) Every list is capped and says so (`N+`, `+N more`, the 2 000 and 50 000
row caps of 3.9); nothing is unbounded. (4) Expanding a node costs O(its
children); `*` stops at 20 000. (5) A live insert marks the rows stale; a burst
of traffic costs one walk. (6) A hostile map (200 000 nodes, a 300-cell label)
stays within these caps and never panics.

## 13. Widths, 80×24 and 200×60 (summary of what must hold)

- **60×16:** one column; tree rows 13 closed, 4 with the peek (8 content rows); label area
  43; all three right columns; no rail; Space menu fits.
- **80×24:** one column; 21 tree rows closed (10 with the peek); mock 11's
  grid; label area 63 (61 with the minimap).
- **120×40:** tree 57 │ card 62 (mock 10); the card's preview appears when a
  request is selected and 7 rows are free.
- **160×45:** rail 18 │ tree 62 │ card 79 (mock 9).
- **200×60:** the tree stays 62; the card is 119: the preview is side by side
  (request │ response). Below 60×16 the shared too-small state.
- Every new surface is checked with `[ui] color = "none"` and in 16 colours:
  the status bar becomes text, the scope marker a glyph, the severity a word,
  the unseen row the word `unseen`.

## 14. Tokens and glyphs

Existing tokens only (brief §10 token map for the Map): tree labels `text`,
hosts bold, detail `text_muted`, arrows and scope marker `text_muted`, unseen
rows `text_disabled`, status bar `▄` as 3.5, severity `theme.severity`, card
fact labels `text_muted`, param and cookie names in the `name` role and values
in `string` (the editor's syntax roles), disabled actions `text_disabled`,
action notes `text_muted`, `!` `warn`. No new colour.

New to the glyph table (`shell.md` L15): `×` (excluded; fallback `x`); `○` and
`●` already exist (fallbacks `o`, `*`); `▄`, `▀` as L15. No emoji, no Nerd
Font icons.

## 15. Engine gaps and open points

What `docs/design/lens-shell.md` §12 needs that the code does not have, each
with what exists and a proposed bounded design. `hexe-core` additions are small,
pure and unit-testable; **nothing here is built by this doc**. IDs are referred
to above as G1 to G14.

**G1. One joined host, service, path model.** *Exists:* `SiteMap` (origins and
paths, UI-held), asset `hosts()`/`services()`, and Target's two separate trees
over them. *Missing:* a join keyed by host (an asset host's address or
validated name equals a traffic host) giving host → services → path nodes.
*Proposed:* a pure `hexe_core::surface::SurfaceTree::join(&SiteMap, &[Host],
&[Service], &[DiscoveredNode], &ScopeView)` producing keyed rows (`NodeKey`
extended by service port), O(nodes) off-thread, rebuilt only on the events of
section 12; a traffic-only host and a scan-only host are both rows; an
unvalidated name never joins.

**G2. Status mix per subtree.** *Exists:* `NodeStats.status: StatusSet` (a
bitset of classes present). *Missing:* counts, so a bar can be proportional.
*Proposed:* add `status_counts: [u32; 6]` to `NodeStats` (1xx..5xx, other),
updated in the existing `count()`; ~24 bytes a node (≤ 5 MB at the 200 000-node
cap); host and service rows sum their origin nodes at join time.

**G3. Methods per node.** *Exists:* nothing (`NodeStats` has no method).
*Missing:* the `GET POST` detail of a path row. *Proposed:* a `MethodSet`
bitset (the eight standard methods plus an `other` bit, like `StatusSet`) over
a node's **own** rows, filled in `insert`; 2 bytes a node.

**G4. Subtree aggregates and their cache.** *Exists:* `requests`, `own`,
`StatusSet`, `MimeSet`, `params`, `not_found`, `static_rows`, `newest` per node,
maintained live (section 12). *Missing:* nothing for paths; host and service
rows need the sum over their origins. *Proposed:* the sum is part of the G1 join
(an origin is `(scheme, host, port)`, a service is `(host, port)`: add the
origins that share a port); no new store, no materialised table; invalidation
as the section 12 table.

**G5. Unseen endpoints as stored nodes, and their sources.** *Exists:*
`DiscoveredUrl` rows (`service_id`, url, status, `job_id`, `import_id`) and
`SiteMap::discover` (nodes with `requests == 0`, own 100 000-node budget); the
TUI feeds `discover` only from a URL-table reply. *Missing:* a **bulk** read at
map build, and the source label (there is no `source` column; the tool is
`job_id` → the job's tool, or `import_id` → `ffuf import`). *Proposed:* one
`AssetStore::discovered_nodes(cap 100 000)` returning `(host, port, path,
status, source label)` by joining `discovered_urls` to the job and import rows
(no schema change), fed into the G1 join. **Link-discovered endpoints**
(`unseen · link`) have no producer (nothing parses pages for links); v1 names
tool sources only (open question 3).

**G6. Severity roll-up.** *Exists:* `findings` with an indexed `host` (and the
`finding_hosts` table), severity, and an `origin` (kind, `#N`) read in code by
`origin_history_id`; `OriginKind::Service` exists but no code creates it.
*Missing:* which node owns a finding (path, service, host) and a worst-severity
per subtree. *Proposed:* `FindingsStore::owners(cap 5 000)` returns `(id,
severity, host, origin ref)` in one query; the engine maps a `#N` ref to its
row's `(host, port, path)` with one batched `IN (…)` lookup; a finding with no
resolvable origin attaches to its `host`; the roll-up (worst severity per node
and ancestor) is computed in the join, refreshed on findings events debounced
500 ms.

**G7. "These requests in Traffic" (the pivot with a path).** *Exists:*
`PivotAction::FilterHistory(HistoryFilter)`, `AppRequest::ShowLoggerFilter`,
`HistoryQuery::{host, port, path_prefix, …}`. *Missing:* `HistoryFilter` has no
`path_prefix`, so a path node can only be approximated with `text`.
*Proposed:* add `path_prefix: Option<String>` to `HistoryFilter` and map it in
the Logger structured filter (the `HistoryQuery` field already exists); one new
action `map.show_in_traffic` wraps it for host, service and endpoint nodes.

**G8. Scope inheritance display.** *Exists:* `SiteMap` `ScopeMark::{In,
Partial, Out}` per node under `ScopeView` (the proxy's reading: empty scope
means everything) and `Scope::target_status` (the tools' reading, used for
hosts on Services). *Missing:* an `Excluded` mark, the name of the matching
rule, and one reading for the whole tree. *Proposed:* `ScopeMark::Excluded`
(an exclude rule matches) and `Scope::matching_rule(&UrlParts) -> Option<RuleRef>`
for the `Facts › Scope` row; the tree uses the **tools' reading for hosts and
services** and the site map's path marks below, shows nothing when no include
rule is enabled (open question 2), and applies the "only when it differs from
the parent" display rule in the view model, not the store.

**G9. Next rows disabled with a reason, and `!` intrusive.** *Exists:*
`orchestrate_pivots` offers only matching, available, in-scope actions;
`ActionEntry.blocked_reason` and `INTRUSIVE_TAG` in the Run ▸ menu.
*Missing:* a disabled `Pivot` and the action class on `OrchestrateTarget`.
*Proposed:* `Pivot.disabled: Option<String>` (reasons: `no matching service`,
`needs <tool> · not installed`, `not in scope · add it first`, `needs
credentials`) and `OrchestrateTarget.class` read from the registry by action id;
a disabled row carries no action.

**G10. Card sections per node kind.** *Exists:* `Graph::neighbors` (host:
services, requests, findings, credentials; service: host, requests; endpoint:
host and requests only), `pivots`, `enrich`, `facets`. *Missing:* host Facts and
Imports, service tool results and Jobs, endpoint Params, Cookies and Findings,
and one call that returns the whole card. *Proposed:* `Graph::card(&NodeId) ->
Card { sections: Vec<Section> }` that composes the existing neighbour groups,
the asset row's facts and the newest request's params, every part capped by
`Caps`, delivered as `GraphReply::Card`; the pivots stay a separate call.

**G11. Service-level credentials and their validity.** *Exists:* `CredRef {key,
label, hosts}` (host hint only) and nxc output ingestion (S7). *Missing:* a
credential tied to a port and a "valid · 2 shares readable" result line.
*Proposed (verify first, it may exist in the ingested job output):* show
host-level credentials on a service card with a muted `on host`; add the
validity line only if the S7 result is already stored per service.

**G12. Request-row notes (`qty -3`).** *Exists:* `parent_id` lineage and the
parsed params. *Missing:* a "changed params vs the parent" note. *Proposed:*
optional; computed for the (at most 25) shown Recast rows off-thread from the
two parsed messages, at most two names; the note is simply blank when it was
not computed.

**G13. In-Map opened exchange.** *Exists:* Traffic's opened-exchange component
(U5) and the peek, `load_history`. *Missing:* it is hosted only by Proxy/Logger.
*Proposed (TUI only):* host the same component from the Map, fed by
`load_history`; Target's deck (Contents/Request/Response) is removed.

**G14. Static-asset folding** needs `all_static` (exists) and a rule only.

### Open questions for the user (not key choices)

1. **`Enter` in the tree: open or toggle?** Today `Enter` toggles expansion; the
   mocks' status hint says `Enter open`. *Recommendation:* `Enter` opens (the
   card at 100+, the whole card under 100), exactly as in Traffic; expansion is
   `→ ←`, the arrow click, double-click and `*`. This changes a Target key's
   meaning under the lens only.
2. **Which scope reading does the dot use?** The Site map marks by the proxy's
   reading (an empty scope means everything), Services by the tools' (nothing is
   in scope without an include rule). *Recommendation:* the **tools' reading for
   hosts and services** (it is what gates `Run`), path marks below as the site
   map computes them, and **no markers at all while no include rule is enabled**.
3. **Should link-discovered endpoints (`unseen · link`) exist?** The brief's
   unseen rows say "a tool or a link". No code reads links out of pages today.
   *Recommendation:* v1 shows tool sources only (`ffuf`, `ffuf import`); a
   crawler or an HTML link extractor is a later, separate item.
4. **Closed and filtered ports in the tree.** Services lists every scanned port
   with its state; the mocks show only open ones. *Recommendation:* show `open`
   and `filtered` (the latter with a `filtered` note in `warn`), hide `closed`
   behind the palette filter `target.services.filter.closed`.
5. **Where does reading a request happen?** The doc has the preview and the
   opened exchange stay **inside the Map** (Esc returns to the same row), not
   navigate to Traffic. *Recommendation:* as written; it costs hosting the
   exchange component twice (G13) and keeps the Map's place.
6. **When does the tutorial's Map chapter join the script?** Section 18's steps
   are written but the chapter is reserved (`tour.md` §1). *Recommendation:* add
   it with U9, not before, so the steps are played by the tutorial test.

### Decided by the user (2026-11-20)

The user answered "yes to all 6": every recommendation above is now a decision.

1. `Enter` in the tree opens the card; expand and collapse are on the arrow keys, the arrow click, double-click and the expand-all action.
2. The scope dot uses the tools' reading of scope for hosts and services; no markers are drawn while no include rule is enabled.
3. Link-discovered endpoints are out of the first version; unseen rows come from tool sources only.
4. Open and filtered ports show in the tree; closed ports are hidden.
5. The opened exchange stays inside the Map.
6. The tutorial's Map chapter joins the script with U9.

## 16. Differences from mocks 9 to 12

What the shell rules and later decisions require that the mocks do not draw.
Each is a deliberate change; everything not listed is as drawn.

1. **Keys are placeholders**, not the mocks' letters: `F9`, `^R`, `^I`, `r`, `t`,
   `Enter`, `a`, `e`, `. pivot`, `/` in the Next rows and the status hints become
   `{action.id}` resolved from the live keymap. **`p peek` is `v`** (`{map.peek}`).
2. **Next rows carry no accelerator letter** (mocks 9, 10, 12 show `r`, `F9`,
   `^R`, `^I`, `t` beside single rows). `r` opens Run ▸, not the first action;
   the section rule carries `{target.run_action} run ▸` and a row shows a chord
   only when it runs exactly that row (7.3).
3. **Mock 9's preview rule** `#23 POST /api/v1/cart ── 201 Created · 194 B`
   repeats the request line and the status that sit under it. L18: `#23 ·
   recast · 13:46:10 UTC ── 194 B · 4 ms   brief  raw`; the status only while
   line 1 is off screen (7.5).
4. **Mock 10's `Facts › Scope  in scope  rule *.acme.test`** repeats the context
   line's `in scope`. The row carries the reason only (`rule *.acme.test`; out
   of scope `no rule includes it · tools ask first`).
5. **`/static  2 files`** (mocks 9, 11, 12) has no arrow though it has children;
   it draws `▶` and expands (3.3).
6. **Context-line chips:** mocks 9 and 10 show only `in scope` at widths with
   room for more, and mocks 11 and 12 show `in scope  hide:404`. The spec
   draws all three (`in scope`, `hide:404`, `hide:static`) and gives way from
   the right (2); at 80 columns that is the two in mock 11.
7. **The scope dot is `text_muted`** (brief token map) where today's Target draws
   it `ok`; `○` (partly) and `×` (excluded, new) are added so the mark survives
   `none`; a child shows a marker only when it differs from its parent (3.6).
8. **`Req` is 3 cells, growing to 4 cells for the whole tree** when any total
   reaches 1 000; the mocks have no row over 999.
9. **`Status` has a text fallback** (`5xx`, `4xx`, `3xx` worst class) under
   `none`/plain; the grids draw only `▄`.
10. **The minimap's ticks mark findings** (`danger`/`warn`), not the status
    classes Traffic's minimap marks; mock 11's all-`▀` column cannot show it.
11. **`Seen` times say `UTC`** (`Nov 17 10:02 to Nov 18 13:52 UTC`), as the other
    exchange headers do (`shell.md` L7).
12. **Mock 11/12's hint lines** read `{nav.confirm} open · {map.peek} peek …`
    and `… close peek` (kept hint) with `v`; mock 12's `r run` is
    `{target.run_action}`.
13. **Mock 9's Requests rows** show `qty 0`/`qty -3` notes; these need G12 and
    are optional, so they may be blank in the first build.
14. **The method column in `Requests`** folds into the rule when constant
    (`Requests 4 · POST`); the mock repeats `POST` on every row.
15. **`Enter` toggles nothing** (open question 1) where the Site map and
    Services trees toggled.
16. **The column-header row** exists under the context line in every mock; the
    spec fixes it as chrome row 1 (so 80×24 has 21 tree rows, not 22).
17. **The `scope 2` / `creds 1` counts** are enabled rules and stored
    credentials; `creds –` when the keychain is unavailable (not in the mocks).

## 17. Provisional action ids (also on `keybindings.md` §3.11)

New ids, no default chord chosen here: `map.peek` (suggested `v`, confirmed),
`map.show_in_traffic` (mock 9 suggests `t`), `map.back`, `map.forward`
(palette and the card's `Esc`), `map.focus_card` (palette; `Enter` opens it),
the contexts `[map_tree]` and `[map_card]` (inherit `[sitemap]`, `[services]`,
`[list]`), and the provisional Space-menu letters for the Map's Act rows
(Include, Exclude, Run, Requests in Traffic, Pivot) which the user settles with
the `[leader]` layout. Existing ids reused unchanged: `target.expand`,
`target.collapse`, `target.expand_all`, `target.scope.include`, `.exclude`,
`.undo`, `target.scope.include_host`, `.exclude_host`, `target.run_action`,
`target.services.scan`, `.import`, `target.urls.open`, `graph.pivot_open`,
`nav.search`, `target.filter.clear`, `target.show_site_map`, `target.show_scope`,
`target.show_credentials`, `lens.map`.

## 18. Build order (sub-steps of U8 and U9)

**U8, the surface tree.** (a) the pure join and its aggregates: `NodeStats`
status counts and method sets (G2, G3), `SurfaceTree::join` (G1, G4), the bulk
discovered-node read (G5), `ScopeMark::Excluded` (G8); (b) the severity
roll-up query (G6); (c) the tree view model and renderer: rows, compact folders,
detail text, the right block with its give-way, scope markers, unseen rows,
selection and expansion memory, filter, states; (d) the minimap and its click;
(e) the context line (`surface`/`scope`/`creds`, chips, count), status hints,
key contexts `[map_tree]`, mouse parity, hit regions, the `surface` alias
actions; (f) snapshots at 60×16, 80×24, 120×40, 160×45, 200×60 in truecolor,
16 colours and `none`; replaces the Site map and Services views under the lens.
**U9, the node card.** (a) `Graph::card` and `GraphReply::Card` (G10), disabled
Next rows (G9), `HistoryFilter.path_prefix` (G7); (b) the card renderer:
context line, sections per kind, rows, counts, Next, empty and error states;
(c) drill-in, back, forward, the breadcrumb trail, the tree-follows rule;
(d) the request preview (the peek component), the opened exchange hosted in
the Map (G13), `map.show_in_traffic`; (e) the compact peek under 100 and
`Enter` for the whole card; (f) the Space-menu Act rows, status line,
focus order, snapshots, the first-visit tour and the tutorial chapter data.
Replaces the Graph view and the deck panes under the lens.

## 19. As built (U8, 2026-11-20)

The surface tree is built; the card slot shows a stand-in until U9.

**Engine (`hexe-core`, pure; `hexe-tui/src/engine/surface.rs` reads).**
- G1, G4: `hexe_core::surface::SurfaceTree::join(origins, hosts, services)`
  (asset hosts in store order, then traffic-only hosts; a traffic host joins
  an asset host by address or *validated* name only; services by port, closed
  ports left out, a service synthesised from traffic when no scan reported
  it) and `add_origin` for a live insert's new origin. Path rows are not
  copied: the view walks the live `SiteMap` under each service's origins, so
  host and service totals are sums of their origin roots read at row build.
  Bounds: `MAX_HOSTS` 100 000 (`is_truncated`).
- G2, G3: `NodeStats.status_counts: [u32; 6]` (saturating) and
  `NodeStats.methods: MethodSet` (own rows), filled in `insert`.
- G5: `AssetStore::discovered_nodes(cap)`: one bounded read joining
  `discovered_urls` to `jobs.tool` (`ffuf import` for an import's row); no
  schema change. Rows that do not parse as `http(s)` URLs are skipped.
- G6: `FindingsStore::owners(cap)` (worst first, false positives left out,
  the `#N` origin of a request kind) and `SurfaceTree::place`, which keeps the
  worst severity per owning node and per ancestor, keyed by host, port and
  path (survives a map rebuild). `#N` rows are resolved in one batched
  `request_heads(ids, 0)`. **Ownership rule (QA-2221; §3.5 says "owner
  row(s)" and nothing more):** a finding owns the endpoint of **every
  request it names**: its origin's row (`Origin::history_row`: `#N`, and
  `Proxy #N` / `Logger #N` for a history row; `Recast #1` names a tab and
  `Job #4` a job, never a row) and each row its exchange evidence was copied
  from (at most 8 a finding). Each distinct endpoint shows the badge; it sits
  on the host only when none of those rows is still recorded.
- G7: `HistoryFilter.path_prefix`, the Logger's `path:/prefix` term
  (`HistoryQuery::path_prefix`), and `map.show_in_traffic`. One builder,
  `HistoryFilter::requests_under(hosts, port, path)`, makes every "requests
  under" route (Show in Traffic, the endpoint pivot, which counts with the
  same query, and the card's row in U9 through `Target::surface_filter`);
  the Map widens a path row's pivot to every traffic name it counts
  (QA-2222). The root row's node is `/` (QA-2227).
- `EngineHandle::surface_extras()` → `EngineNotice::Surface`: the discovered
  endpoints (≤ 100 000) and finding owners (≤ 5 000 placements), off the UI
  thread, asked once the lens shows the tree, again after an import, a
  finished job and 500 ms after a findings change (QA-2220; while the Map is
  hidden they are marked stale and asked when it shows; a change during a
  read asks once more after it).
- Services read the tools' scope (decision 2), which is their host's: tools
  target hosts, not ports (QA-310), so a service under an in-scope host has
  no marker; `×` when an exclude covers its port (QA-2229). HTTP over
  nmap's `ssl` tunnel reads `https` (QA-2228).

**View (`tools/target/surface.rs`, `surface_render.rs`, `surface_ops.rs`).**
Under the lens shell `View::{SiteMap, Services, Graph}` are the `surface`
view (`LensView::Surface`; the old lens views are gone, their palette
actions open it). The selected row **pins** the Site map and Services
selections (`Tree::pin`, `Services::pin`) and switches `self.view` between
`SiteMap` (a path, a traffic-only host or service) and `Services` (a scanned
host or service), so `a`/`e`/`u`, `r` (Run ▸), `n`, `i`, Copy and the
pivot run through their existing paths unchanged. Rows are a capped
`Vec<Row>` (50 000 rows, 2 000 children a folder, `Map full` when the site
map hit its cap); labels and details are escaped when the rows are built.
The join, the rows and the filter are built **off the UI thread** (fix
round, QA-2201; §12 rule 2): a `SurfaceJob` over shared snapshots (the site
map and the asset tables as `Arc`s, the scope view, the filter, the
expansion sets and a log of the expansion changes since them) runs on the
blocking pool (`EngineHandle::surface_rows`); a newer build cancels the one
in flight; the picture (rows, a key → row index, the minimap's badge rows)
arrives as `EngineNotice::SurfaceRows`. The old rows stay on screen with the
selection kept by its key until it lands; `updating…` (`text_muted`, in the
context line's badge slot) shows only once a build has run 150 ms. Typing in
the filter updates the field at once and the rows when the build answers;
expand, collapse and collapse-all only log a change. The discovered
endpoints go into a copy of the map off the thread too
(`EngineHandle::discover_sitemap`), a row recorded while a build shares the
map waits in the replay buffer rather than copying it, the old picture is
freed on the blocking pool, and the hidden classic Site map does not rebuild
its rows while the Map pins it (QA-2211). The UI thread's per-key and
per-frame work is O(visible rows); the timing tests assert an action, a
frame and live inserts at 500 rows/s under the frame budget with 100 000
hosts and with 50 000 expanded rows. Without an engine (tests) a build runs
inline.

**Several origins on one port (QA-2208).** Rows are by port (§3.1), so the
origins on one port (`http` and `https`, a name and an address) are one
service, and their path trees are **merged**: one row per path under the
service, its counts summed over the origins; the card's `Origins` fact names
them. Show in Traffic writes every traffic name the row counts (`host:a,b`,
the Logger's `host:` term now takes a list, QA-2209). The merged paths sort
as one list, as one origin's would (QA-2224).

**Details and `r` (QA-2225, QA-2226).** An unseen row's detail may use its
empty block cells and cuts the source word before the status; a `warn` note
(`filtered`) is kept and the detail before it cut. `r` on a path under a
scanned service opens that service's Run ▸, on a scanned host its menu; a
traffic-only row says `Run needs a scanned service · scan or import this
host first` and its status line has no `run` hint.

**Memory.** Selection and expansion reset on a restart: by the spec (§3.9,
session memory only), not a fault.

**The card slot until U9.** Beside the tree (from 100 cells), as the peek
(`{map.peek}` under 100) and opened (`Enter` under 100): the card's context
line (`title · kind · where · scope` with the spec's give-way) and fact rows
the tree already knows (address, names, OS, state; product, scan state;
requests and status mix, methods, params, `Found by ffuf 403`, the worst
finding), then the ways on (`{map.show_in_traffic}`, `{graph.pivot_open}`,
`{target.run_action}`); the peek's last row is `Next  r run · t in Traffic ·
. pivot` in the live keys. Nothing promises the card before U9: the tree's
`Enter` hint reads `preview`, the tour says `{nav.confirm@map_tree} previews
it` (the tree's key; `[tutorial]` holds `Enter` while the tour shows,
QA-2223), and
`Enter` in the card toasts `The full card isn't available yet`. A collapsed
row's badge reads `HIGH worst below this node` in the card (QA-2213); a
validated name two scanned hosts share reads `shared name` on both rows and
`Shared name` in the card (QA-2212); slash look-alikes in a segment are drawn
`\u{…}` (QA-2214).

**Gaps left for U9:** G8's `Scope::matching_rule` (the Facts › Scope reason;
the Excluded mark is built in the view model from `Scope::url_status` and
the tools' host reading, not as a `ScopeMark` variant), G9, G10, G11, G12,
G13; the redirect note (`redirects to 443`, no stored data says so); the
tree/card splitter (drawn, not yet a drag gutter); the `!` live tip (needs
the card's Next rows).

**Differences from mocks 9–12 beyond §16.** The fixture's scope has three
rules (the CDN excluded, so it shows `×`); `80 http` reads `nginx · not
browsed` (no redirect note); `445 smb` shows only its product (no SMB result
line until U9's facts); the status line carries the app's `^G go to` and `F8 mode`
hints, which give way before the pane's own verbs (`a include` and `r run`
are ranked with the primary action, L12) and, under 100 cells, `v peek` is
kept (the peek is the only way to read the previews there), so at 80
columns it reads `Enter preview · v peek · ^P palette · Space menu` and at 60
`Enter preview · v peek · Space menu`; the peek's line is `v close peek · r
run · ^P palette · Space menu`; the context line gives way by the L7 order
except that the Map's views (`scope N`, `creds`) collapse only after the
quick-filter chips (they are the only visible way to Scope and Credentials),
so at 120 columns it reads `Map  surface  scope 3  creds  / filter…  in scope
3`; the column
header starts at cell 3 as the mocks draw it (§3.4 says cell 2); the Space
menu's Act group for a Map row has four rows (include, exclude, run ▸, in
Traffic), Pivot staying Find's `.`.

**Keys.** `[map_tree]` and `[map_card]` (provisional: `space` Space menu, `v`
`map.peek`, `t` `map.show_in_traffic`); `[leader]` `n` `u` `o` `w` for the
Act rows; `map.focus_card` palette only. `map.back` / `map.forward` come
with U9's trail.

## 20. As built (U9, 2026-11-20)

The card is built; it replaces the U8 stand-in (its `preview` hint, the
`{nav.confirm} previews it` tour line and the `The full card isn't available
yet` toast are gone: `Enter` opens, the tour says `{nav.confirm} opens its
card`).

**Engine (`hexe_core::graph::card`, G9–G12).** One bounded call,
`Graph::card(&CardKey) -> Card` (a `CardKey` is the node plus the other traffic
names the tree row counts), composed over the existing layer: the asset rows,
the findings, a bounded sample of the node's requests, `neighbors` for the
other kinds and `pivots` for their Next. `EngineHandle::graph().card(key)`
answers as `GraphReply::Card`; a newer card request **aborts** the task in
flight (`card_task` slot). Every count is a `Count` (`500+` past `count_cap`);
every text value is cut to `MAX_TEXT` (256) chars in core and escaped once when
the card lands. Sections per kind:

- **Host:** Facts (Address, validated Names with their source, an unverified
  name as `! name ptr · unverified` in `warn`, OS with accuracy, Seen, Scope as
  the **reason** via the new `Scope::host_rule` (G8: `rule *.acme.test`, `no
  rule includes it · tools ask first`, `rule … · tools never run`), State when
  not `up`, Notes), Services (with the tree's own request count and badge per
  port, never recounted), Findings, Credentials, Next, Imports (from the
  services' observations and the host's last import; the nmap command shows
  under the selected row).
- **Service:** Facts (Product, Version, Banner extras, TLS from the newest
  sslscan result or the tunnel, **SMB** from the newest nxc result: signing,
  SMBv1 and the validity line `valid CORP\admin · 2 shares readable` (G11:
  stored per service by S7), Scripts, State, Seen), URLs (`412 found · N
  answered 2xx`, `Enter` opens the discovered-URL table), Findings (on the
  port), Credentials (host-level, muted `on host`), Jobs (by `service_id`, and
  since F4 every job whose URLs, TLS or SMB results are filed under it),
  Next.
- **Endpoint:** Requests (newest last, 25; `+N more` opens Traffic), Params
  (`taxonomy name values` over the shown requests, `3 values: 3 · 0 · -3`),
  Cookies (`in N requests on this host`, heads-only, bounded), Findings (whose
  origin request or affected URL is under the path), Next.
- **Generic** (param, cookie, JWT, credential, session; drill-in only): the
  neighbour groups by `EdgeKind` and the node's pivots.

**G9.** `Pivot.disabled: Option<String>` and `OrchestrateTarget.class`
(`ActionClass`, from the registry). The card's Orchestrate rows list **every**
matching action: a missing tool is disabled `needs <tool> · not installed`, an
unprobed one `needs <tool> · checking…` (re-asked when the check ends), a credential action with no
credential for the host `needs credentials`, every action on an **excluded**
host `excluded · tools never run`. An **out-of-scope (not excluded)** host keeps
its rows runnable: the ordinary run asks the scope-override question first (the
must-not-go-wrong rule); the spec's `not in scope · add it first` reason is
therefore not used. The pivot popup keeps its old policy (disabled rows are
left out). **G12:** a shown request with a `parent_id` names up to two params
whose value differs from the parent's (`qty -3`); blank when the parent is
gone. **G10/G11** as above. **G13** below.

**View (`tools/target/card.rs`, `card_ops.rs`, `card_render.rs`).** Under the
lens the card replaces the Graph view and the Site map's Contents / Request /
Response deck (classic keeps its five Target views; no classic snapshot
changed). The landed card is a list of display lines (rules, facts, rows); the
last 32 cards are cached by key and cleared by any invalidation (findings,
assets, scope, history change, a finished job), the standing node asked again
with the old card on screen, dimmed, `Loading…` on its first row. **Keyed by
node:** `Enter` runs a row only while the card on screen is the standing
node's (`Loading the card · press again when it shows` otherwise); an
Orchestrate row carries its asset host and service into
`AppRequest::Run(Action::Pivot(Orchestrate))` → `Target::orchestrate_with` →
the Run ▸ runner (prepare, scope confirm, argv review), which keeps that
target whatever the tree does next. Send rows open a preloaded tab (rule 9);
they and the scan row act on the **previewed** request (the selected request
row, else the newest) and their label names it.

- **Drill-in:** a service row of a host card selects that row in the tree
  (ancestors open; `Surface::reveal`); a param, cookie, credential, JWT or
  session grows the trail (`‹ shop.acme.test › cart › qty`, the last three,
  `…` before; `‹` is `map.back`, each crumb `mouse.map_crumb`), depth 32, the
  row saved per depth. `Esc` goes back one node, then to the tree;
  `map.forward` forward. Moving the tree resets the trail.
- **Preview** (§7.5): Traffic's peek component (`peek::render`, its rule the
  exchange header `#23 · recast · 13:46:10 UTC … 194 B · 4 ms  brief raw`),
  read-only, side by side from 110 cells; a focus stop (`Tab`), its rule `━ ▸`
  when focused (`Peek.focused`, Traffic's peek never sets it). Its switch is
  the host's (`Peek.switch`: `brief raw decoded hex`); out of `brief` the two
  messages are the message role's panes (`draw_preview_panes`), the ones the
  opened exchange shows.
- **Opened exchange inside the Map** (G13): `Enter` on a request row or the
  preview (or a double click) draws request │ response over the body (stacked
  under 80), raw viewers, the exchange header on the context row; `Esc` comes
  back to the same tree row, card row and preview. Traffic's selection is not
  touched.
- **Splitter:** the tree/card `│` is a `PaneGutter` (boundary 0): drag, the
  `Shift+F11` family and Resize panes move it (`levels::resize`, 44/36
  minimums); persisted in `[layout.target]` as `[tree%, card%, 0]` (the `0`
  marks the Map's split; a classic Target ratio has 1, 2 or 4 values).
- **Under 100:** the compact peek (`Product`, `SMB`, `Findings`, `Creds`,
  `Jobs`, `Seen`, `Next` flowed on one line with `! intrusive`), `Enter` the
  whole card; a double click on a leaf opens it too (a leaf has nothing to
  toggle).
- **Clicks:** an action row runs on a click (a Next row, `+N more`, URLs,
  Jobs); a node, request or finding row is selected by a click and opened by a
  second click or a double click; the Traffic row is a `map.show_in_traffic`
  button. The wheel scrolls the pane under it.
- **Status hints:** card `Enter open · Esc back · t traffic · . pivot` (the
  spec's `open or run` is shortened to `open` so `Card › name` fits at 80
  columns), preview `Enter open exchange · Esc back · raw`, exchange `Esc back
  · ^R recast · ritual`.

**Differences from mocks 9–12 beyond §16.** Next rows read `insertion points
on #23 · in Recast` (the pivot opens Recast with the request; insertion mode on
an arbitrary row is still QA-1242), `ritual on #23` (the pivot sends the
request, not one param), no `7 checks match …` count (the check registry is not
part of the graph), and no `compare` row; `Requests 4 · POST` folds the method
column (§16 #14) so the rows read `#11  201  193 B  proxy`; a Next row's
service is in its label (`ffuf: common paths · on 8080`); the Next rule's hint
sits at the rule's right end (`─ Next ──── · r run ▸ ─`); findings rows add
`F-n`; the fact label column is 12 cells (§7.1) where mock 10 draws 9; the
Space menu's Act group stays U8's four rows (the request verbs act on the
previewed request through their global keys, not as extra Act rows); `Seen`
of a traffic-only host is its first and last request.

**Keys** (provisional, `keybindings.md` §3.11): `map.back`, `map.forward`
(palette only; `Esc` in `[map_card]` is back), `mouse.map_crumb`,
`target.run_action` `r` added to `[map_card]` (the tree's own key).

**Merged with the U8 fixes (`d0c836ea`).** The card's Findings use the one
ownership rule (`FindingsStore::owners`: the origin row and the exchange
evidence rows, the host when none; `FindingPlace` now carries the id, number
and title), and its Requests rows, `+N more` and Traffic row use
`HistoryFilter::requests_under`, so a count equals the rows it opens. The
single-expand cost the tester measured (126–161 ms) is **not** in the tree
build: inline, one expand costs about 2 ms and expand-all about 160 ms over
5 000 leaves (`qa_measure_expand_vs_expand_all`, ignored probe); the tree's
replay of live rows no longer waits forever for a map someone keeps
(`REPLAY_PATIENCE`, it stranded the example project's rows in the tests), and
a tree tick touches the Map only once those rows are in.

**Tutorial.** The Map chapter (`tour.md` §7 "Chapter Map") plays between
chapters 3 and 4, by keyboard and by mouse in the headless tests; the `!` tip
(`intrusive-next`, a rising edge read after actions and notices) is built.

**Fix round (QA-2250..2259, UX review).**
- The card's status hint follows the selected row (`Enter run` / `why` /
  `open` / `retry`), from the live keymap.
- **Error state:** `This card could not be read` · `<nav.confirm> or click to
  try again` · the raw reason, escaped and cut to the pane (≤ 160 chars) on a
  line of its own; the whole area is a button (`mouse.map_card_retry`), and
  `nav.confirm` retries; it wins over an older card still on screen.
- Out-of-scope rows: §7.3 as built above. Masked values: §7.2 above.
- Findings rows keep `F-n  evidence #id`; the title truncates first.
- The peek's flowed Next line puts the `!` right after the intrusive action's
  own name: `nxc: spray ! intrusive · on 445`.
- The tree│card splitter is recorded after the tree and the card, so the
  pointer's hover cue lights it like every gutter.
- Cookie counts are read from the parsed `Cookie` headers of the host's
  newest 200 requests (heads only, chunked, `N+` past the sample, QA-2257);
  jobs past the newest 500, imports past 25 services and params past 64
  distinct values are `N+` (QA-2258); `map.forward` says `Nothing to go
  forward to · back first` (QA-2259).
- QA-2255: rows that wait past `REPLAY_PATIENCE` for a held map are put into
  a copy the engine makes on its blocking pool (`replay_into_sitemap`; the
  rows go with the copy), never by cloning the map on the UI thread.
- **Example project:** the seed files one tool-found path nobody requested,
  `/backup` (ffuf, 200), through the ordinary ffuf import (the shop's origin
  added as its service; a reopened project's second import is a duplicate),
  never a finding or a job; the example project's cards offer no
  Orchestrate rows (it runs no external tool). Tutorial Map step 3 lights that
  real dim `unseen` row ("A dim row was found by a tool and nobody has
  requested it yet: it says unseen."), step 2 says "the ▶ arrow", and the
  practice task `unseen` is listed.

## 21. As built: certificate names and TLS issues on the card (playtest I2, I3; 2026-12-13)

The card of a service with a TLS result (sslscan) under the lens shell.
The classic Services detail's `Subject` / `Alt names` rows and its two
buttons (`docs/ux/target.md`, "certificate names and the hosts file") are
that shell's only and get nothing new (rule 11).

**Facts.** `TLS` (the protocols) is followed by one row per issue of the
newest result, at most 12: label `TLS issue`, then the severity word and
the issue (`TLS issue   Medium Legacy protocol · TLSv1.0`). Word and text
are drawn in that severity's colour (`severity.*`, the Findings colours;
the word bold), so a High and a Low issue no longer share `warn`; the word
carries the meaning without colour. Issue rows are facts: not selectable.

**Certificate names.** A section of its own after Facts, `─ Certificate
names N ─`, N the exact number of names: the subject's name first (`CN` of
an OpenSSL-style subject), then the alternative names not already listed,
type prefixes dropped. One **row per name**, the first 12, then a `+N
more` row. `nav.confirm` or a click on it lists **every** name (the
status line's verb is `show all`; the selection lands on the first name
that came into view) and the row becomes `show fewer`, which folds the
list again (`fold`). A re-read of the card keeps opened names open; a
certificate is read up to 257 names (the subject's and 256 others). So
no name can be copied that could not be seen (QA-2914). A row is the name in the `name` syntax role and a muted note of
what it is: `subject`, `wildcard`, `address`, and in `warn` `not a host
name` (quotes, spaces, `;`, `$(…)`, backticks, newlines: text a hosts file
or a shell would read specially). Names are the scanned server's text:
drawn escaped, cut at 256 characters. In the peek under 100 cells the
section is one row, its first name and `+N`.

**Keys and mouse.** A name row takes the card's selection like every row
(`nav.up` / `nav.down`, a click). `nav.confirm` on it, a second click, a
double click, a right click and `nav.context_menu` open the row's menu;
the status line's verb is `copy…`. The menu (after the node's pivots):

| Row | Action | Copies |
|---|---|---|
| Copy hosts-file line | `target.services.copy_hosts_line` | `<scanned address> <name>` |
| Copy command to add it | `target.services.copy_hosts_command` | `echo '<line>' | sudo tee -a /etc/hosts` |
| Copy name | `map.copy_cert_name` | the name |

All three copy only: HEXE runs nothing and writes no file. On a
`wildcard` row the first two are greyed (`a wildcard names no host`) and
Copy name works; on an `address` row likewise (`an address needs no
hosts-file line`); on a `not a host name` row all three are greyed (`not a
host name · refused`) and the actions, run from the palette, refuse with
`Not copied · …` without echoing the name. The name is never escaped into
shape: it is used as is or not at all.

**The name rule.** A name goes into a line only when it is a plain host
name: ASCII letters, digits, `-`, `_`, `.`; labels of 1 to 63 bytes that
neither start nor end with `-`; at most 253 bytes; lower-cased, each
once. The address is the host's first **scanned address**, never a name.
With no host name left nothing is copied (`No host name to add (1
wildcard)`); without a TLS scan: `No TLS scan with a certificate yet · run
sslscan first`; a host with no address: `This host has no scanned
address`.

The palette runs the same three actions on the selected name row. With
the selection anywhere else (the tree's service or host row) the first two
take the line of **every** name of the service's newest TLS result
(wildcards skipped, other names refused, at most 64 names), and show it
before anything is copied:

**The preview (QA-2914).** The card lists 12 names, the line holds up to
64. A certificate is the scanned server's text and may name hosts that
have nothing to do with it, past the rows on screen; pasted unseen into a
hosts file they would point those names at the scanned address. So the
all-names copy opens a dialog first (the shared confirm dialog in its
review form, `shell.md` §8):

```text
┏ Copy hosts-file line · 20 names for 192.0.2.10 ━━━━━━━━┓
┃  The line maps these names to 192.0.2.10:              ┃
┃    shop.acme.test                                      ┃
┃    h0.acme.test                                        ┃
┃    …one row per name, every name of the line…          ┃
┃  Left out, not in the line (3):                        ┃
┃    *.acme.test  (wildcard)                             ┃
┃    a';id;'  (not a host name)                          ┃
┃    192.0.2.10  (address, not a name)                   ┃
┃  The names are what the scanned server's certificate   ┃
┃  claims. Copy only if each one belongs to this host.   ┃
┃  Nothing is run and no file is written: the line goes  ┃
┃  to the clipboard.                                     ┃
┃               Enter copies · Esc cancels               ┃
┃                 [ Copy ]   [ Cancel ]                  ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- Title: what is copied (`Copy hosts-file line` / `Copy command`), the
  **count** of names in the line and the **address** they are mapped to.
- Body: every name of the line, one row each, in the line's order; then
  every name left out with its reason (`wildcard`, `not a host name`,
  `over the limit of names in one line`, `address, not a name` for an
  IP-address SAN, `same name again, in the line once` for a name the
  certificate repeats in another case); the names in the line plus the
  names left out are **all** the certificate's names, so the two counts
  add up to the card's `Certificate names N` (QA-2919); then what `Copy`
  does (for the
  command: `HEXE runs nothing: the command goes to the clipboard and
  appends the line to /etc/hosts when you run it`). Name rows are drawn
  through the escape model; a left-out name longer than 96 characters is
  cut with `…` (it is not copied).
- When it is taller than the terminal (always at 80×24 with more than
  about 18 names) the body scrolls and the key line and the buttons stay
  on screen: `nav.up` / `nav.down`, the page keys, Home / End and the
  wheel; `▲` / `▼` at the right edge say there is more.
- `[ Copy ]` is the default button: `nav.confirm` copies the line the
  dialog listed (it holds that line, so a result that changes meanwhile
  changes nothing). `[ Cancel ]`, `nav.cancel`: nothing is copied. Tab
  and the arrows move between the buttons; both are release-click
  targets. No toast repeats what the dialog listed.
- No preview when the line is one name and nothing was left out but an
  address or the same name again (there is no other name to show), and
  never for a name row's own copy.

**First use.** The lens reads a service's results only when asked. The
all-names copy on a service not read yet asks for them off the UI thread
(`Reading this service's TLS result · the copy follows`) and opens the
preview when they land, with no second key press (the reading message
is taken away then, and again when the preview closes, by Copy or by
Cancel: it never outlives the read, QA-2919); if the selection moved
meanwhile nothing is copied (`Not copied · the selection changed while the
result was read`). A name row needs no read: the name is on the card.

**Newest result.** The card reads the newest TLS result (it read the
oldest of several before this item); so do its SMB facts (QA-2913).

**One focus cue (§10).** While the tree has the focus, the card's
selected name row keeps `▸` in `text_muted` and its name is drawn
`text_muted` too, not in the `name` accent: an accent row beside the
tree's band read as a second cue. The other name rows keep the accent.

### 21.1 Tree schema (rule 10)

Under `Place(Map)` › the card (`#map/card`, context `map_card`), for a
service entity `E`:

```text
Region "Facts"                                              #E/facts
├─ Term "TLS" / Definition «TLSv1.0 · TLSv1.2»              (Origin::Target)
└─ Term "TLS issue" / Definition «Legacy protocol · TLSv1.0»   #E/tls-issue:{n}
     state: severity=medium   (Origin::Target; not focusable, no actions)
List "Certificate names" count=N [expanded?]                #E/cert-names
├─ ListItem «shop.example» [selected?]                      #E/cert-name:{name}
│    state: kind=host|wildcard|address|other, subject?      (label is Origin::Target)
│    {nav.confirm = nav.context_menu,
│     target.services.copy_hosts_line     (disabled: kind≠host, reason),
│     target.services.copy_hosts_command  (disabled: kind≠host, reason),
│     map.copy_cert_name                  (disabled: kind=other, reason)}
└─ Button "+N more" | "show fewer"   (only when N > 12)     #E/cert-names/more
     {nav.confirm: expands / collapses the list}

Dialog "Copy hosts-file line · N names for <address>"       #map/hosts-preview
│    (modal; opened by the two copy actions off a name row)
├─ Paragraph "The line maps these names to <address>:"
├─ List "names" count=N                                     #map/hosts-preview/names
│  └─ ListItem «shop.example»                               …/name:{name}   (Origin::Target)
├─ List "left out" count=M        (only when M > 0)         #map/hosts-preview/left-out
│  └─ ListItem «*.shop.example» state: why=wildcard|refused|cut   (Origin::Target)
├─ Paragraph (what Copy does)
├─ Button "Copy"   [default] {nav.confirm}                  #map/hosts-preview/copy
└─ Button "Cancel"           {nav.cancel}                   #map/hosts-preview/cancel
```

The folded names are in the tree while the list is collapsed (`HIDDEN`),
so an agent or a reader of the tree sees all N at all times. The dialog's
`Copy` is `sends: nothing`, `writes: clipboard`, agent exposure `Never`;
both lists are scrolled as one region (`ScrollArea`), the buttons are
outside it.

Keys: a name item is keyed by its name (unique in the list: duplicates
are dropped when the certificate is read); an issue by its place. All
three actions are `sends: nothing`, `writes: clipboard`, agent exposure
`Never` (the clipboard is the user's). The name text is target-controlled
and marked untrusted; the notes (`subject`, `wildcard`) and the reasons
are HEXE's. Layout: one row per item at every width from 100 cells; under
100 the list is one peek row (first item, `+N`), the items still in the
tree (`HIDDEN`). Today's code draws these as card lines with the existing
`HitTarget::Row` of the card pane (no new hit-target kind); they port with
the card's tree builder in Phase ST.

## 22. As built: removing from the Map (playtest J1; 2026-12-13)

"Users can delete single entries and whole hosts." `map.remove` acts on the
selected tree row: a host (with its services, paths and what scans found), a
service, or a path with everything below it. `map.restore` is the one undo.
Both are in the palette and in the row's menu (`Remove from the Map ▸` with
`This row…`, `Entries by rule…`, `Restore last removal`); neither has a default chord (`keybindings.md` §3.11).

**It always asks.** A destructive dialog (the shared one: `Cancel` is the
default, `Y` or the trigger's chord confirms, the button acts on release):

```
┏ Remove host shop.acme.test? ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ Goes with 4 services, 21 paths and their scan results            ┃
┃ Captured traffic stays in Traffic, untouched                     ┃
┃ It comes back when a scan or a new request finds it              ┃
┃ Undo: Map menu › Remove from the Map › Restore…                  ┃
┃                              [ Remove ]  [ Cancel ]              ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- Title by kind: `Remove host <name>?`, `Remove service <port name> of
  <host>?`, `Remove <path> from the Map?`. Names are escaped and cut (40
  cells), never the reason a dialog grows.
- First line, the children: services and paths of a host, paths of a service,
  `the N paths below it` of a path (`Nothing is below it` for a leaf); counted
  from the site map in memory, `50,000+` at the cap. ` and their scan
  results` only when a scan or import reported the row.
- The next three lines are fixed copy: the traffic stays, how it comes back,
  the undo.

**What it does** (engine, off the UI thread; `hexe_core::assets::RemoveTarget`):
the asset rows go (host, addresses, names, services, observations, discovered
URLs, TLS and SMB results; jobs keep their row and output and lose only the
pointer), and one rule per name is stored: "requests up to history id N to
this host / port / path are not on the Map". History is not touched, so
Traffic, search and findings keep everything. A request made later has a
larger id and brings the row back; a scan re-reports it (the scan file whose
hosts were removed imports again instead of reading `already imported`).
Then the hosts, the extras and the site map are read again.

**The undo** is one level and lasts while the project is open: the removed
rows are kept on the store's connection. `Restore last removal` is greyed
(`nothing was removed`) until a removal took something. A restore is refused
whole when something it would put back exists again (`Not restored · cannot
restore · some of it came back since it was removed`).

**Stored removals (batch 3 fix round).** The rules outlive the session, so
`map.restore_removed` (**Restore removed entries…**: the Map menu's `Remove
from the Map ▸`, the palette; no default chord) lists them: one row per
removal, newest first (at most 500), naming its first rule, how many more
it filed and when (`shop.acme.test +2 · 2026-12-13 14:02`; host and path
escaped and cut), then `Restore all · N rules`. A row lifts that removal
(`map.lift_removal`), the last row lifts all; the captured traffic shows on
the Map again and the hosts and map are read again (`Restored · 3 rules
lifted · the captured traffic shows again`). Asset rows a removal deleted
come back only from a re-import or new traffic (the import guard was lifted
at removal). Lifting drops the session's one undo. The list is a menu: keys
and mouse as every menu. With nothing stored: `Nothing to restore · no
removal is stored`. The J1 dialog's last line and the J2 form say where
Restore lives (cut to fit 80 columns): the dialog `Undo: Map menu › Remove
from the Map › Restore…`, the form `Captured traffic stays · Map menu ›
Remove from the Map › Restore…`; that submenu holds both Restore last removal
(this session) and Restore removed entries… (any time).

**Copy.** Toasts: `Removed <row> · 1 host, 4 services, 12 found URLs ·
Restore last removal undoes it`; `Nothing to remove · <row> is already gone`;
`Restored the last removal · …`; `Nothing to restore · nothing was removed`;
`Not removed · <reason>`; without a project `Not removed · no project is
open`.

**Limits (as built).** The world (the Graph view, a card opened from
Traffic) leaves the removed traffic out as the tree does: it reads the rules
with every asset sync and rebuilds when they change, so the undo brings the
traffic back (batch 3 integration). What reads history directly still lists
it: a card's request rows and a pivot to a host's requests. A method row
removes its whole path. Rules are bounded
(200,000; the oldest path rules go first).

### 22.1 Tree schema (rule 10)

```text
Tree "Map"                                                   #map/tree
└─ TreeItem «shop.acme.test» (host | service | path)         #map/{host}[:{port}[{path}]]
     {…existing actions…,
      map.remove   (opens Dialog #map/remove; sends: nothing; writes: project;
                    agent exposure: Never),
      map.restore  (disabled: nothing was removed; writes: project; agent: Never),
      map.restore_removed (opens Menu #map/removals; writes: nothing; agent: Never)}

Menu "removals"                                              #map/removals
├─ MenuItem «host +N · when» {map.lift_removal(at)}   (host/path target text)
└─ MenuItem "Restore all · N rules" {map.lift_removal(all)}  (writes: project)

Dialog "Remove host «shop.acme.test»?"                       #map/remove
├─ Paragraph "Goes with 4 services, 21 paths…"           (counts are HEXE's)
├─ Paragraph ×3 (traffic stays · comes back · restore)
├─ Button "Remove" [destructive] {nav.confirm}               #map/remove/confirm
└─ Button "Cancel" [default]     {nav.cancel}                #map/remove/cancel
```

The row label in the title is target-controlled text (`Origin::Target`,
escaped); every other word is HEXE's. Neither action is reachable through
the agent surface (they change the project). No new `HitTarget` kind: the
menu rows and the dialog buttons are the shared ones.

## 23. As built: Remove… by rule (playtest J2; 2026-12-13)

"`remove all`, and remove by regex / status code / search string."
`map.remove_matching` opens a form over the Map. It is in the palette and in
every row's menu (`Remove from the Map ▸` › `Entries by rule…`) and has no default chord
(`keybindings.md` §3.11).

```
┏ Remove from the Map ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃   Everything              every host, service and entry              ┃
┃   Shown by the filter     no filter is on                            ┃
┃ ▸ By status code          404 · 403 404 · 500-599 · 4xx              ┃
┃   By text in the path     case does not matter                       ┃
┃   By regex over the path  as typed · (?i) ignores case               ┃
┃                                                                      ┃
┃ Codes › 404 403▏                                                     ┃
┃ removes 214 of 1,930 entries                                         ┃
┃ Captured traffic stays · Map menu › Remove from the Map › Restore…   ┃
┃ ↑↓ rule · type to narrow · Enter removes · Esc cancels               ┃
┃                      [ Remove ]   [ Cancel ]                         ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- **An entry** is one path of one service: a requested path, or a URL a
  tool found. The total is every entry on the Map.
- **Rules.** `Everything` (hosts and services too); `Shown by the filter`
  (the Map's filter text and chips as they stand when the form opens; greyed
  with `no filter is on` without one; the row then reads the filter back);
  `By status code` (codes, ranges and classes, separated by spaces or
  commas; an entry matches when any response to it, or its found URL, had
  one); `By text in the path` (case-insensitive); `By regex over the path`
  (the `regex` crate hexe-core already uses: linear time, no backtracking,
  size-limited). Each of the three typed rules keeps its own text.
- **The count is live**: each change is counted by the engine off the UI
  thread (`counting…`, then `removes 214 of 1,930 entries`, `matches none of
  1,930 entries`, `removes all …`). The answer to an older text is dropped.
  The entries are indexed once and the index is kept until the history or
  the assets move, so typing costs one linear match per key.
- **Errors are inline** on the count line in the danger colour, and such a
  rule is never sent: `40 is not a status code (100 to 599)`, the regex
  engine's own reason for a bad pattern.
- **Enter / `[ Remove ]`** acts only on a count that is on screen (`Wait for
  the count · then Enter removes`; `Nothing matches · nothing to remove`).
  The form is the confirmation: it shows the number before anything goes.
  The engine reads the entries again at that moment and removes what the
  rule names then.
- **What goes** is what J1 removes for a path (§22): the found URLs, and a
  rule that keeps the older traffic off the Map. Hosts and services stay
  unless the rule is `Everything`. One undo for the whole removal
  (`map.restore`); captured traffic is not deleted.
- Mouse: click a rule row, the buttons; the field has the keys.

| Do | Keys | Mouse |
|---|---|---|
| Open the form | palette `Remove entries from the Map…` | row menu `Remove from the Map ▸` › `Entries by rule…` |
| Pick a rule | `↑` / `↓`, `Tab` / `Shift+Tab` | click its row |
| Type the codes, text or pattern | type | |
| Remove what the count shows | `Enter` | `[ Remove ]` |
| Leave | `Esc` | `[ Cancel ]`, click outside |

### 23.1 Tree schema (rule 10)

```text
Dialog "Remove from the Map"                                 #map/remove-form
├─ RadioGroup "Rule"                                         #map/remove-form/rule
│  ├─ Radio "Everything"                                     …/everything
│  ├─ Radio "Shown by the filter" (disabled: no filter is on) …/view
│  ├─ Radio "By status code" [selected]                      …/status
│  ├─ Radio "By text in the path"                            …/text
│  └─ Radio "By regex over the path"                         …/regex
├─ TextInput "Codes" | "Text" | "Regex" (the user's text)     #map/remove-form/field
├─ Status "removes 214 of 1,930 entries" | error (live)       #map/remove-form/count
├─ Button "Remove" {nav.confirm} (disabled until a count > 0) #map/remove-form/confirm
└─ Button "Cancel" {nav.cancel}                              #map/remove-form/cancel
Opened by map.remove_matching on #map/tree and every TreeItem
  (sends: nothing; writes: project; agent exposure: Never).
```

Every word in the form is HEXE's or the user's own; a regex error is the
engine's text about the user's pattern (escaped). No target-controlled text
is drawn. No new `HitTarget` kind.

### Tutorial checklist: Remove… by rule (playtest J2, 2026-12-13)

- Main tutorial:  none (the example project is the tutorial's ground; no step removes from it)
- First visit:    none
- Live tip:       none
- Practice:       none
- Last card/help: none (`map.remove_matching` is in the palette and the row menu; no chord to list)
- Data and test:  not needed

## 24. As built: host groups by open ports (playtest H1; 2026-12-13)

"Imported nmap results group hosts into `Open Ports Identified` and `No Open
Ports Identified`." Once at least one scanned host has no open port (and another host has
one), the Map's host list is two groups, each a header row with its count:

```
  ▼ Open Ports Identified  3 hosts
● ▶ shop.acme.test  192.0.2.10 · 4 services                  23 ▄▄▄▄▄▄
● ▶ fs01.corp.acme.test  192.0.2.20 · 3 services
  ▶ No Open Ports Identified  2 hosts
```

- **Which group.** A scanned host is in `No Open Ports Identified` when none
  of its services is open (all closed or filtered, or none reported) and no
  traffic reached it. Every other host, a host known only from traffic
  included, is in `Open Ports Identified`.
- **When.** With no such host, or with nothing but such hosts, there is one
  group and no header: the list is as before. Hosts nmap reported down are not stored at all (the import
  counts them), so they are in neither group.
- **Collapsed by default.** `No Open Ports Identified` starts closed, `Open
  Ports Identified` open. A header opens and closes like any row
  (`target.expand` / `target.collapse`, the arrow, a double click; its menu
  has the one row `Expand group` / `Collapse group`). The state is kept with
  the tree's other expansions (the session), over rebuilds and new imports.
  A closed header keeps its count; with a header selected the status line
  names the key: `expand group` or `collapse group` (batch 3 fix round).
- **Filters and sort.** The filter text, the chips and the sort apply inside
  each group. The count is of the hosts that pass the filter; a group none
  of whose hosts pass draws no header; a text filter shows both groups open
  so a match is never hidden behind a closed header.
- A header is not a host: no card, no scope or run action, nothing to
  remove (`Select a host, service or path first`). Hosts keep their indent
  (the headers are dividers that fold, not a deeper tree level), so every
  host row reads as it did.
- The Jobs result view lists open ports, not hosts, so it has no groups.

No new action and no new binding.

### 24.1 Tree schema (rule 10)

```text
Tree "Map"                                                   #map/tree
├─ Group "Open Ports Identified" (count: 3) [expanded]       #map/group/open
│    {target.expand, target.collapse}
│  └─ TreeItem «host» …                                      (as §21.1)
└─ Group "No Open Ports Identified" (count: 2) [collapsed]   #map/group/no-open
     {target.expand, target.collapse}
   └─ TreeItem «host» …
```

The header words and counts are HEXE's (trusted). The groups exist only
while both have a reason to (see "When"); otherwise hosts are the tree's
direct children.

### Tutorial checklist: host groups (playtest H1, 2026-12-13)

- Main tutorial:  none (the example project has no scanned host without an open port, so no header is drawn there)
- First visit:    none
- Live tip:       none
- Practice:       none
- Last card/help: none (no new action)
- Data and test:  not needed

## 25. As built: subfinder from a certificate name (playtest I4; 2026-12-13)

"Subject and Altnames can be sent to a new `Subfinder Scan` from the context
menu." A certificate name row of the Map card (I2/I3) has a fourth menu row,
under a separator: **`Find subdomains of <domain>…`** (`map.find_subdomains`;
palette `Find subdomains of the selected certificate name…`; no default
chord, `keybindings.md` §3.11).

- **It opens the form and runs nothing** (rule 9). HEXE goes to Tools and
  opens Run a tool with subfinder chosen and the domain in the target field
  (selected, so typing replaces it). The form's own review, scope check and
  `[ Run ]` confirmation are the only way it starts. The toast says so:
  `subfinder is ready in Run a tool · nothing has run`.
- **The domain.** A wildcard's `*.` is dropped; then the registrable domain
  as far as HEXE can tell: the last two labels, or three under a short
  built-in table of second-level suffixes (`shop.co.uk`). HEXE carries no
  public suffix list, so the row names the domain it will fill in and the
  form shows it again before anything runs; the user can edit it there.
- **Refused**, greyed with the reason and never reaching the form: a name
  that is not a plain host name, as I3 refuses it (`not a host name ·
  refused`; spaces, quotes, shell characters, a leading `-`), a wildcard
  whose rest is not one, an address (`an address has no subdomains`), a
  single label (`not a domain`). The refusal toast (`No subdomain search ·
  <reason>`) never echoes the name.

| Do | Keys | Mouse |
|---|---|---|
| Open the subfinder form for the selected name | menu key › row; palette | right click the name › row |

### 25.1 Tree schema (rule 10)

```text
ListItem «*.acme.test» (certificate name; Origin::Target)     #map/card/cert/{n}
  {…I3's copies…,
   map.find_subdomains "Find subdomains of acme.test…"
     (disabled: not a host name · refused | an address has no subdomains |
      not a domain; sends: nothing; opens Dialog #jobs/run-form;
      agent exposure: Never)}
```

The name and the domain in the row's label are target-controlled text (the
scanned server's certificate): escaped, and only a validated host name is
ever shown or passed on.

### Tutorial checklist: subfinder from a certificate name (playtest I4, 2026-12-13)

- Main tutorial:  none (the example project refuses external tools and has no TLS result)
- First visit:    none
- Live tip:       none
- Practice:       none
- Last card/help: none (the action is in the palette and the name's menu; no chord to list)
- Data and test:  not needed

## 26. As built: Edit command, typed (playtest G2 phase 1; 2026-12-14)

"Edit command should be a dialog with the tool's options, not a list of
words." The run confirm's `[ Edit command… ]` (`E`, or a click) opens a
typed dialog for an action whose definition declares
`[[actions.options]]` (`docs/CONFIG.md`); phase 1 ships them for ffuf
(both built-in lists) and the per-service nmap NSE actions (SSH, FTP,
LDAP, RDP, MS SQL, MySQL); phase 2 adds sslscan and nxc (§26.2). Every other action, and a saved edit whose
fixed part no longer matches the definition, keeps the list editor
(§15.20). Proposal: `docs/design/proposals/playtest-G2-edit-command.md`.

```
┏ Edit command · ffuf: common paths · www.example:443 ━━━━━━━━━━━━━━━━━━━━┓
┃ ── ▾ Wordlist ──────────────────────────────────────────────────────── ┃
┃   List [common (4.7k lines)   ▾]  Extensions [.php,.bak      ]         ┃
┃ ── ▾ Filter ────────────────────────────────────────────────────────── ┃
┃▎ [x] Auto-calibrate (-ac)  Match codes [ffuf's default ]               ┃
┃▎ Hide codes [404       ] ↺  Hide sizes [          ]  Hide words [    ] ┃
┃ ── ▸ Speed · 1 changed ─────────────────────────────────────────────── ┃
┃ ── ▾ Crawl ─────────────────────────────────────────────────────────── ┃
┃   [ ] Recursion  Depth [  ]  [ ] Follow redirects (-r)                 ┃
┃ ── Raw arguments (anything else) ───────────────────────────────────── ┃
┃ [-H "X-Test: 1"                                                      ] ┃
┃ Hide codes: Status codes to hide: 404 · 400-499.                       ┃
┃ ── Command ─────────────────────────────────────────────────────────── ┃
┃ /usr/bin/ffuf -u https://www.example/FUZZ -w /usr/share/seclists/…    ┃
┃ (wrapped, never cut)                                                   ┃
┃      [ Reset ]  [ Save for project ]  [ Once ]  [ Cancel ]             ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- **Fields** are packed left to right, as many to a row as fit, under
  group headers (`▾` open, `▸` folded; a folded header counts its changed
  fields). Kinds: checkbox `[x]`, choice `[value ▾]` (a menu; `←`/`→`
  cycle), number, list (`404,500`), text, and the wordlist (`common (4.7k
  lines)`: counts are short with a dot, sizes are counted off the UI
  thread when the run is prepared). A changed field has `▎` in the gutter
  and `↺` after it (a click puts its default back).
- **Validation is inline and live**: the first problem is the message line
  in the danger colour (`✗ Threads: "4x" is not a whole number`), the
  field's brackets and label turn red, the buttons row counts problems,
  and Save / Once go to the first bad field instead of closing. Values
  are literal: a typed `{` never becomes a placeholder.
- **Raw arguments** hold every word no field claims, split as a shell
  would split them but with no shell (quotes and `\`; an unclosed quote is
  a problem). Leaving the field moves known flags into their fields
  (`-t 7` becomes Threads 7); unknown ones stay verbatim. The tool's edit
  rules apply to the whole command, Raw included (`-input-cmd` is refused
  with the reason).
- **Command** is exactly the argv that will run, word for word the command
  the confirm shows next (the same rendering: program path, real target,
  output path with `XXXXXX`, session and credential markers), wrapped and
  never cut. The words of the focused field are bold in the accent colour;
  fixed words are muted; a click on a word focuses its field. While a
  field has a problem the last good command stays, muted, marked `last
  good command`.
- **Buttons**: `Reset` forgets a saved edit and goes back to the
  definition; `Save for project` keeps the argv for this project (as the
  list editor did; nothing changed = the saved edit is forgotten); `Once`
  uses it for this run only (the confirm then says `Edited command (this run
  only)`); `Cancel` / `Esc` goes back to the confirm.
  Every one goes back to the run confirm: nothing runs from the dialog
  (rule 9), and the confirm's scope check stays.
- **Small windows**: at 80×24 the fields scroll above the pinned message,
  command and buttons (the view follows the focus; the wheel scrolls).
  Below that, one field a row; a window too small for two rows says
  `Make the window larger to edit the command · Esc goes back`. (The
  proposal's list-editor fallback for small windows was not needed.)

| Do | Keys | Mouse |
|---|---|---|
| Open | run confirm `E` / `Edit command…` | `[ Edit command… ]` |
| Next / previous field | `Tab` / `Shift+Tab`, `↓` / `↑`, `Enter` on a field | click the field |
| Tick a checkbox | `Space` | click it |
| Pick a choice or list | `Space` opens the menu, `←` / `→` cycle | click it, pick a row |
| Type a value | type (`Home`, `End`, `Ctrl+W` as in every field) | |
| Put one field back | `edit_command.reset_field` (palette) | `↺` |
| Next / previous group | `edit_command.next_group` / `prev_group` (palette) | |
| Fold the group | `edit_command.fold_group` (palette) | click the header |
| To Raw arguments | `edit_command.focus_raw` (palette) | click it |
| Jump from a word of the command | | click the word |
| Save for project / Once / Reset / Cancel | `edit_command.apply` / `once` / `reset_all` / `cancel`; on a button or checkbox `s`, `o`, `r`, `c`; `Enter` in Raw saves; `Esc` | the buttons |
| Scroll the fields | the focus moves the view | wheel |

The `edit_command.*` actions have no default chord (`keybindings.md`
§3.11); they are in the palette and the help overlay while the dialog is
open.

### 26.1 Tree schema (rule 10)

Target has no tree builder yet (Phase ST ports it), so the dialog is a
modal of the Target tab like §23's form; this is its schema for the port.

```text
Dialog "Edit command · «label» · «target»"                   #target/edit-command
├─ Group "Wordlist" [expanded|collapsed] {edit_command.fold_group}
│  │                                                         #target/edit-command/group/{n}
│  ├─ ComboBox "List" (value: "common (4.7k lines)")          …/field/{option id}
│  ├─ TextInput "Extensions" (the user's text)               …/field/{option id}
│  └─ …
├─ Group "Filter" …
│  ├─ CheckBox "Auto-calibrate (-ac)" [checked]
│  ├─ TextInput "Hide codes" [changed] [invalid: «reason»] {edit_command.reset_field}
│  └─ …
├─ TextInput "Raw arguments" (the user's text) {edit_command.focus_raw}
│                                                            #target/edit-command/raw
├─ Status "«problem» | «help»"                                #target/edit-command/message
├─ Status "Command" (the argv, words; stale while invalid)   #target/edit-command/preview
├─ Button "Reset" {edit_command.reset_all}
├─ Button "Save for project" {edit_command.apply} (disabled while invalid)
├─ Button "Once" {edit_command.once} (disabled while invalid)
└─ Button "Cancel" {edit_command.cancel}
Opened by the run confirm's "Edit command…" (sends: nothing; every button
  returns to the run confirm; writes: project on Save/Reset;
  agent exposure: Never).
```

Target-controlled text: the host name in the title and the command (from
scans and traffic), wordlist names and paths (configuration), and
definition text from a user `[[actions]]` file (labels, help): all escaped
before drawing. No new `HitTarget` kind (`Button` and `ReleaseButton`
carrying `TargetCmd::Edit*`).

### Tutorial checklist: Edit command, typed (playtest G2, 2026-12-14)

- Main tutorial:  none (the example project refuses external tools; no run confirm there)
- First visit:    tour `edit-command` (one card lighting the Command line, the first group header and Raw arguments), when the dialog is first open; this modal is the one a card may show over (`tour.md` §11 note, `ToolView::modal_hosts_cards`)
- Live tip:       `edit-command` on the first open: "The Command line shows exactly what will run · nothing runs until you confirm"
- Practice:       none
- Last card/help: none on the last card (it lists only keys a chapter taught); the help overlay and palette list `edit_command.*` while the dialog is open
- Data and test:  `tours.toml` `edit-command`, `tips.toml` `edit-command`; anchors `region:edit command preview|group|raw`; the headless tour test opens the dialog (`headless_tests.rs`)

### 26.2 Phase 2: sslscan, nxc and subfinder (PT-G2.2; 2026-12-15)

The same dialog, more definitions (data in `actions.default.toml`, one
identical set of fields per tool):

- **sslscan** (all nine actions: TLS, the STARTTLS ones, RDP). Groups
  `Protocols` (a choice: `All (sslscan default)`, `TLS only`, one version
  only from TLS 1.3 down to SSLv2), `Certificate` (`Full certificate`,
  `OCSP stapling`, `Signature algorithms`), `Skip checks` (Heartbleed,
  renegotiation, compression, fallback SCSV, key exchange groups),
  `Connection` (`SNI name`, `IP version`, `Timeout`, `Connect timeout`,
  `Pause ms`). sslscan reads its target only as its last argument, so the
  fields and Raw arguments go **before** `{host}:{port}` (`options_before`,
  `docs/CONFIG.md`): `sslscan --no-colour --xml=- --tlsall --sni-name=vhost.example www.example:443`.
  An SNI name is a host the run names, so the confirm scope-checks it like
  the target (a name outside the scope asks, and the override is logged);
  one that looks like a path is refused by the edit rules, as every typed
  path is.
- **nxc** (all seven SMB actions). Group `Connection`: `Timeout`, `SMB
  timeout`, `Jitter` (`2` or `1-3` seconds), `No SMBv1 (--no-smbv1)`; they
  follow the fixed command (`nxc smb 192.0.2.10 --port 445 -u '' -p ''
  --timeout 30`). The edit rules still refuse `-x`, `-M`, `--sam` and the
  rest in Raw arguments.
- **subfinder** is not a service action, so it has no Edit command here; the
  Run a tool form (Jobs, and the Map's `Find subdomains of …`) shows `[x]
  All sources (slower)` (`-all`, ticked by default, user decision B5;
  `docs/ux/jobs.md` §4). Its typed dialog is the Run a tool confirm's
  `Edit command…` (PT-G2.3, `docs/ux/jobs.md` §4.1).

Keys, mouse, buttons, validation and the preview are §26's; nothing new to
bind. Tree schema: §26.1 (the fields are `CheckBox`, `ComboBox` and
`TextInput` nodes as there).

### Tutorial checklist: Edit command phase 2 (PT-G2.2, 2026-12-15)

- Main tutorial:  none (the example project refuses external tools)
- First visit:    none (the `edit-command` tour of §26 covers the dialog for every tool)
- Live tip:       none (the `edit-command` tip of §26 is the same for every tool)
- Practice:       none
- Last card/help: none (no new action)
- Data and test:  not needed; regression core `actions/options/tests.rs` (sslscan and nxc defaults, `options_before`, proptests), `tools/target/tests/g2.rs` (sslscan and nxc dialogs, preview = argv, snapshots at 80×24 and 120×40)

## 27. As built: job results into the Map (playtest F4; 2026-12-14)

"Only nmap output is imported into the Map; Jobs-form ffuf and subfinder
results never reach it; the card's job rows open the Jobs lens, not that
job." Now every finished (`done`) job's parsed results are filed into the
Map when it ends, wherever it was started (`AssetStore::file_job_results`,
off the UI thread, in one transaction; nmap jobs keep their own scan import,
L1):

- **ffuf URLs by origin**, as the ffuf report import files them: under the
  TCP service whose host owns the URL's address or validated name on its
  port. An origin no service matches becomes a host and a service (source
  `ffuf job`) only when its host is one the job was pointed at; any other
  origin (a redirect target, a made-up URL) stays in the job and is named.
- **subfinder names** that validate and are at or under a domain the job ran
  on become hosts (name source `job`, no scan: they are never in the `No Open
  Ports Identified` group, §24). A name the Map already has gains the job's
  link, not a second host.
- **sslscan and nxc results** go under the Map's service on their host:port;
  without one they stay in the job (`kept in this job only`).
- **Scope** (user decision 2026-12-15): results enter the Map even for a
  host out of scope or excluded. Filing never reads or changes the scope and
  never sends anything; such rows show muted with their markers (§3.6: `×`
  excluded, no mark for out of scope) under the header's legend (§28), and
  every action on them goes through the ordinary scope check (out of scope
  asks first, excluded is refused). The job's own scope gate (confirm, queue
  and start, QA-530) is unchanged. The nmap import was not part of the
  decision and keeps its behaviour.
- **Idempotent**: filing a job again (`JobManager::file_in_map`) finds what is
  there; nothing is duplicated. Every record keeps its job: URLs, TLS and SMB
  rows by their job, hosts through `job_hosts` (schema v11).
- **The card** lists those jobs: a service's `Jobs` adds every job that filed
  there; a host's card gets a `Jobs` section (the jobs that filed it).
  `Enter` or a click on a job row opens that job in Jobs (selected, Output
  shown). Jobs › Results says what went in and offers `[ Show in Map ]`
  (`jobs.show_in_services`, `s`; row menu), which selects the first service or
  host filed.
- **Live**: a job that filed hosts, names or services reloads the Map's
  hosts at once (as an nmap import does); one that filed only URLs refreshes
  the paths. A host only a job filed reads `Sources job` (not `nmap`); a
  job named by its tool alone reads `#1 subfinder`, not `subfinder: subfinder`.

| Do | Keys | Mouse |
|---|---|---|
| Open a card's job in Jobs | `Enter` on the job row | click the row |
| Back from a job to the Map | `s`, `Enter` on Results, menu | `[ Show in Map ]`, row menu |

No new action and no new binding.

### 27.1 Tree schema (rule 10)

```text
Section "Jobs" (count: N)                                     #map/card/jobs
└─ ListItem "#12 ffuf: ffuf  Dec 14 10:02 · done"             #map/card/job/{id}
     {nav.confirm "Open job #12 in Jobs" (sends: nothing; opens
      #jobs/table/{id} with #jobs/lower Output; agent exposure: Free)}
Jobs › Results head (Jobs lens)
└─ Button "[ Show in Map ]" {jobs.show_in_services}           #jobs/lower/show-in-map
     (disabled: nothing in the Map; sends: nothing; agent exposure: Free)
```

The job label and tool are HEXE's or the user's; the skipped origins in the
Results line are validated host:port or host names from tool output
(target-controlled; escaped).

### Tutorial checklist: job results into the Map (playtest F4, 2026-12-14)

- Main tutorial:  none (the example project refuses external tools, so no job finishes there)
- First visit:    none
- Live tip:       none
- Practice:       none
- Last card/help: none (no new action; `jobs.show_in_services` is listed already)
- Data and test:  not needed; regression `crates/hexe-core/tests/f4_results_to_map.rs`, `assets/tests_f4.rs`, the card and Jobs tests

## 28. As built: the classic Services behaviours on the Map (ST0.d, QA-2776; 2026-12-15)

User decision 2026-12-14: the four Services behaviours the lens Map lost
with the classic shell come back on the Map.

1. **A batch follows the Map's filter.** `Run action on matching services…`
   (`target.services.batch`, palette) runs on the scanned services the Map's
   own `/` filter and `in scope` chip show (words, `name:`), collapsed hosts
   and those past the row cap included. The pick list's title names that
   filter (`Run on 5 shown · filter name:http in scope`); `hide:404` and
   `hide:static` hide paths, not services, so they are not named. A filter
   typed but not built yet is never guessed at: `The Map is updating · try
   again`. `No service shown` offers `{target.filter.clear}`. The Services
   chips (`open`, `closed`, `filtered`) have no Map twin: the Map never shows
   a closed port (2026-11-20).
2. **Hint line.** While a batch runs, the tree's hints lead with
   `{target.services.stop_batch} stop batch` (every width, the peek open
   too). On a service whose results can make a finding (weak TLS, SMB) the
   line offers `{findings.create_from} finding` after `run`.
3. **`Show discovered URLs`** is on the row menu for an HTTP service and for
   any other service once it has URLs (an SMB port's ffuf hits); the card's
   `URLs` section is listed for any service with URLs (core
   `graph::card`), `Enter` or a click opens the table.
4. **Scope legend and `Paths cut`.** The tree's column header carries the
   classic bottom note after its title: `No rules · all in scope` (no rule
   enabled) or `● in scope · ○ partly` (`*` / `o` with plain glyphs), then
   `Long paths cut` or `Paths cut` when one path was too deep or long for
   the map. All `text_muted`. What does not fit is left out whole, the path
   note first in its short form; where the legend does not fit beside the
   title (the tree column beside the card, 100 cells and up), the title
   `Host, service, path` gives way to it (the rows name themselves); a lone
   `Paths cut` is kept when not even the legend fits. A full map keeps its own cap row (`Map
   full`), so the header does not repeat it.

| Do | Keys | Mouse |
|---|---|---|
| Batch on what the Map shows | `/` filter, `{target.services.batch}` (palette) | click the filter prompt; palette row |
| Stop the batch | `{target.services.stop_batch}` (hint) | click the `stop batch` hint; `r` menu's first row |
| Finding from a service's results | `{findings.create_from}` (hint) | click the `finding` hint |
| A non-HTTP service's URLs | menu row, card `URLs` row + `Enter` | right-click › Show discovered URLs; click the card row |

No new action and no new binding.

### 28.1 Tree schema (rule 10)

The Map has no tree builder yet (ST5 ports it); these are the nodes it will
carry for ST0.d.

```text
Header "Host, service, path"                                  #map/tree/header
└─ Text "● in scope · ○ partly · Paths cut" (role: legend; HEXE's text,
     trusted; no action)                                      #map/tree/header/note
Status hints (tree focused)                                   #map/status/hints
├─ Button "stop batch" {target.services.stop_batch}           (while a batch runs;
│    sends: cancels the batch's queued and running jobs; agent exposure: none)
└─ Button "finding" {findings.create_from}                    (a service with a finding
     source; sends: nothing, opens the finding form; agent exposure: Free)
ListItem service row                                          #map/tree/service/{host}/{port}
  menu: MenuItem "Show discovered URLs" {target.urls.open}    (HTTP, or any service
     with URLs; sends: nothing; agent exposure: Free)
Palette row "Run action on matching services…" {target.services.batch}
     (acts on the Map filter's shown services; sends: nothing until the
      confirm; agent exposure: none)
```

The legend is HEXE's own text. The URL rows it opens are tool output
(target-controlled; escaped, as built in L6).

### Tutorial checklist: the classic Services behaviours (ST0.d, 2026-12-15)

- Main tutorial:  none (the example project runs no tool, so no batch, finding source or discovered URL exists there)
- First visit:    none (the legend explains the scope marks the Map tour already shows)
- Live tip:       none
- Practice:       none
- Last card/help: none (no new action; `target.services.batch`, `target.services.stop_batch`, `findings.create_from`, `target.urls.open` are listed already)
- Data and test:  not needed; regression `tools/target/tests/l10.rs` (batch on the Map filter, `stop batch` hint), `tests/s2.rs`, `tests/s7_ux.rs` (finding hint, URLs row), `tests/g1_polish.rs` (the note), `surface/tests/st0d.rs` (header at 80×24 and 200×60), core `graph/card_tests.rs`


## 29. As built: the nmap scan's typed fields and run from here (playtest H2, F3; PT-G2.3; 2026-12-15)

**H2.** "Scan with nmap…" keeps its four profiles (`Quick (top 1000)`,
`All TCP ports`, `Scripts + versions`, `UDP top 100`) and its confirm gets
`Edit command…` (`e`, the first extra). It opens §26's typed dialog with
the nmap fields of the Run a tool form (`docs/ux/jobs.md` §4.1:
`Detection`, `Speed`, `Ports`, `Discovery and output`), read back from the
profile's arguments (`Scripts + versions` ticks `Default set (-sC)` and
`Service versions`; `UDP top 100` picks `UDP top 100 (root)`). The targets
are the form's and are not editable here. The preview is nmap's command
for those targets; `Once` (or `Enter` in Raw arguments) shows the confirm
again with that command, `Edited for this run only`, and the root and slow
warnings recomputed from the arguments (`-O`, `-sS`, `-sU` need root;
`-p-` and `-sU` are slow). `Reset` is the profile's arguments; `Esc` goes
back to the confirm unchanged. No `Save for project`: profiles are not
saved per project. `-sC` is allowed here because the `Scripts` profile
offers it (typed into Raw arguments it is read back as that profile); in a
service action's dialog an added `-sC` is still refused (§26).

**F3.** `{path}`, the folder a run starts in, joins `{origin}`: the
built-in ffuf actions run `-u {origin}{path}FUZZ` (`/` by default, so
nothing changes for a plain run). `Run again from here…` on a found URL in
Jobs › Results (`docs/ux/jobs.md` §4.2) prepares the job's own action on
its service with the URL's folder and opens this dialog first, with a
`Target` row above the fields:

```
── Target ───────────────────────────────────────────────────────────
  Start in [/admin/                                        ]
── Matching ─────────────────────────────────────────────────────────
  …
── Command ──────────────────────────────────────────────────────────
/usr/bin/ffuf -u https://www.example/admin/FUZZ -w /lists/common.txt …
```

`Start in` is focused and is the one editable part of the target (the
origin is the service's). It is checked as you type (starts and ends with
`/`, no empty, `.` or `..` folder, URL path characters only, no `?`, `#`
or braces, 512 characters at most); a bad one is the line's problem and
blocks `Once` / `Save`. `Once` and `Save` prepare the run again from the
folder typed (a run from a folder always shows its confirm and never
offers "don't ask again"); `Reset` resets the command, not the folder;
`Esc` shows the confirm of the run as prepared. A click on the row
focuses it. An action whose command has no `{path}` (a user action, an
edited command without it) is refused with `this command has no {path}:
it cannot start from a folder`.

### 29.1 Tree schema (rule 10)

```text
Dialog "Edit command · <action> · <service>"                  #map/edit
├─ Group "Target" (F3, only when started from a folder)       #map/edit/target
│  └─ TextInput "Start in" (the user's text; validated)       #map/edit/target/path
├─ (the fields, Raw arguments, preview and buttons of §26.1)
Dialog "Run nmap: <profile>?"                                 #map/scan/confirm
└─ Button "Edit command…" {e}                                 …/edit
   └─ opens Dialog "Edit command · <profile> · <targets>" (§26.1 nodes, no "Save")
```

The dialog edits and sends nothing; agent exposure as §26.1 (the run
confirm stays outside the agent surface).

### Tutorial checklist: nmap's typed fields and run from here (H2, F3, 2026-12-15)

- Main tutorial:  none (the example project refuses external tools)
- First visit:    none (the `edit-command` tour of §26 covers the dialog, from every confirm)
- Live tip:       none (the `edit-command` tip of §26)
- Practice:       none
- Last card/help: none (`jobs.run_from_here` is listed in `[jobs]`; the dialog's actions are §26's)
- Data and test:  not needed; regression `tools/target/tests/g23.rs` (H2 and F3: preview = confirm = submitted command, Esc, snapshots at 80×24 and 160×45), core `actions/tests/f3.rs`, `actions/forms/tests.rs`

## Tutorial checklist

- Main tutorial:  chapter Map (**built [U9]**, `tour.md` §7 "Chapter Map": as written below, with the example project's words for steps 3, 4 and 6; reserved in `tour.md` §1; added to the script with U9, open question 6), after chapter 3 step 3 (which already says "it has its own short tour"). Steps, each `Lit · Words · completes when`:
  1. Look · `region(map tree)` · Every host HEXE has seen or scanned is here: host, then service, then path. · `tutorial.next`
  2. Press · `row(selected)` (a collapsed host) · `{target.expand}` opens a row; the ▶ arrow does too. · `target.expand`
  3. Look · `row(unseen)` · A dim row was found by a tool and nobody has requested it yet: it says unseen. · `tutorial.next` (**fix round:** the example project has this row, `/backup`)
  4. Do · `row(cart)` · Select `cart`: the red badge is a finding on it. · `selection is cart`
  5. Press · `pane(map, card)` · `{nav.confirm}` opens the card. · `nav.confirm`
  6. Look · `region(card next)` · Next lists what you can run. A grey row says why it cannot. Nothing runs until you press. · `tutorial.next`
  7. Press · `hint(map.show_in_traffic)` · `{map.show_in_traffic}` shows these requests in Traffic. · `map.show_in_traffic` then `view is traffic`
  Learned: `{target.expand}` expand · `{nav.confirm}` open the card · `{map.peek}` peek · `{map.show_in_traffic}` requests in Traffic. All steps use existing completion checks (`selection is`, `view is`); none adds one. Anchors the Map's render must record: `region(map tree)`, `region(map card)`, `region(card next)`, `row(unseen)`, `row(selected)`.
- First visit:    Map (shown when the first host exists, held during the tutorial, `tour.md` §11): the tree: host, service, path · move and expand (a harmless Press, `{target.expand}`) · the card and `{nav.confirm}` (look) · scope actions `{target.scope.include}` and a tool run `{target.run_action}` are look-only, nothing changes until you press · what `unseen` means. **Built [U8]:** the `map` tour in `crates/hexe-tui/assets/tutorial/tours.toml` (four Look steps over `region:map tree`, which the tree records with `region:map card` and `region:unseen row`; the scope and run verbs look-only).
- Live tip:       the first time a Next row is drawn with `!` → "`!` marks a tool that actively probes. HEXE shows the command and asks first." (short: "`!` probes the target · HEXE asks first.") **Built [U9]:** tip `intrusive` (moment `intrusive-next`) in `assets/tutorial/tips.toml`.
- Practice:       Find a path nobody has requested yet · hint: dim rows say `unseen` · done when: `selection is` the example project's unseen path. **Built [U9 fix round]:** task `unseen` in `assets/tutorial/practice.toml` (hint `Dim rows in the Map say unseen.`, check `selection is path /backup`), performed headlessly by `the_example_projects_unseen_path_is_in_the_map_and_its_task_ticks`.
- Last card/help: `lens.map` — go to the Map (the last card lists it with the other lenses); `map.peek` — peek the card of the selected row (never a hard-coded key).
- Masking (fix round): nothing to teach in a step; the row's own note (`click reveals` / `<map.reveal_value> reveal`) is the cue. No tip.
- Data and test:  the steps are in the tutorial data and the tutorial test passes (an anchor or action missing fails the headless run; the Map chapter must pass it before U9 is ticked). **Built [U9]:** chapter `map` in `assets/tutorial/chapters.toml` (between chapters 3 and 4), played by the headless keyboard run and the mouse-only runs (`mouse_tests.rs` plan rows `map`); its step 4 and 6 words fit the example project (no finding, no runnable action there: `tour.md` §7); step 3 lights its real unseen row `/backup` (fix round).

### Tutorial checklist: discovered URLs under the lens (UA1, MAP-01, 2026-11-26)

- Behaviour: opening a service's discovered URLs (card `URLs` row, row menu, palette) now draws the URL table (head, `2xx 3xx 401/403 5xx new` chips, rows, marks) in place of the tree (under 160 columns) or the card (from 160), the context line counting `N URLs`; `Esc` (`target.urls.back`) gives the tree back with the service row selected. Before, the table took the keys while the tree stayed on screen.
- Main tutorial:  none (no step opens the URL table). First visit: none. Live tip: none. Practice: none.
- Last card/help: none.
- Data and test:  none needed; regression `tools/target/surface/tests/ua1.rs` (80x24, 120x40, 200x60).

[UA2] Under the lens the URL table takes the tree's place at **every** width,
200x60 included (the classic "beside the tree from 160 columns" placement is
the classic shell's only), so the left column is the table, the right one the
selected URL's detail, as at 80 and 120 columns.

### Tutorial checklist: import rows unfold (UA2, MAP-03, 2026-11-26)

- Behaviour: `Enter` on a card's import row unfolds its whole command under it (or says no command was recorded); `Enter` again folds it; footer `Enter more` / `Enter fold`.
- Main tutorial:  none (no step stands on an import row). First visit: none. Live tip: none. Practice: none.
- Last card/help: none.
- Data and test:  none needed; regression `enter_on_an_import_unfolds_its_command_and_folds_it_again` (`tools/target/surface/tests/card.rs`).

### Tutorial checklist: the card reads the world (EG5, `entity-graph.md` §9, 2026-11-27)

- Behaviour: §7.6 (the card's facts, Methods, Params `+N elsewhere`, Canary, live refresh).
- Main tutorial:  chapter `map`, a new Look step after step 5 (`region:card facts`, else `region:map card`): "Facts: when HEXE saw this, which tools reported it and which scope rule covers it." · `tutorial.next` (EG5 review §10 item 9: the cart card has no claimed fact, so the words no longer name one). The existing Map steps keep their anchors and words (the cart row is a single-method path; its card title now reads `POST /api/v1/cart`). The optional multi-method step is **built** (EG5 D2, a Press step after step 3, so the Facts Look is now step 7): the example session sends GET, PUT and DELETE to `/api/v1/users/42`; the step selects that row, lights **that path's own row** (`row:/api/v1/users/42`, the tree naming each drawn row `Region::MapRow`; review item 14, so a stray click no longer moves the light) and completes on `{target.expand}` or its arrow. Its setup opens only `/api/v1` and what is below it (`target.expand_all` on that row), so `/static` stays as it was (item 15). Step 2's setup gives the tree the focus first (`target.show_site_map`, QA-EG5-9: a replay found the card focused).
- First visit:    the Map tour keeps its card and words (`region:context line`; review item 8). The card's Facts have **their own tour**, `map-facts` (one card, look only, `covered_by = "map"`): "A card's Facts say when HEXE saw a row, which tools reported it and which scope rule covers it. `{nav.confirm}` opens the card.", lit on `region:card facts` where the card shows beside the tree, else `region:context line`. It is due on a later visit to the Map than the Map tour's (`TourWhen::MapFacts`), so the two cards never come one after the other.
- Live tip: none. Practice: none (P5b only).
- Last card/help: none new (`graph.pivot_open` unchanged).
- Data and test:  `assets/tutorial/chapters.toml`, `tours.toml`; `Region::CardFacts` recorded by the card's render (`card_render::draw_lines`); played by the headless runs (`every_step_plays_at_*`, `every_tour_and_practice_anchor_resolves`, the mouse plan's `map` rows shifted by one) and `card_world::the_card_records_its_facts_region`.

### Tutorial checklist: certificate names on the card (playtest I2, I3, 2026-12-13)

- Behaviour: §21 (name rows, their menu, `+N more`, the preview before an all-names copy, the issue colours, the first use).
- Main tutorial:  none (the example project runs no sslscan, so no card has the section).
- First visit:    none.
- Live tip:       none (the row's own verb `copy…` in the status line is the cue).
- Practice:       none.
- Last card/help: none (the palette lists `target.services.copy_hosts_line`, `target.services.copy_hosts_command` and `map.copy_cert_name`; no key is named).
- Data and test:  not needed; regression `tools/target/surface/tests/cert_names.rs` (the preview by keys and mouse at 160×45 and 80×24, `+N more`, the focus cue).

### 30. Tree schema (ST5, as built)

Target's views (the Map lens: tree, card, preview, the opened exchange; Scope;
Credentials; the Services view and its URL table) as nodes, built by
`crates/hexe-tui/src/tools/target/nodes.rs`, pinned by
`tree__map__{surface,scope,creds,empty}` and the captures
`docs/design/captures/tree__map__*.txt` (the WP-01 variant has its base
state's tree). Keys after `#`; `«…»` is the target's text. Ported as it is (no
visual change). Each pane nests one node per context of its chain, so the
focus path's chain is the view's exactly.

```text
Lens(map) "Map" = <view> ctx=target                                #map
├─ Region "Map" ctx=services → Group ctx=sitemap → Group ctx=list   #tree/sitemap/list
│  └─ Tree "Map tree" ctx=map_tree count=N@first                    #rows
│     ├─ TreeItem «label» = «detail» [selected, expanded|collapsed] #row-<hash of host/port/path/method>
│     │  └─ Button "Expand"|"Collapse" {target.toggle_row}         #toggle
│     └─ TextInput "Filter" ctx=text_input (while open)             #filter
├─ Region "Card" ctx=list → Article "Card" ctx=map_card             #card/lines
│     Heading <section> | Paragraph <fact> = «value» | ListItem «row» #line-<hash of the line's key>
├─ Region "Preview" ctx=list → Document "Request preview" ctx=map_card   #preview/request
│  (out of the brief glance) Region "Preview" ctx=list → Article "Request preview" ctx=map_card
│     → RequestView | ResponseView ctx=editor (the message role)    #preview/lines/request|response
├─ (exchange) Region "Exchange" ctx=list → Article ctx=map_card
│     → RequestView | ResponseView ctx=editor                       #exchange/lines/request|response
├─ (Scope) Region "Scope" ctx=scope_rules → List "Rules" ctx=list   #scope/rules
│     ListItem <rule>                                               #include-<n> | #exclude-<n>
├─ (Credentials) Region ctx=credentials → List ctx=list             #credentials/list
│     ListItem <label> = <kind> — secret set|not set                #cred-<id>
├─ (Services) Region "Services" ctx=services → List "Service tree" ctx=list   #services/hosts
│     ListItem «row» → Button Expand|Collapse; TextInput "Filter"   #row-<hash>
│  Region "URLs" ctx=services → Group ctx=list → Table ctx=service_urls   #urls/list/table
│     Row "Columns" → ColumnHeader "St" | "Size" | "Words" | "Lines" | "Type" | "Path"
│        [selected: the sorted one; Path carries newest = "newest"; hidden when the width sheds it]
│        {target.urls.sort_by.<column> (agent=read)}                 #header/<col>
│     Row «url» | "<n> URLs"                                        #url-<id> | #group-<first id>
│  Region "Detail" → Document "Service detail"                      #detail
├─ Toolbar "Controls" → Button <action title> {<action>}            #controls/<action id>-<hash>
└─ Dialog <modal title> = <kind> [modal] ctx=text_input             #modal
   └─ Field(path) "Path" = «typed» — «last Tab's names»? [focused] {field.complete}   #path   (a path prompt; rule 12)
```

**Path prompts complete (rule 12, 2026-12-20).** Every path prompt
(Import scan…, Import / Export scope rules, the wordlist's `Choose
file…`) holds a `Field(Path)`, so Tab completes it, not only Import
scan…: a Tab that would change nothing does nothing (the prompt has one
field). Each keys line says `Tab completes`; the wordlist's now reads
`Enter saves to config.toml · Tab completes · Esc cancels` (56 cells).
Tutorial checklist: none in every row (no tutorial step imports or
exports a file; the keys line names Tab); test
`tools/target/tests/l8.rs` (`every_path_prompt_completes`).

**Controls** are the buttons Target draws inside laid-out text (the card's
crumbs and Show in Traffic, filter chips, sort headings, a modal's fields and
buttons): read back after each frame and listed by the next frame's and the
dispatcher's tree (the Settings pattern). Every press the frame records is
placed as the node registered for it; a modal's regions are adopted as their
nodes after the shared modal code drew them. Nothing is offered to agents.

## Tutorial checklist: removing from the Map (playtest J1, 2026-12-13)

- Behaviour: §22 (`map.remove` asks and removes a host, service or path; `map.restore` is the one undo; captured traffic stays).
- Main tutorial:  none (the tutorial removes nothing from its example project; a learner who did would lose the rows later steps light).
- First visit:    none.
- Live tip:       none (the dialog says what stays and how the row comes back).
- Practice:       none.
- Last card/help: none (the palette lists `map.remove` and `map.restore`; no key is named).
- Data and test:  not needed; regression `tools/target/surface/tests/remove.rs` (dialog by keys and mouse at 80×24 and 160×45, the menu rows, the undo), core `assets/tests_remove.rs`.

## 31. As built: layout E2, hosts on the left bar (MAP-E2; Glamour round 2026-12-21)

The user's pick of the Map prototype round 2 (`docs/design/map-layouts.md`,
layout **E2**; feedback F5, F6 and F8 in the round's log). It replaces the
layout of §2 and §9 from 100 columns; under 100 the Map keeps one column
(§31.6). Nothing in the engine changed: the rows, the card and the preview
read what they read before.

```text
 ← Places      Map hosts │ / filter                    │ shop.localhost:8443 · endpoint · in scope
 8 hosts · 1 in scope    │  all  • visited 12  ◌ found 3   │  → Recast ^R   → Ritual  Traffic  Copy URL  × Exclude  Points
                         │   ▼ https 8443  “Shop”  2·4  35 │─ Request · GET /api/v1/cart ─────────────────
 [x] http(s)           6 │     ▼ /api               2xx 20 │ GET /api/v1/cart HTTP/1.1
 [x] smb               2 │       • /v1/cart         2xx 12 │ Host: shop.localhost:8443
 [x] ssh               3 │       ◌ /v1/admin  found by ffuf import 403
                         │   ▶ ssh 22  OpenSSH 9.7p1       │ …
▸● shop.localhost     35 │   ▶ smb 445  signing off        │─ Facts ──────────────────────────────────────
 ○ auth.localhost      8 │                                 │ Requests    12 · 2xx 12
   10.0.0.7              │                                 │ Methods     GET POST
                         │                                 │
  Scope rules        4 › │                                 │
  Credentials        – › │                                 │
```

### 31.1 Hosts page (left bar)

The Map supplies a **page** to the left bar (`semantic-tree.md` §8.2) while
its surface view shows and at least one host is known: `← Places` (back to
the places; `map.hosts` brings the page back, and so does leaving the Map and
coming back), the count line (`8 hosts · 1 in scope`, `5 of 8 hosts` while a
filter hides some), the **service kinds** checklist with counts (`http(s)`,
`smb`, `ssh`, `database`, `mail`, `rdp/vnc`, `other`; only while more than one
kind is known; unchecking hides those services, and a host with none left),
the **hosts** with their scope mark and requests (group headers of §24
included; a `┃` thumb in the last column when they do not fit), and at the
bottom the Map's other views, `Scope rules N ›` and `Credentials N ›`. The
context line's view switcher is not drawn while the page is (the page says
it).

The page asks 31 cells from 150 columns and 24 under (the shell clamps it to a
third of the terminal). It is not drawn under 100 columns or while the left bar
is hidden; the hosts are then the top level of the rows, as in §3.

**One cursor.** A host on the page is the Map's selected row: every verb
(include, exclude, run, show in Traffic, remove) acts on it as it did in the
tree. With the page drawn the rows pane lists the **shown host** only (the
selected row's host): its services, one indent step less. The shown host is
always open; folding it does nothing. In a Map of more than 5 000 rows a
folded host is not opened by merely walking past it (a build per host would
not keep up): the rows pane says `{target.expand} or a click opens this
host`.

### 31.2 One column: services and paths

Each service is one row, `https 8443`, `smb 445`, `ssh 22` (the service's
name before its port; the name nmap gave it when HEXE has no short one), with
a short fact in its detail: an SMB server's signing, a Redis without auth, an
SMTP that answers VRFY, else the page title of a web service (`“Shop”`). An
http(s) service expands its path tree under itself (F5).

*Deviation from the prototype:* the prototype drew a non-http service's fact
on a second line. As built every row is one line (the fact stands in the
row's detail), so the selection, the scroll bar and the minimap count rows,
not lines.

### 31.3 Visited and found (F6)

A path that was **requested** is marked `•`; one a tool only **found** (an
ffuf or scan import) is marked `◌`, drawn dim, and says who found it:
`found by ffuf import 403` (before: `unseen · ffuf import 403`). The mark
stands where a folder's arrow would be, so it costs no column; a folder keeps
its arrow. Plain glyphs: `+` and `?` (`*` and `o` are the scope marks).

The rows' first line holds the chips `all · • visited N · ◌ found N` (the
shown host's counts with the page, all hosts' without it). They filter the
rows: `visited` hides the found-only paths, `found` keeps them and the
folders that lead to them. The chosen chip is bold and underlined. The scope
legend (`● in scope · ○ partly`, `No rules · all in scope`) stands flush
right where it fits; the column titles `Req`, `Status`, `Sev.` are gone.

In the tree this is a **state**, not text: a requested path's `TreeItem` is
`visited` (`NodeState::VISITED`, new in the core vocabulary; AT-SPI: the
visited state), a found-only one is not and carries `found by …` as its
value.

The `Status` column is text: `2xx` for one class, `2·3·4` for several, each
class in its colour (the §3.5 bar is gone; without colour the text says the
same).

### 31.4 Card: action row, message, facts

Under the card's line the **action row** offers what the selected row can do,
most used first: `→ Recast` (the filled one, with its live key), `→ Ritual`,
`Traffic`, `Copy URL`, one scope verb (`× Exclude` on an in-scope row, else
`● Include`), `Run…` (hosts and services), `Points` (the insertion points of
the path's newest request, in Recast; nothing is sent), then `Tag…` and
`Note…` while the entity has none (§31.5). The card's own line above it
keeps the title, the kind and the scope word. A verb that cannot act is
disabled (`Traffic` on a row without requests, `Points` on a path nobody
requested). Short of room the row sheds `Note…`, `Tag…`, `Points`,
`Copy URL` (first as `Copy`), `Traffic`, the scope verb, `Run…`,
`→ Ritual`; `→ Recast` loses its key and never drops. The row is
not drawn while the card is drilled in (the verbs act on the tree's row).

The **request preview** (the shared message role) comes next and takes the
room; the **sections** stand under it, at most 35 % of the body (at least
three rows). Tab order follows: rows, preview, sections. Under 100 columns
the card opened over the body keeps §7.5: sections first (up to 60 %), the
preview under them; it has the action row too.

### 31.5 What the card no longer repeats

- The Next rows `recast #n`, `ritual on #n`, `these requests in Traffic` and
  `insertion points on #n` are gone from the tree row's own card: the action
  row has them. A drilled-in card (a param, a cookie, a finding's request)
  has no action row and keeps its rows.
- The rows of a tool that is not installed become one muted line:
  `install nxc for 3 more actions here` (several tools share the line: `install nxc, ffuf for 5 more actions here`).
- An empty `Tags` or `Note` row takes no line: the action row's `Tag…` and
  `Note…` open the dialogs instead (as the row's menu and the palette do).
  A set tag or note is its row in Facts as before, and its button leaves
  the action row.
- A Next rule with nothing left under it is not drawn.

### 31.6 Narrow terminals

The card stands **beside** the rows while the Map's own area is at least 93
cells (a 118-column terminal less the page); the rows take 48 cells from 150
columns and 38 under (a dragged splitter keeps its share). Under that the
card stands **under** the rows (the rows 45 % of the height, at least 8),
its line a rule. Under 100 columns nothing changed but the rows' look: one
column, the hosts in the tree, `{map.peek}` peeks, `{nav.confirm}` opens the
card (which has the action row too).

Checked at 80×24, 100×30, 120×40 and 173×53.

### 31.7 Keys

No new default chord. With the page drawn `{nav.focus_next}` goes page →
rows → preview → sections → page. On the page the arrows, PgUp/PgDn, Home/End
walk the hosts; `{nav.confirm}` and `{target.expand}` go into the shown
host's rows; `{target.collapse}` from a service row goes back to its host on
the page. `{shell.rail_focus}` puts the keys on the page from anywhere. The
Map opens with the keys on the rows, also while a host is the selected row:
the first `{nav.down}` goes into its rows (nothing to press first). A click
on a host puts the keys on the page; a double click goes into its rows.

New actions (palette; chords are the user's call, `keybindings.md` §3.11):
`map.places`, `map.hosts`, `map.kind.<kind>`, `map.seen.all|visited|found`,
`map.insertion_points`.

### 31.8 Tree schema (rule 10)

Added to §30. Keys after `#`; `«…»` is the target's text.

```text
Lens(map) "Map"                                                      #map
├─ Toolbar "Paths shown"                                             #seen
│  ├─ Button "Hosts" {map.hosts}            (after ← Places)         #hosts
│  ├─ Button "all" [expanded: chosen] {map.seen.all}                 #all
│  ├─ Button "visited" = N [expanded] {map.seen.visited}             #visited
│  └─ Button "found" = N [expanded] {map.seen.found}                 #found
├─ Region "Map" … Tree "Map tree" count=<the shown host's rows>      #tree/…/rows
│     TreeItem «label» = «detail» [visited, selected, expanded|collapsed]
│        a service reads «smb 445»; a found-only path lacks `visited`
│        and its value says «found by ffuf import 403»
├─ Toolbar "Actions"        (a host, service or path is selected)    #actions
│  ├─ Button "→ Recast" {message.send_to_recast, primary}            #recast   (paths)
│  ├─ Button "→ Ritual" {message.send_to_ritual}                     #ritual   (paths)
│  ├─ Button "Traffic" [disabled: no request] {map.show_in_traffic}  #traffic
│  ├─ Button "Copy URL" {message.copy_url}                           #copy     (web)
│  ├─ Button "Include"|"Exclude" {target.scope.include|exclude}      #scope
│  ├─ Button "Run…" {target.run_action}                              #run      (hosts, services)
│  ├─ Button "Points" [disabled: no request] {map.insertion_points}  #points   (paths)
│  ├─ Button "Tag…" {graph.tag_add}         (no tag yet)             #tag
│  └─ Button "Note…" {graph.note_edit}      (no note yet)            #note
└─ … (§30)

Bar(left) › the Map's page                                            #rail
├─ Button "Places" {map.places}                                      #rail/map-back
├─ Region "Map hosts" ctx=target                                     #rail/map-hosts
│  ├─ Status "Hosts" = "8 hosts · 1 in scope"                        #count
│  ├─ Group "Service kinds"                 (more than one kind)     #kinds
│  │  └─ CheckBox "smb" = on|off — "2 services" {map.kind.smb}       #<kind>
│  └─ Group ctx=services → Group ctx=sitemap → Group ctx=list
│     └─ List "Hosts" ctx=map_tree count=N@first                     #hosts
│        {mouse.map_hosts_scroll_down / _up, navigation: the wheel}
│        └─ ListItem «host» = "35 requests" — "in scope"
│           [selected: the shown host; focused: the keys are here]
│           {mouse.map_select_row}                                   #row-<hash>
│           (a group header: ListItem "No open ports" [expanded|collapsed])
└─ Group "Map views"                                                 #rail/map-views
   ├─ Button "Scope rules" = N {target.show_scope}                   #scope
   └─ Button "Credentials" = N|– {target.show_credentials}           #creds
```

The host list nests the rows pane's contexts, so the focus path's chain on
the page is the rows' chain: the same keys act on a host there. Target-
controlled text: host names, service titles and facts, paths, the `found by`
source. Nothing here is offered to agents (the default); the scope verbs and
`Run…` never are.

The chips and the action row are drawn by the `Toolbar` role
(`ui/roles/toolbar.rs`); the page through the bar role's `Form::draw`. No new
`HitTarget` kind.

### Tutorial checklist: layout E2 (MAP-E2, 2026-12-21)

- Main tutorial:  changed words only: the `unseen row` step now reads `A dim ◌ row was found by a tool … it says found by. A • row was requested.` (`chapters.toml`); its anchor (`region:unseen row`) and completion are unchanged.
- First visit:    changed words only: the Map tour's card ends `A dim ◌ row was found, not requested.` No step for the hosts page: the tour must read the same at 80 columns, where the page is not drawn, and the page's rows name themselves.
- Live tip:       changed words only: `untagged-host` says `Click Tag…` (the action row), no new tip (the chips carry their counts; `install <tool> for N more actions here` is its own hint).
- Practice:       changed way only: `tag-host` is done from the action row's `Tag…` (the empty `Tags` row is gone); its hint and completion are unchanged. The `unseen` task's hint reads `Dim ◌ rows in the Map say found by.`
- Last card/help: none new (the palette lists the `map.*` actions; no key is named).
- Data and test:  the example project needs nothing new; `tutorial/headless_tests.rs` green.

## 32. As built: Map sources, the file browser of a share (MAP-SRC; Glamour round 2026-12-21, variant D)

The user's pick of the Map sources prototype ("Build d for real", feedback
F8–F13; pictures `map-sources/round3`). The engine side is
`docs/arch/remote-tree.md`: one store of what tools listed, merged per folder,
and a gate every browse run passes. **Nothing here crawls** (F9: no
`spider_plus`): a listing is one folder, asked for by one press.

### 32.1 Shares under their service

A share a tool listed (`nxc --shares`, an import) is a row under its service,
before the service's paths:

```text
   ▼ smb 445  Windows Server 2019 · 8 shares · 5 readable
         ADMIN$  no access                      muted
       • Finance$  read                         • its top folder is in the store
       • IT  read · write                       write is the warn tail
       ◌ Scans  read                            ◌ nobody listed it yet
         IPC$  not a disk share · IPC
```

A service with shares shows them without a press. The row's one verb is
**Browse** (the action row's filled button, `{shares.open}`, `{nav.confirm}`,
`{target.expand}`, a double click). Its card is the share's facts from the
store: what each account that looked may do, type, remark, whether opening it
sends anything, how many folders are not opened, interesting names, changed
entries, the UNC path. The Map's text filter finds a share by its name.

### 32.2 The browser

Entering a share puts the browser in the rows' and the card's place; the hosts
page stays on the left bar.

```text
 / filter…                                                              7 entries
 ← services  fs01  › Finance$  › Backups              Re-list  Find ^F  Download…  Copy path
 all  changed 4  interesting 3  not opened 2                 as CORP\svc_backup · read
 Archive\   │     Name                    Size     Modified │ ERP_2026-12-21.bak
 Backups\   │     2025\                      — 14 Dec 02:00 │
 Invoices\  │  ~  2026\                4 items 14 Dec 02:00 │ Change     new at the last listing
 Payroll\   │   ◆ ERP_2026-12-14.bak   4.3 GiB 14 Dec 02:00 │ Size       4.5 GiB · 4831838208 bytes
 Reports\   │ ▸+◆ ERP_2026-12-21.bak   4.5 GiB 21 Dec 02:00 │ Kind       ◆ backup · the name looks
            │  −  old-notes.txt          911 B 14 Dec 02:00 │            like a backup or a dump
            │                                               │ UNC        \\192.0.2.20\Finance$\
 4 of 7                   listed 21 Dec 14:40 by nxc as corp\svc_backup · from the store, no request
```

- **Path row.** `← services` (back), the host, then one crumb per folder from
  the share down; a click goes there. The shown folder is the "on" one. When
  the path is long the middle crumbs give way first. The verbs stand right of
  the path, or on their own row under it when both do not fit (F12: they no
  longer fall off).
- **Chips.** `all · changed N · interesting N · not opened N` (and `find N`
  while a find shows). A chip other than `all` is a flat answer over the whole
  share, from the store. Right: the account and what it may do.
- **Parent column** (from 110 cells of Map width): the entries beside the
  shown folder, the shown one marked; at a share's top the service's shares.
  It scrolls to keep the shown folder in sight. A click on a folder goes there.
- **Listing** (the `Table` role): the gutter holds the change mark, always
  (decision 1): `+` new, `−` gone, `~` changed. A gone entry stays, struck and
  dimmed, until the next re-list of its folder (decision 2). After the gutter a
  flag: `◆` a name worth a look, `↓` downloaded. Folders end in `\`; their size
  cell says `4 items`, `—` (never opened), `denied`, or `⠋ listing`. A file
  being fetched says `⠋ fetching`. `Modified` goes when the listing is under 58
  cells (a 100-column terminal); the selected entry's time then stands in the
  footer.
- **Details** (from 64 cells): the selected entry. Values wrap under
  themselves, a path breaks after `\` and `/`, nothing is cut; under 36 cells
  the labels go and the values stay.
- **Footer.** `4 of 7`, and where the rows came from: `listed <when> by <tool>
  as <account> · from the store, no request`, or the listing under way.
- **Row 0** stays the app's context line; its field is the find.

Empty states say what to do: `Not listed yet` (re-list asks), `Access denied`
with the server's status and the account, `Empty folder`, `Nothing changed
here`, `No name matches`.

### 32.3 What sends a request, and what asks

| Press | From the store | Sends |
|---|---|---|
| open a share, walk listed folders, the crumbs, the parent column | yes | nothing |
| the chips, the find (`{find.open}`, `{nav.search}`) over every listed share | yes | nothing |
| open a folder nobody listed, `{shares.relist}` | | one `nxc --dir` for that folder |
| `{shares.download}` | | one `nxc --get-file` |

Every run is checked by the engine's gate first (`prepare`, which sends
nothing), then:

- **A listing is confirmed once per host, share and account** (decision 4).
  The dialog shows the exact command (`«cred:label»` where the secret would
  be), the account, the scope word. Its `Account…` button asks again as the
  next account (guest, null, the stored passwords and NTLM hashes); nothing
  runs in between. The leave ends when another host is selected or the Map is
  left. A host that is not in scope asks every time and says so.
- **A download asks for every file** (decision 3) and names where the
  evidence goes: `evidence/<host>/<share>/<path>` in the project, never a path
  the target chose, with its SHA-256 in the details afterwards.
- A share nobody listed yet asks for its first listing as it opens.

A run that fails says so in a toast and leaves the browser where it was.
Opening a never-listed folder goes into it when its listing arrives, if the
selection is still on it.

### 32.4 Keys

No new default chord (decision 5). In the browser the list keys walk the
rows; `{nav.confirm}` and `{target.expand}` open the selected entry (a hit of
a chip: its folder, the entry selected); `{target.collapse}` and `{nav.cancel}`
go up one folder, out of a chip, and from the share's top back to the
services. `{find.open}` and `{nav.search}` open the find; in it the arrows walk
the hits, `{nav.confirm}` keeps them, `{nav.cancel}` closes it.
`{nav.focus_next}` moves between the hosts page and the browser. The Map's row
verbs (include, exclude, run, remove) answer `Esc back to the services first`:
no hidden row is acted on.

New actions (palette; chords are the user's call, `keybindings.md` §3.11):
`shares.open`, `shares.close`, `shares.up`, `shares.relist`,
`shares.download`, `shares.copy_path`, `shares.show.all|changed|interesting|not_opened`.

### 32.5 Tree schema (rule 10)

Added to §30 and §31.8. Keys after `#`; `«…»` is the target's text.

```text
Region "Map" … Tree "Map tree"
   TreeItem «Finance$» = «read»              (a share: RowKind::Share)   #row-<hash>
Toolbar "Actions"                            (a share is selected)       #actions
└─ Button "Browse" {shares.open, primary}                                #browse
Region "Card" … Article "Card"               (a share is selected)
   Paragraph "Access" = «READ  as corp\svc_backup»                       #share-fact-<n>

Lens(map), while the browser shows (in place of seen, tree, actions, card, preview):
├─ Toolbar "Path"                                                        #share-path
│  ├─ Button "Services" {shares.close}                                   #back
│  ├─ Label «fs01.corp.acme.test»                                        #host
│  └─ Button «Backups» [expanded: the shown folder] {mouse.shares_crumb} #crumb-<n>
├─ Toolbar "Entries shown"                                               #share-show
│  ├─ Button "all" [expanded: chosen] {shares.show.all}                  #all
│  ├─ Button "changed" = N {shares.show.changed}                         #changed
│  ├─ Button "interesting" = N {shares.show.interesting}                 #interesting
│  ├─ Button "not opened" = N {shares.show.not_opened}                   #not opened
│  ├─ Button "find" = N [expanded] {mouse.shares_find}  (a find shows)   #find
│  └─ Label «as CORP\svc_backup · read»                                  #account
├─ Toolbar "Share actions"                                               #share-verbs
│  ├─ Button "Re-list" [disabled: a chip shows] {shares.relist}          #relist
│  ├─ Button "Find" {find.open}                                          #find
│  ├─ Button "Download…" [disabled: not a file] {shares.download}        #download
│  └─ Button "Copy path" {shares.copy_path}                              #copy
├─ List "Beside" count=N                                                 #share-beside
│  └─ ListItem «Invoices» [selected: the shown folder]
│        {mouse.shares_parent, primary; folders only}                    #beside-<n>
├─ Region "Share browser" ctx=target → … (the rows' chain)               #shares
│  └─ Table "Listing" = «\\192.0.2.20\Finance$\Backups» count=N@first    #listing
│     ├─ Row "Columns": ColumnHeader "Flag" "Name" "Size" "Modified"     #header
│     ├─ Row «ERP_2026-12-21.bak» = "new"|"gone"|"changed"
│     │     [selected, focused] {mouse.shares_select, primary}           #entry-<id>
│     │     Cell = "interesting"|"downloaded" · Cell = «name» ·
│     │     Cell = «4.5 GiB» · Cell = «21 Dec 02:00»
│     └─ SearchBox "Find" = <text> ctx=text_input [focused]  (while open) #find
└─ DescriptionList "Details" = «the selected entry's name»               #share-details
   └─ Term "Size" · Definition «4.5 GiB · 4831838208 bytes» …            #term-<n> #def-<n>
```

The listing nests the rows pane's contexts, so the same keys act in it.
Target-controlled text: share, folder and file names, sizes and times, the
server's status of a refused folder, the remark, account names a tool
printed. **No action of the browser is offered to agents** (the default
exposure): opening a folder can list it on the target, and a re-list or a
download always does. The dialogs are the app's `Dialog` role.

The path, the chips and the verbs are drawn by the `Toolbar` role, the
listing by the `Table` role (new tone `Gone`: muted and struck, for an entry
that is no longer there); the parent column and the details are laid out in
`shares_render.rs` and placed as their nodes. No new `HitTarget` kind: a row
is `HitTarget::Row` of the listing (pane 8) or the parent column (pane 9).

### 32.6 MAP-E2 follow-ups built with it (2026-12-21)

1. **One marker column.** A path row's scope mark is drawn only where it
   warns (out of, or excluded from, a scope its parent is in). Under a host
   that is partly in scope every path used to carry `●` beside its `•`/`◌`.
2. **The rows column grows with the width**: 40 % of the Map's area, never
   under 48 (38 under 150 columns), and the card keeps at least 72 cells
   (QA-3084 point 1).
3. **Next rows that repeat the action row are gone**: a found path's `request
   it · send to Recast` is the row's `→ Recast` (QA-3084 point 3). With the
   keys on the hosts page the status line names the page's keys (`its rows`,
   include, exclude, run; QA-3084 point 5).

### Tutorial checklist: Map sources (MAP-SRC, 2026-12-21)

- Main tutorial:  none. The tutorial's example project has no SMB service, and a made-up share in it would teach on data the user cannot reproduce without a file server; the Map chapter is unchanged.
- First visit:    none. The Map tour must read the same on every project; share rows exist only after a share listing.
- Live tip:       none new. The share row names its verb (`Browse` with its key on the action row) and the browser's empty states say what the next press does and whether it sends anything.
- Practice:       none (no share in the example project to practise on).
- Last card/help: none new (the palette lists the `shares.*` actions; no key is named).
- Data and test:  the example project needs nothing new; `tutorial/headless_tests.rs` green.

## 33. As built: NFS exports and the FTP root in the same browser (MAP-SRC2; 2026-12-22)

The user, F14 ("Map browser with nxc NFS too? … Yes plus ftp") and F15 (NFS stays
on nxc; the confirm says what nxc does). The engine side is
`docs/arch/remote-tree.md` §9. **The browser of §32 is unchanged and knows no
protocol**: what differs is words, taken from the root's kind, and three things
taken from the root's source (the logins, the command, the lines of the
confirm).

### 33.1 Rows

```text
   ▼ ftp 21  vsftpd 3.0.5 · 1 FTP root · 1 readable
       ◌ /  read
     rpcbind 111
   ▼ nfs 2049  2 exports · 2 readable
       ◌ /export/data  read · write
       ◌ /srv/backup  read
```

- Exports appear after `Run ▸ nxc: NFS exports` on the nfs or rpcbind row; the
  FTP root after `Run ▸ nxc: FTP anonymous login` (or the password login) worked.
  Both are ordinary tool runs with their own confirm.
- The card says `export` or `FTP root` where a share's says `share`, and its
  path fact is `URL` (`nfs://host/export/data`, `ftp://host/`) where a share's
  is `UNC`. An export's remark is the server's access list.
- `Browse`, the chips, the find, re-list, download and copy path are §32's.

### 33.2 The question

The first listing of a root and every download ask, as in §32.3. The dialog's
lines are the same, with the kind's word (`Asked once for this export, until
you leave the host.`), then **what the source says about this run**:

| Run | Extra line |
|---|---|
| NFS, any | `nxc also runs its own extra NFS check on each call: it tests whether the server lets it reach files outside the export. HEXE does not use that access.` |
| FTP as anonymous | none |
| FTP as a stored login | `FTP is not encrypted: these credentials will cross the wire in cleartext.` |

The account picker (`Account…`) offers what the source takes: a share `guest`,
`null` and stored passwords and hashes; an FTP root `anonymous` and stored
passwords (never a hash); an export has one login (`no login`) and no button.

### 33.3 Tree schema (rule 10)

Added to §32.5. The confirmation is an app overlay outside the tree, so while
one is open the browser says it in words:

```text
Lens(map), while the browser shows and a confirmation of it is open:
└─ AlertDialog «Browse /export/data on nas.corp.acme.test?»              #share-ask
   ├─ Paragraph «As no login · in scope»                                 #ask-line-0
   ├─ Paragraph «Lists one folder per press. No file is read.»           #ask-line-1
   ├─ Paragraph «Asked once for this export, until you leave the host.»  #ask-line-2
   ├─ Paragraph «nxc also runs its own extra NFS check on each call: …»  #ask-line-3
   └─ Code "Command" = «/usr/bin/nxc nfs 192.0.2.30 --share=… --ls=/»    #ask-command
Table "Listing" = «nfs://192.0.2.30/export/data»                         (the path in the kind's shape)
TreeItem «/export/data» = «read»   (an export or FTP root: RowKind::Share, as a share)
```

The node offers **no action**: the answer is the user's, in the dialog, and
nothing of the browser is offered to agents (§32.5). Its text holds target
names (the root, the host, a folder), so it is marked untrusted. Tree snapshots:
`tree__sources_nfs_ask_120x40`, `tree__sources_ftp_ask_login_120x40`.

### Tutorial checklist: NFS and FTP sources (MAP-SRC2, 2026-12-22)

- Main tutorial:  none. As for MAP-SRC: the example project has no file service, and a made-up export would teach on data the user cannot reproduce.
- First visit:    none. Root rows exist only after a tool listed them.
- Live tip:       none new. The row names its verb (`Browse`), the confirm says in plain lines what is sent and what nxc also does.
- Practice:       none (nothing in the example project to practise on).
- Last card/help: none new (no new action: the browser's `shares.*` actions act on every kind of root; the three new `Run ▸` entries are catalogue actions).
- Data and test:  the example project needs nothing new; `tutorial/headless_tests.rs` green.

## 34. Paths an API description names (OPENAPI; 2026-12-30)

`Import API description…` puts every operation of an OpenAPI or Swagger file on the
Map as an unseen path with its methods. Spec, form, tree schema and tutorial
checklist: `openapi-import.md`.

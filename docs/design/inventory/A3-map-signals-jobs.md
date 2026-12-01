# L3 — Map, Findings, Signals, Jobs, Extensions/plugin tabs, Settings (UI inventory)

Lane L3 of the 2026-11-27 inventory. Code read at `design-overhaul` worktree (= main @ `1140e381`).
Paths relative to `crates/hexe-tui/src/` unless noted. **Code research only, nothing run.**
Baseline compared: `docs/ui-audit/2026-11-24/inventory.md` §10–13, §15–16 and `audit/g10..g16`.
Line refs: `R` render fn, `H` action handler. "chain" = keymap context chain, innermost first (`global` implied).

Since the old audit (2026-11-24), 57 commits touched this scope: **UA1** (URL table, canary scroll),
**UA2** (pivots/evidence → request for Map, Scanner, Findings, Canary, Oracle), **TV1–TV6a** (tab registry,
`TabId`, per-tab `TabDescriptor`, plugin tabs, `Resizable` capability split off `ToolView`),
**PL1/PL2** (layout tree; Scanner/Canary now on it), **K3** native `hexe-oracle` backend in config,
**M8** scanner OOB checks, **Scry** A/B compare marks in Scanner.

---

## 0. Shared plumbing (scope-wide)

### 0.1 `ToolView` trait — UI-relevant methods (`tools/mod.rs:1306`)

| Group | Methods (default behaviour) |
|---|---|
| Identity | `id`, `title` (descriptor title), `plugin_spec`/`plugin_tab`/`plugin_tab_mut` (None for built-ins), `tab_warn` (tab-bar warn mark) |
| Context / keys | `tool_context`, `pane_chain(pane)`, `focus_chain`, `modal_keys(wide)`, `modal_window`, `captures_keys`, `modal_open`, `hints() -> &'static [Hint]`, `held()` |
| Panes / focus | `panes`/`panes_mut` (`PaneSet`), `pane_rects`, `focus_next/prev`, `focus_pane`, `focus_at_edge`, `focus_edge`, `focused_title`, `scroll_pane`, `focused_editor` |
| Resize (TV6a) | `resizable()`/`resizable_mut()` → `&dyn Resizable` (`mod.rs:1967`: `split_ratio`, `restore_split_ratio`, `split_boundary_horizontal`, `resize_split`, `resize_focused_split`, `toggle_split`, `toggle_split_at`, `split_persist`, `apply_split`, `reset_split`, `layout_views`). Tools with bespoke layouts use `resizable_self!()` (Target). |
| Marks (Q1 Mark rows) | `marks_supported`, `marked_count`, `mark(MarkCmd)`, `mark_advances`, `is_marked_row`, `marked_menu` (only Proxy + Recast implement `marks_supported`; Scanner has its own Scry `m`) |
| Bench / shell | `bench_items`, `bench_active` (Scanner implements: scan tasks are bench items, `scanner/mod.rs:1422`), `menu_count` (rail/menu counts), `set_level(Level)`, `space_act_rows` (Target surface), `context_line(&RenderCx)`, `strip_row` |
| Go to id | `goes_to_id`, `go_to_id(HistoryId)`, `exchange_line`, `search_bodies` |
| Sources for app verbs | `insertion_host` (Recast, Proxy only), `insertion_target`, `insertion_base_row`, `quick_cast_source`, `compare_source(part)`, `scry_source`/`scry_anchor_changed`/`scry_marks`, `render_source`, `finding_source`, `no_response_toast`, `payload_note`, `graph_node` (pivot popup subject), `intrusive_on_screen`, `menu_default`, `adjust_pivots` |
| Menus / pointer | `has_context_menu`, `context_menu(&MenuTarget)`, `menu_opening`, `point_at(&MouseAt)` |
| Tutorial | `tutorial_facts`, `tutorial_preview`, `tutorial_rows`, `example_project` |
| Lifecycle | `on_attach`, `on_show`, `on_hide`, `on_tick`/`deadline`, `on_quit`, `on_engine(&EngineNotice)`, `receive(&AppRequest)`, `received_id`, `on_layout(&HitMap, TabId)`, config hooks (`render_config`, `actions_config`, `findings_config`, `config_applied`, `config_failed`, `project_shown`), dialog hooks (`on_dialog`, `on_dialog_checked`, `on_dialog_extra`) |
| Draw | `handle(&Action) -> Handled`, `render(TabId, Rect, Frame, HitMap, RenderCx)` (default draws placeholder panes + `HitTarget::Pane` + gutters, `mod.rs:~1930`) |

### 0.2 Tabs: registry, descriptors, pins

| File | What | Notes |
|---|---|---|
| `tools/mod.rs:144 builtin_tabs!` | 16 built-ins in tab order: Dashboard, Proxy, Recast, Ritual, Target, Scanner, Transmuter, Comparer, Logger, Findings, Tools(`jobs::Jobs`), Oast(`oracle::Oracle`), Canary, Extensions, Settings, Apprentice | `ToolId::tab()` = `TabId(index)`. |
| `tools/tab.rs` | `TabRegistry` (slots of `Option<TabEntry>`), `TabKey::{Builtin, Plugin}`, `TabId(u32)` | `FIRST_PLUGIN_SLOT = 16`, `MAX_PLUGIN_TABS = 32` (`tab.rs:25-27`); `step()` skips holes; `HitTarget::Tab` carries `TabId`. |
| `tools/descriptor.rs:25 TabDescriptor` | title, `keymap_context`, `layout_key`, `category`, `settings_section`, `lens: [LensPlacement]`, `bench`, `palette: [PaletteEntry]` | Tab bar, lens/view tables, places, Go/Space rows, rail counts, `[layout.<key>]` all derive from this (TV2). `Count::{Tool, OastUnseen, None}`; `GoList::{Tabs, Pages, App, Place}`. |
| `tools/tab_pins.rs` | **test file**: pins the pre-TV2 tables row for row | not UI. |
| `tools/resize_pins.rs` | **test file**: pins every tab's resize answers (16 built-ins + one plugin, 120×30) | not UI. |
| `tools/layout/mod.rs` | PL1 layout tree (`SplitNode`/`Slot`/decks, pre-order boundary numbers), `layout/grammar.rs` persisted form | Scanner, Canary use it directly; flat `PaneSet` tools are one-level trees. |

Descriptors in scope (verified):

| Tool | title | context | layout_key | settings_section | lens placement | bench |
|---|---|---|---|---|---|---|
| Target | Target | `target` | `target` | **Wordlists** (not Target) | Map home + views `surface` / `scope` / `creds` | no |
| Scanner | Scanner | `scanner` | `scanner` | none | Jobs view `scans` (not home) | **yes** |
| Tools | Tools | `jobs` | `tools` | Jobs | Jobs home + view `tools` (Count::Tool) | no |
| Findings | Findings | `findings` | `findings` | Findings | Findings home | no |
| Oracle | Oracle | `oracle` | `oast` | Oracle | Signals home (Count::OastUnseen) + view `oracle` | no |
| Canary | Canary | `canary` | `canary` | none | Signals view `canary` | no |
| Extensions | Extensions | `extensions` | `extensions` | none | place only (Pages/App/Place lists) | no |
| Settings | Settings | `settings` | `settings` | none | place only | no |
| plugin tab | spec title | `PluginView(slot)` (keymap/plugin.rs) | `plugin-<plugin>-<view>` | none | none in descriptor; **`lens_hint` still makes the app treat it as that lens** (`app.rs:3214 lens_shown`) | no |

### 0.3 Global entry chords (keymap.default.toml)

| Action | Default | Notes |
|---|---|---|
| `shell.go_menu` | `ctrl+g`, `ctrl+shift+g` | `[go_menu]`: `m` Map, `f` Findings, `s` Signals, `j` Jobs, `x` Extensions, `e` Settings, tool page `t` Target(`tab.select.5`), `s` Scanner, `o` Oracle, `n` Canary, `l` Jobs |
| `leader.open` | `alt+;` everywhere; `space` in list-like contexts | Space menu: `m t h f s j` lenses, Act `n` include, `u` exclude, `o` run, `w` map→traffic, `k` create finding, `z` quick cast; App `e` Extensions, `,` Settings; tool rows `s` Scanner, `a` Oracle, `n` Canary, `j` Jobs |
| `shell.mode_menu` | `f8` | `i` insertion, `m` mark rows, `r` resize, `t` intercept |
| `scanner.show` | `ctrl+shift+s`, `alt+shift+s` | |
| `oast.show` | `ctrl+shift+o`, `alt+shift+c` | |
| `canary.show` | `ctrl+shift+m`, `alt+shift+m` | |
| `jobs.show` | `ctrl+shift+j`, `alt+shift+j` | |
| `findings.show` | `alt+shift+f` | |
| `findings.create_from` | `ctrl+shift+b`, `alt+f` | from any request, does not switch tool |
| `insertion.toggle` | `f9`, `alt+g` | |
| `graph.pivot_open` | `.` (`[list]`) | pivot popup = menu's first section |
| `nav.context_menu` | `shift+f10`, `menu`, `alt+m` | |
| `recast.send_to` / `ritual.send_to` | `ctrl+r` / `ctrl+i`,`alt+i` | |
| `settings.show`, `extensions.show`, `tab.select.1..9`, `plugin_view.actions`, `plugin_view.reload`, `oast.copy_payload_url`, `oast.new_client`, `comparer.send_to` | **unbound** (`[]`) | palette / menus only |
| `scry.anchor` / `scry.compare` | `shift+f12` / `ctrl+f12` | new since audit; Scanner rows take part |

Width levels (lens, `shell/levels.rs`): <100 one column, 100–149 list│exchange, ≥150 rail│list│exchange.
`STACK_BELOW = 80` (`tools/mod.rs:92`) for flat PaneSets; `MIN_PANE_COLS 6`, `MIN_PANE_ROWS 3`.

---

## 1. Map lens (Target tool)

H `tools/target/mod.rs:3936 handle_with` (ToolView `handle` `:4904`); surface dispatch `surface_ops.rs`; card `card_ops.rs`.
Render switch `mod.rs:5259`: under lens and `View ∈ {SiteMap, Services, Graph}` with no URL table → `surface_render::render` + `render::render_modal_only`; else `render::render` (`render.rs:200`). `View` enum `mod.rs:678`: SiteMap, Services, Scope, Credentials, Graph.

### 1.1 Nesting tree (lens)

```
Map lens (Target)
├─ context line (surface_render.rs:1007): lens chip · switcher [surface | scope N | creds N|–] · filter (/ "host, port, path, method")
│    · chips in scope / hide:404 / hide:static / clear · badges "scan data unavailable"(warn) "updating…" · count "N hosts" · crumb "Card › <node>" (<100, card open)
├─ View::SiteMap|Services|Graph  → SURFACE
│   ├─ tree column  (rows: Host / Service / Path / More / Full)  header "Host, service, path · Req · Status · Sev." + minimap
│   ├─ │ splitter (gutter 0, from 100 cols)
│   ├─ card column (≥100)  |  peek under tree (<100, `v`)  |  full-body card (<100, Enter)
│   │    sections: Facts · Services · URLs · Requests · Params · Cookies · Findings · Credentials · Jobs · Imports · Related(<edge>) · Next
│   │    └─ preview (3rd focus stop) → exchange (whole body, Esc back)
│   └─ URL table replaces tree when `services.urls` is Some (UA1/UA2) → classic renderer path
├─ View::Scope   → rule list (render.rs:1338)
├─ View::Credentials → creds list (render.rs:1493)
└─ modals (Target-drawn, trap every action): Rule form, Path prompt, Cred form, Args editor, nmap Scan form, Origins checklist  (render.rs:2437 render_modal)
```

### 1.2 Views/panes

| id | R (file:line) | Reach | chain | HitTargets | States (verified strings) | Width |
|---|---|---|---|---|---|---|
| `map-surface` tree | `target/surface_render.rs:217 render`, tree `:278`, header `:438`, minimap `:782` | `lens.map` (Go `m`, Space `m`); `tab.select.5` (unbound; Go tool page `t`); switcher `surface`; rail | `map_tree > list > sitemap > services > target` (`surface_render.rs:266`); filtering adds `text_input` | `Pane`, `Row`, `Button` (chips, arrows), `PaneGutter` (b0) | error `Map unavailable / <e> / <Rebuild> try again` (`:311`); loading `Loading the map…` (`:324`); empty `No hosts yet / Browse through {proxy.listener} / or import an nmap scan with {target.services.import} / Hosts, services and paths appear here` (`:330`, splits at `{` when too narrow); in-scope chip with rules but none matching `Nothing is in scope / Add a rule: {target.scope.include}` (`:356`); filter hides all `No matching rows / N hosts hidden by the filter / {nav.search} edit · {target.filter.clear} clear filters` (`:369`); overflow rows `… N more · filter to narrow` (folder >`MAX_CHILDREN 2000`), flattened cap `MAX_ROWS 50_000` → `… more`, core sitemap cap 200 000 → `Map full · showing the first 200 000 items` (`:557`); live build >150 ms → `updating…` badge. Scope marks per row: `●` in, `○` partial, `×` excluded, none = out (`surface.rs:97`; plain `* o x`). Path row unseen: `<label> · unseen`. | <100 tree only (+peek); 100–149 tree│card; ≥150 rail│tree│card. Right block `Req/Status/Sev.` drops columns whole (`surface_render.rs` `Block::fit`, `MIN_LABEL_AREA`); minimap only when clipped and glyphs allow and depth≠None |
| `map-card` | `target/card_render.rs:105 render_card`, head `:149`, lines `:300`, error `:515`, rule `:571`, row `:616`, preview `:720`, compact (peek) `:773`, exchange `:927`; model `target/card.rs` (`Act` `:193`, `build` `:345`) | from 100 cols beside tree; `<100`: `map.peek` `v` / Enter; click a row | `map_card > list > target`; exchange `editor > map_card > list > target` | `Row` per card line, `Button` (`Click`/retry), `Pane` | `Nothing selected / Select a host, service or path` (`:127`); `Loading…` (`:322`, `:333`); `This card could not be read` + `<key> or click` retry (`:528`); preview `Cannot show #N / <why>`, `Loading #N…`, `No request here` (`:746-749`); exchange `Loading the request…` (`:947`), `Only the request was recorded` (`:1037`); `This request was deleted` (`card.rs:1454`); section empty value `nothing recorded here yet`; traffic-only host `Services · not scanned`. Toasts `card_ops.rs:26-34`: `Loading the card · press again when it shows`, `The card changed · click the row again`, `Nothing to go back to`, `Nothing to go forward to · back first`, `Nothing masked on this row`. Trail capped `MAX_TRAIL 32`, reveals `MAX_REVEALED 4096`. | peek <100 (compact groups: Next row joins `·`, `Credentials`→`Creds`); full body <100 after Enter; column ≥100 |
| Card row actions (`card.rs:193 Act`) | `card_ops.rs:~240-280` | Enter / click (action rows one click, node rows second) | — | — | `Drill` re-centre (tree node → selects row; else grows trail); `Request` preview→Enter exchange; `Finding` → `PivotAction::OpenFinding` (Findings lens); `Run(Pivot)` (Send/Scan rows act on previewed request); `Disabled(why)` toast; `Traffic`/`MoreRequests` → `map.show_in_traffic`; `MoreFindings` → `findings.show`; `Urls` → URL table; **`Job` → `lens.jobs` only (does not select the job — still open, UA6)**; **`Import` → unfolds the command (MAP-03 fixed; old audit "does nothing" is wrong)** | — | — |
| `map-menu` | `target/surface_ops.rs:1220 surface_menu` | `nav.context_menu` / right-click; `.` pivot | `menu` | `MenuRow` | Pivot section first (app), then Include / Exclude / Remove from scope…, Run ▸ (scanned service only; else `Run needs a scanned service · scan or import this host first` `:32`), Request it in Recast, Show these requests in Traffic, Copy URL / Copy address, Expand everything below (cap `EXPAND_ALL_MAX 20 000` → `Expanded the first N items`), Collapse the whole map, Show discovered URLs. Stale selection toast `The selection changed · open the menu again` (`:444`). | — |
| `map-urls` (discovered URLs) | `target/services/url_render.rs:193 render_table`, bar `:391`, header `:518`, stacked detail `:353` | card `URLs` row; menu `Show discovered URLs`; classic Services `URLs` row | `service_urls > list > services > target` | `Row`, `Button` chips | **Now drawn under lens and takes the tree's place at every width (UA1 `bccfd27e`, UA2 `4585841d`; old audit "suspect under lens" is wrong)**. `URLs unavailable` (`:274`), `Loading URLs…` (`:277`), `No URLs yet · Run ▸ ffuf: common paths finds them · <r>` (`:285`), `No URL matches · <x> clears filters` (`:302`), detail `Select a URL`. Title `URLs · N` / `URLs · n of m kept`. Header `Path · newest▾`. Replay confirm `Replay N selected URLs through hexe?`. Keys `g` group, `s` sort, `n`/`p` next/prev new, `space` mark, `r` run. | wide detail from `URLS_WIDE 160`; stacked detail needs `WIDE_MIN_ROWS 24` |
| `map-scope` | `target/render.rs:1338 render_rules` | switcher `scope`; `target.show_scope` | `list > scope > target` | `Row`, `Button` toolbar | `No scope rules · everything counts as in scope / …` (`mod.rs:263`); notes `None · everything not excluded is in scope`, `! All disabled…`. Toolbar `+ Include + Exclude Edit Remove Import… Export…`. Keys `a e f2 space delete u`. | single pane all widths |
| `map-creds` | `target/render.rs:1493 render_creds`; form `:1706` | switcher `creds` (label `creds N`, `creds –` when keychain down); `target.show_credentials` | `list > credentials > target` | `Row`, `Button` | `No credentials yet` (`mod.rs:295`); keychain: `! Keychain unavailable · no D-Bus session bus` / `· no Secret Service is running` / `· <reason>` (`creds.rs:661-668`); `+ Add` disabled until keychain answers. Keys `a f2 t delete r`. | single pane |
| `target-sitemap-classic` | `render.rs:200`, strip `:306`, tree `:556`, filter bar `:771`, contents `:1011`, message `:1204` | classic shell only | `list > sitemap > target` | `Row`, `Button`, `Pane` | as old audit; strip ` Site map / Services N / Scope N / Credentials N / Graph `. Deck slots; panes fixed (PL4 says literal 40/60, 45/55, 50/50, no gutter). | classic |
| `target-services-classic` | `services/render.rs:134`, tree `:215`, filter `:771`, detail `:1879`; menus `services/menu.rs:37 service_menu`, `:111 host_menu`, `:247 view_menu` | classic; Services menus are also what `r`/menu open under lens | `list > services > target` | `Row`, `Button`, `PaneGutter` | `Services unavailable`, `Loading services…`, `No matching hosts`, `Select a host or service`; groups `Job runs` / `Findings` still `Not listed here yet · see Tools` / `· see Findings` (`services/mod.rs:73-74`, L12+ open). Replay `Replaying…`, `In-scope URLs only · responses show in Logger`. | resizable (only PaneSet view) |
| `target-graph-classic` | `target/graph.rs:546 render`, stacked `:581`, wide `:614` (from `WIDE 120`, `:539`) | classic strip `Graph`; `ShowGraphNode` pivot (classic) | `list > target` | `Row`, `Button` crumbs | `Graph unavailable`, `Loading…`, `No hosts yet — capture traffic first / Select a host in Services or a row in Proxy, then press . / Pivot (.) anywhere → every sensible next action`, `No related nodes / … / Esc / ← goes back` (`:933-942`); rows `Hosts (N)`, `Enrichment (derived · …)`, `Facets`, `Detail`. Under lens: `ShowGraphNode` selects node in tree / card (`mod.rs:5225`, UA2 MENU-01/MAP-02). | 3 cols ≥120 inside one pane, nothing resizes (PL4) |

### 1.3 Map dialogs and run flow (verified titles, new line numbers)

| id | Where | Title / content | Reach |
|---|---|---|---|
| `dlg-scope-rule` | `target/scope.rs:291 RuleForm::new`; R `render.rs:2437` | Add/Edit include/exclude rule: Protocol, Host, Port, Path, Comment | `a`/`e`/`f2`/Enter in scope |
| `dlg-path-prompt` | `scope.rs:609 PathPrompt::new` (Tab completion) | Import/Export scope rules, Import scan…, Choose a wordlist | toolbar, `i` |
| `dlg-scope-confirm` | `mod.rs:1636` `Start the target scope?`; `:1765` `Also put <name> in scope?` (`[ Add both ] [ Address only ]`); remove rule(s) | first include; PTR/cert names |
| `menu-run` | `target/run.rs:271 group`, `:376 run`, `:480 run_action_by_id` | Run ▸ rows per service action, `! intrusive`, `<label> with ▸` cred submenus; disabled `checking…`, `engine starting`, `no action matches this service` | `r` (map_tree/map_card/services), Space Act `o`, card Next rows, Orchestrate pivots (`AppRequest::OrchestrateRun` `mod.rs:5241`) |
| `dlg-run-confirm` | `run.rs:1706 full_dialog`; `Run <label>?` (`:1796`), `Out of scope · run <label>?` (`:1828`) | argv, `e` Edit command…, `w` Wordlist…, `s` session, `l` live, Don't ask again… | any run |
| `dlg-run-blocked` | `run.rs:981 info_dialog` (`<tool> is not installed` `:994`), `:1067 blocked_dialog` (`Can't run <label>`), `:1153 wordlist_dialog` (`<label> needs a wordlist`) | **tool not installed** state lives here | run without tool/cred/wordlist |
| `dlg-edit-command` | `target/args.rs:81`; R `render.rs:1935` | one field per argv element | `e` in confirm |
| `dlg-nmap-scan` | `target/scan.rs:131`; R `render.rs:2068` | Scan with nmap: Target + profile | `n` |
| `dlg-import-followup` | `mod.rs:1358` `Already imported · <file>`; `origins.rs:19` `Add which origins as services?`; R `render.rs:2284` | | `i` |
| `dlg-batch` | `target/batch.rs:768 open_pick_menu` | Run on N shown / confirm | `target.services.run_on_matching` (palette), `shift+s` stop |

Pivots OUT of Map: tree/card `t` → Traffic narrowed (`map.show_in_traffic`, `surface_ops.rs:519`); card Request row → preview → Enter exchange (in-place); card Finding row → Findings lens selected; Send/Scan pivot rows → Recast/Ritual/Comparer/insertion (no auto-send); service → `r` Run ▸ → confirm → Jobs (job queued toast `run.rs:888`). Pivots IN: `AppRequest::ShowGraphNode` (any `.` pivot "Focus node"), `OrchestrateRun`, `IncludeHost` (browser refused list, `mod.rs:5249`), `jobs.show_in_services` `s` from Jobs.

---

## 2. Findings lens

H `tools/findings/mod.rs:2227 handle_with` (`handle` `:3699`). R `findings/render.rs:35 render`, list `:368`, detail `:595`, row `:882`, viewer `:1180`. Rows model `findings/detail.rs`.

```
Findings
├─ context line (mod.rs:3813): lens chip Findings · count "N findings" · position i/n
├─ Findings list  [filter bar: severity/status chips + clear; sortable headers]   (pane 0, ctx list > finding_list > findings)
├─ Detail  rows Title, Status, Severity, CVSS 4.0 (+metric pickers), Asset(s), Reference(s), Tag(s), Description/Risk/Remediation, Evidence N, Notice, Possible duplicate of …  (ctx list > finding_detail > findings)
└─ Viewer  Markdown text or pinned Evidence N · Request|Response|Attachment (· truncated)  (ctx editor > findings)
   <80 cols: Detail│Viewer share one deck slot with clickable titles (render.rs:56)
```

| State | String / where | Reach |
|---|---|---|
| empty list | `No findings yet / Right-click a request in any tool / › Create finding ({findings.create_from}) / {findings.new} starts a blank one / Select one · {graph.pivot_open} pivots` (`mod.rs:114-120`) | fresh project |
| filtered empty | `No matching findings` (`render.rs:483`) | chip |
| loading | `Loading findings…` (`:492`), `Loading finding…` (`:626`), `Loading evidence…` (`:1335`) | |
| detail none | `No finding selected / Select one in Findings`; viewer `Nothing open / Select text or evidence in Detail` | |
| titles | `Findings · n of m` / `· n shown` / `· n`; `Detail · F-n · vN` | |
| job evidence | `Job <id>` (`:1333`) | finding from a job |
| validation | `Not a URL or host · e.g. https://shop.test/a id`, `Use CWE-79, CVE-2024-1234, A03:2021 or a URL`, `Not saved · tags need visible characters` (`detail.rs:220-342`) | |

Keys: `[findings]` `ctrl+n` new, `ctrl+s` save, `ctrl+shift+.`/`,` view; `[finding_list]` `n s delete x shift+s space`; `[finding_detail]` `s delete m ←/→ space`. Unbound: `findings.export`, `findings.import`, `findings.show_in_traffic`, `findings.dismiss_hint`.
Menus: list (New, Set status ▸, Set severity ▸, Delete…, Clear filters, Export…, Import…), detail (`Edit or open` `mod.rs:3212`, `Merge evidence…` `:3238`, Remove), evidence row/viewer (`Show in Traffic` `:3105`, Send to Recast/Ritual — UA2 `99305793`), `Copy` (`:3276`), `Dismiss notice`.
Dialogs: Delete F-n?, Remove this evidence?, Replace <file>?; **transfer** `findings/transfer.rs:639 render` (`Export findings` / `Import findings`: Format, Findings scope, Status, Evidence (bytes), Redact, Path; `Exporting…`/`Importing…`; refusals `Not imported · F-1 is already in this project · nothing changed`, `Not exported · <path> is a symbolic link · not written`). **Transfer footers hard-code key words** (`Enter exports · Space toggles · ←→ change · Tab next field · Esc cancels`, `transfer.rs:513-524`).
Pivots OUT: evidence → Show in Traffic (row selected, evidence marked, UA2 `3986dc0b`), Send to Recast/Ritual; finding from a scan issue keeps its request (UA1 FINDINGS-01) and check text (UA2 FINDINGS-04, `1597809c`). IN: `findings.create_from` from any request/issue/hit; Map card Finding rows; `PivotAction::OpenFinding`.
Width: list over detail/viewer resizes + persists (`list_split`), cannot turn; Detail│Viewer fixed 55/45 (PL4).

---

## 3. Signals lens

### 3.1 Oracle (OAST) — `ToolId::Oast`

H `oracle/mod.rs:1984`; R `oracle/render.rs:161 render`, strip `:328`, payload bar `:562`, table `:619`, chips `:792`, badge `:850`, detail `:1041`, payloads `:1213`, off `:1443`. Table cap `oracle/table.rs:25 CAP = 5000`; viewer cap 256 KiB.

```
Oracle
├─ strip (row 0): health · server · [ Poll now ]/[ Poll ] | [ Retry now ]/[ Retry ] | [ Start new client ]/[ New client ]  (render.rs:413-451)
├─ payload bar "Payload  … [ Copy new ]"   only when height ≥ 22 and ready (render.rs:~190, :564)
├─ View::Interactions: table (Time, Type, Payload, Custom, Client IP, Detail; "N new ↓" badge)  │  detail (request/response or DNS/SMTP text)
└─ View::Payloads: payload list (Payload, Custom, note) + inline field "Custom data: " / "Note: "
OFF: one pane "Oracle" with prose + config snippet (render.rs:1443)
```

| Pane / state | chain (`oracle/mod.rs:1660 pane_chain`) | Strings |
|---|---|---|
| Off | `oracle` only | `Oracle is off` / `Turned off for this session`; `Payloads that report DNS, HTTP and SMTP callbacks from targets`; `Turn it on in Settings › Oracle, or in <dir>/config.toml, then restart hexe:` + snippet `backend = "interactsh"`; `Public interactsh servers (oast.fun, oast.pro) are run by a third party…`; short `Public servers see every hit · see docs/CONFIG.md` (`:1473-1503`). focused title `Off`. |
| health (strip) | — | `… connecting`, `✓ polling…`, `✗ unreachable`, `✗ stopped`, `✗ stopped · <reason>` |
| interactions table | `list > interactions > oracle` | `Interactions unavailable / <e>` (`:900`); `Connecting to <server>… / Payloads work once the server answers`; unreachable `Oracle server unreachable` or `Oracle server answered, but is not an interactsh server` (`:911`); `Retrying on its own · <poll> retries now`; client mismatch `Oracle stopped / The saved client does not match <server> / Start new client (header button or palette) · old payloads stop reporting`; `No matching interactions`; `No payloads yet / Hits appear here within N s`; `No interactions yet / DNS, HTTP and SMTP callbacks to your payloads appear here`. Titles `Interactions · m of n`. |
| detail | `editor > oracle` | `Cannot show #N`, `Loading #N…`, `No interaction selected / Select one in Interactions`, `Likely a resolver's NS lookup (query minimisation)`, `No response recorded`, `No details recorded for this interaction`, `Showing first 256 KiB of <size>`. Title `Interaction #N · <kind>`. |
| payloads | `list > payloads > oracle` (+`text_input` while field) | `Payloads unavailable / <e>`, `No payloads yet`, `Payloads · newest N`, tip `Shift+drag selects text for your terminal's copy` (literal key). |

Keys: `[oracle]` `f5` poll, `ctrl+shift+,/.` view; `[interactions]` `shift+p` payloads, `p` filter by payload, `x` clear, `space` leader; `[payloads]` `enter` filter, `esc` back, `n` copy custom, `c` note. Global `oast.copy_payload` `ctrl+shift+y`/`alt+c`.
Menus (`mod.rs:~1700`): interaction → **Send to Recast** (tab `Oracle #N`, caution `Send adds a hit from you`); payload → Copy payload, Show interactions for this payload, Edit payload note; general Copy new payload / as URL / custom, Poll now, Select newest, Clear filters, Show payloads. Dialogs: `Turn on Oracle?` consent, `Start a new Oracle client?`.
Pivots: interaction → Recast only. **No link from an interaction to the request that planted the payload** (payload note is free text; checklist 4.3 "Oracle correlation … via Canary markers" PLANNED). `Show Oracle payloads` while off now says Oracle is off (UA2 ORACLE-01 fixed).
**K3 gap:** config offers `backend = "hexe-oracle"` (`config/settings.rs:599-608`, `config/schema.rs:496`), but the Off screen snippet, the "is not an interactsh server" head and the privacy prose speak only of interactsh. K3 is still `[ ]` in the checklist although the `crates/hexe-oracle` crate and the backend exist.
Text with literal keys for docs/tests only: `oracle/text.rs:360` (`Alt+Shift+C`, `Alt+C` replacement — check whether reached at runtime).

### 3.2 Canary

H `canary/mod.rs:1132`; R `canary/render.rs:105 render`, list `:156`, forms `:216`, hits `:340`, detail `:439`, field `:472`. Layout tree `render.rs:~83 layout()`: `(canaries | (forms 4 rows / hits)) / detail` 62/38; list `LIST_WIDTH` cols or 5 rows stacked; hits narrow layout `HIT_NARROW 60`.

| Pane | chain | Empty / states |
|---|---|---|
| Canaries | `list > canary_list > canary` | `No canaries yet / {canary.new} makes one / paste its token anywhere`; title `Canaries · N new` |
| Forms | `canary_forms > canary` | `Select a canary to see its match forms`; digit toggles `1–9`, `0` all, `a` add chain |
| Hits | `list > canary_hits > canary` | `No hits yet / Send a token, watch it surface here`; title `Hits (N) · src <src>`; cols Source, Request, … |
| Hit detail | `editor > canary` | `No hit selected / Select a row in Hits`; title `Hit detail · <side>` or `· match past the first N KiB shown` (`render.rs:457`) |
| inline field | `text_input` | `New canary label` / `Rename canary` / `Form chain (e.g. base64 -> hex)` (`mod.rs:169-171`); errors `Canary not created · <e>`, `Unrecognised form chain`; `Form added · sweeping history` |
| dialog | — | `Delete canary <id>?` (`mod.rs:526`) |

Keys: `[canary_list]` `n y space f2 delete`; `[canary_hits]` `1–9 0 t enter x space`; `canary.hit.show_in_traffic` unbound (menu/palette).
**Hit pivots now work (UA2 CANARY-02/03, old audit "follow-up" is wrong):** Enter = `canary.hit.open` focuses detail on the hit's side, scrolled + highlighted (`mod.rs:556`); menu leads with Send to Recast / Ritual, Comparer rows, `Show in Traffic` (`AppRequest::ShowInTraffic` with mark, `mod.rs:568`), app pivots above. Lists scroll with selection (UA1).
Still open: hard-coded key label `ctrl+shift+.` in DETAIL_HINTS (`mod.rs:112`, `Hint::with_key`); duplicate hit rows QA-2468 (UA6).

---

## 4. Jobs lens

### 4.1 Jobs › tools (`ToolId::Tools`, `tools/jobs`)

H `jobs/mod.rs:1278 handle_with`; R `jobs/render.rs:49 render` (table `render_table`, lower `render_lower`, form `:~1254`); `PaneSet` `Split::Rows(&[45,55])` (`mod.rs:355`).

```
Jobs › tools
├─ context line (mod.rs:1754): lens Jobs, view tools · "N jobs" · position i/n
├─ Jobs table   title "Jobs · r running · q queued"   cols Status # Action Target UTC Duration Exit (render.rs:337)
│    status glyphs ◷ queued · ● running · ✓ done · ✗ failed/timed out · ■ cancelled · ! interrupted (render.rs:226; words mod.rs:405)
│    browser strip "HEXE's browser: …" / Browser · 127.0.0.1:PORT · N requests · N refused (+ Close, refused-hosts button)
└─ lower: [ Output | Results ] tabs (Enter toggles)  live progress line (ffuf) "ETA mm:ss"
```

| State | String |
|---|---|
| empty | `No jobs yet / {jobs.new} runs nmap, ffuf or subfinder on a target / You see the exact command before it runs / Out-of-scope targets ask first · excluded never run` (`mod.rs:89-92`) |
| nothing selected | `No job selected / A job's live output and results show here` |
| output | `Waiting for a free slot…` (queued), `Loading output…`, `No output yet` (running), `No output` (`render.rs:828-832`); scrollback UI cap `UI_SCROLLBACK 5000` lines |
| results | `Loading results…`, `Results arrive when the job ends`, `No results` (`:1090-1127`) |
| failed / timed out / cancelled / interrupted | status column + exit + toast via `jobs/notify.rs` (`Jobs: …` batch summaries, `Job N` names) |
| tool not installed | via Target run path `dlg-run-blocked`; form tools `nmap`/`ffuf`/`subfinder` (`form.rs:16-19`) |
| browser | `Open HEXE's browser` plan (Browser/Proxy/Profile/Trust/Outside scope), `Reset HEXE's browser profile?`, refused menu `No host refused yet` / `Refused hosts · <order>`, toasts `HEXE's browser cannot start · see Tools`, `… is open · 127.0.0.1:PORT`, `HEXE's browser profile deleted` (`jobs/browser.rs`) |

Form `Run a tool` (`render.rs:1287`, own modal, ctx `text_input > jobs`): tool chips, Target, Wordlist (ffuf); footer `Enter shows the command · Tab next field · Esc cancels` (literal keys, `:1247`); too small if inner <30 wide.
Keys `[jobs]` `n delete r c s`, `ctrl+shift+n`/`alt+z` wrap; `jobs.results`/`jobs.output` unbound (Enter toggles; `HINT_RESULTS` hard-codes `enter`, `mod.rs:~111`). Toast `Output lines are cut at the edge · alt+z wraps` hard-codes a key (`mod.rs:785`).
Pivots: `s` `jobs.show_in_services` → Target services (`This job imported nothing into Services`); hint label says `Services` (a classic view name). Menu: Run a tool…, Cancel job, Run job again…, Show results/output, Copy job command, Wrap.
Width: table column widths step at <60 / 60–71 / ≥72 (`render.rs:~255`); table/output gutter recorded late (`note_gutters_late`); PL4 line says no gutter — **now records gutters (`render.rs:71`)**, verify PL4 note is stale.

### 4.2 Jobs › scans (Scanner)

H `scanner/mod.rs:1727 handle`; R `scanner/render.rs:72 render`, tasks `:356`, Ran card `:540`, issues `:644`, detail `:872`, reason `:929`, unlisted `:140`; rerun form `scanner/form_render.rs:37`, `form.rs`. Layout tree `render.rs:52`: `(Scan tasks │ Issues) / Issue detail` 60/40; tasks share 40 % stacked, 42 % wide, 50 % from `WIDE_TASKS 120`.

```
Jobs › scans
├─ context line (mod.rs:1818): lens Jobs view scans · "N tasks" · "N running" · position i/n
├─ Scan tasks   "Scan tasks · N running · M marked"  cols #  Check  Point  Requests  Issues  State  (Issues/State drop first when narrow)
│     state ↻ running · ✓ done · ? inconclusive · – not applicable · ■ cancelled · ✗ refused · ! interrupted (plain r d ? - c x i)
│     "↻N"/"reN" parent ref (rerun of #N); "Apprentice" agent mark (render.rs:334)
├─ Issues       "Issues (N)"  sev · title · point …   Scry slot marks A/B (render.rs:766)
└─ Issue detail "Issue detail · <side>" message viewer with evidence overlay  |  Ran · #N card  |  reason card
```

| State | String |
|---|---|
| no tasks | `No scans yet / Reveal points: {insertion.toggle} / then pick a check` (`mod.rs:116`) |
| no issues | `No issues yet / Matched checks show here` |
| reloaded task w/ issues | `N issues · its rows are in Traffic / Open them: {scanner.open_traffic} / Issue rows are not kept after a restart` (`render.rs:140-195`, button) |
| detail none | `No issue selected / Select a row in Issues` |
| task result cards | `Scan refused` · `Inconclusive` · `Not applicable` · `Cancelled` · `Interrupted` (`HEXE closed after N request(s); partial, no verdict`) (`render.rs:211-228`) |
| Ran card (Q5) | `Ran · #N`: Result, Request, Recipe, Max requests, Calibrate, Shared cookies, Target, Started by, Rerun of (`:552-624`) |
| rerun toasts | `Rerun refused · <why>` / `· still running` / `· nothing kept for this scan`; `Rerunning #N · a new task follows it`, `… from history row #R · its request was not kept`, `… with the current check · the one it ran was not kept` (`mod.rs:800-870`); `The engine is still starting · try again` |
| cancel | `Cancel scan "name"?` (buttons `Cancel scan` / …) (`mod.rs:1074`) |
| Scry marks | `Mark as A/B to compare`, `Unmark A`, `Compare A with this row`, toasts `Marked A · mark another for B · {scry.compare} …`, `Compare takes two · unmark one` (`mod.rs:414-524`) |

Rerun form (`form.rs`, `form_render.rs`): fields Check, Point, Recipe, Max requests, Calibrate, Shared cookies, Target (read-only); errors `Max requests: 1 to N`, `The request is no longer available`, `Check not found · pick another`, `Intrusive checks are off in Settings`, `Target out of scope · add it in Map › scope`; note `Changed fields are marked. The first run stays listed.`; too small `Rerun scan · the window is too small`; buttons `[ Run ] [ Run as it was ] [ Cancel ]`; modal (takes every action except `scanner.show`).
Keys `[scanner]`: `enter` open, `delete` cancel, `x` clear finished (no confirm, SCAN-04 open → UA3), `ctrl+shift+.`/`,` view, `r` rerun, `shift+r` rerun with changes, `t` open in Traffic, **`m` Scry mark (new)**; `scanner.go_parent` unbound.
Menus (`mod.rs:1625`): task → Open, Rerun, Rerun with changes…, Cancel (`not running`), Clear finished, Open in Traffic (`nothing kept`), **Send to Recast / Send to Ritual (new on tasks)**, Go to the scan it reran; issue/detail → Open / View prev-next, Send to Recast, Send to Ritual, Open scan's requests in Traffic, Create finding, + Scry rows.
Pivots fixed by UA2: issue Send to Recast sends the probe (SCAN-01), detail scrolls and shows evidence (SCAN-02), Tab into Issues syncs detail. Still partial: `t` filter chip shows `scan:q-…` (QA-2466); JOBS-01 (Jobs home counts only Tools jobs — `Count::Tool` of Tools descriptor) open in UA3.

### 4.3 Insertion reveal + checks dropdown (app-level, not a tab)

`tools/insertion/mod.rs` (`InsertionView`, one per app; `discover` `:56`, overlays `:196`, legend `:212`, `record_hits` `:241`); app glue `app.rs:3320 toggle_insertion`, `:3433 insertion_open_at`, `:3442 open_insertion_dropdown`.

| Item | Detail |
|---|---|
| Reach | `insertion.toggle` `f9`/`alt+g`; Mode menu `f8` → `i`; pointer press on a candidate (`HitTarget::Point`) |
| Hosts | only `insertion_host()` implementers: **Recast** request (`recast.rs:1604`) and **Proxy** history-detail request (`proxy/mod.rs:2521`). Elsewhere: toast `Insertion points apply to a request · focus one` |
| States | entered: toast `Insertion mode · Tab next · Enter for checks · Esc leaves` (literal keys); none: `No insertion points in this request`; read-only for lifetime |
| chain | `[insertion]` swaps host editor's text contexts out: `tab/right/l` next, `backtab/left/h` prev, `down/j` `up/k` line, `enter/space` open, `s` quick scan (repeat last), `m` mark, `x` clear marks; `insertion.leave` unbound (Esc) |
| HitTargets | `HitTarget::Point{tool,pane,index}` per visible cell-run |
| Dropdown | **now the shared Quick Cast menu** (`tools/quick_cast.rs:91 menu`): header `Casts`, saved Casts (or `No saved Casts — add TOML to <dir>`), separator, new-Cast rows, checks via `CheckRegistry::checks_for_point`; `flat` variant (tutorial) = `Quick scan for …` rows only; title `<taxonomy> · N checks match`; blocked `no target`. Old audit described a plain checks dropdown. |
| Marks | set but unused (INSERT-02, multi-point scan deferred) |

---

## 5. Extensions + plugin tabs

### 5.1 Extensions (place, no lens)

H `extensions/mod.rs:596`; R `extensions/render.rs:20`, list `:80`, detail `:172` (views block `:305`, keys block `:368`, activity `:533`).

| Pane | chain | States |
|---|---|---|
| Extensions list | `list > extensions` | `No plugins loaded / {extensions.load} loads plugins / scripts live in the plugins dir`; title `Extensions (N)`; state glyph ● ENABLED, ✖ FAULTED, ◌/~ LOADING, DISABLED |
| Details | `extensions` | `No plugin selected / Select one for details`; rows id, version, api, source, state, surfaces, `fault: <msg>`; **`views` block (TV3/TV5): one row per view, click/Enter → `AppRequest::ShowPluginView`; refused views with why; unknown lens hint said**; **`keys` block (TV4): suggested / lost keys**; Activity log |
| toasts | `Loading plugins…`, `Plugins unavailable · hexe is still starting`, `No plugin selected`, `Reload plugin: <RELOAD_DISABLED>`, `This plugin has no view to go to`, `Plugins · <e>` |

Keys `[extensions]` `l e d r x` (+space). Unload still no confirm (EXT-04). Width: list│detail resize/turn/persist.

### 5.2 Plugin tab (`tools/plugin_tab/`) — what a plugin gets for UI

Core API `crates/hexe-core/src/plugin/view.rs` (`VIEW_API_VERSION = 1`):

| Plugin declares (`ViewSpec`, `:348`) | Limits |
|---|---|
| `id`, `title` (fixed at registration), `panes: Vec<PaneDecl>` (1–4), `split: SplitDecl{axis Cols/Rows, shares}`, `lens_hint` (Traffic/Held/Map/Findings/Signals/Jobs/Apprentice), `keys: Vec<KeyHint>` (suggestions) | ≤8 views/plugin, ≤32 plugin views, title ≤32 chars, pane title ≤24 |
| `PaneKind`: `List`, `Table`, `Text`, `KeyValue` (`Unsupported` model drawn as `Unsupported widget`) | rows ≤5000, cols ≤16, cell ≤512 B, text ≤256 KiB, spans ≤32 |
| `ViewModel{rev, panes}` with `StyledLine`/`StyledSpan` roles Plain/Muted/Accent/Ok/Warn/Error/Heading/Code; `Truncation` Cells/Columns/Text/Rows; `Align` | |
| `ActionDecl{id, label, enabled, reason}` → strip buttons, actions menu, row menu, palette | ≤32 actions |
| Events back: `Opened`, `Closed`, `Select{pane,row}`, `Activate{pane,row}`, `Invoke{action}`, `Input` (**declared, no widget sends it**) | |
| Effects: `SendToRecast(RecastRequest ≤1 MiB)`, `OpenExchange(HistoryId)`, `EmitFinding`, `Notify(≤120 chars)` | ≤8 effects; applied only for tab on screen |

TUI side: R `plugin_tab/render.rs:57`: row 0 = `context_row` (lens) / `strip_row` (classic) with `◇` marker, plugin id, status cells, buttons (`:188`); body: fault → `error_pane` (`:558`, buttons `Reload plugin`, `Open Extensions`); no model → `Loading <title>` + `waiting for <plugin>…` (warn) or `<plugin> has not sent this view yet`; after 30 s `… · <key> opens Extensions to disable it`; empty model → `Nothing to show / <plugin> sent an empty view`; panes (`:683`): list `:945`, table `:1074` (`+N cols` header cell, menu not built), text `:1163`, key-value `:1229`. Lens <100 cells: panes stack (`:650`). Context line chip `Plugin` (owned). Keymap context `PluginView(slot)` table `[plugin-<plugin>-<view>]`: plugin suggestions < hexe `HOST_KEYS` (`leader.open = space`) < user; losing suggestions kept as `LostKey` (`keymap/plugin.rs`). Actions `plugin_view.run` / `.actions` / `.reload` (unbound). Menus: `List the view's actions`, `Copy row text`, `Copy pane text`. HitTargets `Tab`, `Pane`, `Row`, `Button`, `PaneGutter`. Persistence `[layout.plugin-<p>-<v>.main]` and `.stacked`.
Reach: Extensions `views` row; palette `Go to <title>` (GoList::Place); rail/lens menu when `lens_hint` names a lens.
Not built (plugin-views.md §5.2/§4.3/§4.4): per-action status hints, `+N cols` menu, drag selection in text panes, Settings › Keymap picker for plugin contexts (QA-2570). EG6 (dynamic components, pivot providers, `docs/EXTENSIONS.md`) PLANNED.

---

## 6. Settings (place, no lens)

H `settings/mod.rs:2457 handle_with`; R `settings/render.rs:426`, sections `:550`, fields `:755`, row `:904`, footer `:1524`, problem footer `:1703`; keymap editor `keys_render.rs` (footer `:391`, capture `:566`), `keys_ui.rs`, `keys.rs`; `api_key.rs`, `model_setup.rs`.

23 sections (`config/schema.rs` `SectionId`, verified): Problems (only with problems), Proxy, Browser, Display, Mouse, Clipboard, Editors, Render, Oracle (offers `hexe-oracle` choice), Apprentice, Scanner, Jobs, Findings, Target, Wordlists, Startup, Tutorial (`Live tips` heading + `All tips` button, `render.rs:122`), Logging, Tools, Actions, Project, Keymap, Files. Section letters in `[settings_sections]`: `q p b d m c e r l a s o f t w u h n v x z y i`.

| Pane | chain | States |
|---|---|---|
| Sections | `list > settings_sections > settings` | selected section can scroll off (SETTINGS-06 open) |
| Fields | `list > settings_fields > settings`; editing `text_input > settings_fields > settings` | read-only notes `Edit [editors] in config.toml`; empties `No wordlists yet`, `No custom tools` + `Add a [tools.<id>] table to config.toml`, `No actions of yours`, `No project settings`, `No config loaded yet`; error banner `✗ <error>` + `The last good settings stay active` / `The built-in defaults are in use` / `The file does not parse, so hexe will not rewrite it.`; secret reveal 30 s |
| Keymap | as fields; capture bypasses keymap | `Default keys · no keymap.toml yet…`, `Nothing bound in this context`, `No matching actions · Esc clears the search`; capture `Press the new key · Esc cancels` → `Got X · the terminal sent Y` → `[ Bind ] [ Bind, unbind it ] [ Other key ] [ Cancel ]`; plugin contexts not in picker |
| Apprentice extras | — | API key row, `[ Test connection ]`, model buttons, Start/Stop (`api_key.rs`, `model_setup.rs`) |

Keys `[settings]` `ctrl+z` undo, `ctrl+e` open file (= **copies path**, label now honest `Copy config.toml path`), `settings.copy_key` unbound; `[settings_fields]` `enter space ←/→ h/l shift+←/→ delete v`. Guard dialogs (Cancel default) unchanged from old audit. Width: <80 deck; Sections│Fields hand clamp(18, 24 %, 26), no gutter (PL4). Reach: `settings.show` (unbound; Go `e`, Space App `,`), `settings.show_for_tool` (descriptor `settings_section`; Target → **Wordlists**).

---

## 7. Pivot matrix (exact steps, lens shell, default keys)

| From → To | Steps | Status |
|---|---|---|
| Finding → its request | Findings › select row › Detail `Evidence N` row › Enter (viewer) › `alt+m` menu `Show in Traffic` (or Send to Recast `ctrl+r`) | built (UA1/UA2) |
| Finding (from scan issue) → probe | same; origin kept | built |
| Host → endpoints | Map tree host › `→`/`l` expand (paths) or card Requests/URLs rows › `t` Traffic narrowed | built |
| Host/service → run tool | Map tree service row › `r` Run ▸ › row › `Run <label>?` (Enter) › Jobs toast; or card Next row (one click) / `.` Orchestrate rows | built; host without scan → `Run needs a scanned service…` |
| Scan issue → request | Jobs › scans › Issues row › Enter (detail with evidence) / `t` open in Traffic / `ctrl+r` Send to Recast | built (UA2); `t` chip text partial |
| Scan task → rerun / parent | task › `r` / `shift+r` / menu `Go to the scan it reran` | built |
| Canary hit → request | Signals › canary › Hits row › Enter (detail, token highlighted) › `alt+m` `Show in Traffic` / `ctrl+r` | built (UA2; old audit "follow-up" wrong) |
| Oracle interaction → request | Signals › oracle › row › `ctrl+r` → Recast `Oracle #N` | built; no link back to planting request (PLANNED 4.3) |
| Job → Map | Jobs › row › `s` | built (classic-named hint `Services`) |
| Map card Job row → that job | Enter → Jobs lens only | **partial** (UA6) |
| Any request → finding | `ctrl+shift+b`/`alt+f` | built |
| Any `.` pivot "focus node" → Map | `.` › Related row → `ShowGraphNode` → tree row selected (lens) / Graph view (classic) | built (UA2 MENU-01) |
| Plugin row → exchange/Recast/finding | plugin `OpenExchange`/`SendToRecast`/`EmitFinding` effects on Activate/Invoke | built (TV4) |

---

## 8. PLANNED / unbuilt UI in scope

| Item | Source | What the UI will be |
|---|---|---|
| EG5 | checklist `:489`, `docs/ux/entity-graph.md` P1–P6 (approved 2026-11-27) | Graph view, pivot popup, Map card, Proxy `derived ·` line read from the in-memory world: merged hosts (P1), endpoints per method (P2: `GET /login` ≠ `POST /login`), params per endpoint+location (P3), new read-only rows (P4: scope, tech, canary, seen-by), tags/notes display (P5), **live refresh** (P6). Map tree untouched. |
| EG5b | checklist `:490` | tag/note dialogs, `graph.tag_add`/`tag_remove`/`note_edit` (no chord), tip, practice task |
| EG6 | `:491` | plugin dynamic components, pivot providers, Rhai bindings, `docs/EXTENSIONS.md` |
| M9c deferred | CLAUDE.md M9b/M9c lines (QA-1370..1375, QA-1240..1246) | auto-suggest orchestration, multi-tool chaining, in-flow credential picker, visual node-link canvas |
| K3 / K8 | `:122`, `:127` | native `hexe-oracle` backend exists in config + crate; box unticked; Oracle UI copy not adapted |
| K7 | `[~]` `:126`, `:713` | Settings health-check button, token to keychain |
| CO8 Coven tab | `:316` | link wizard, members/roles, sync status/conflicts, backups/restore, inbox; V6 findings in Coven |
| H1/H2/H4 | `:111-114` | passive checks → Issues, dedup, scanner↔Oracle (partly superseded by M8 OOB checks) |
| PL3–PL6 | `:386-424` | move/swap/re-dock panes, decks with user membership; PL4 per-view lines for Target (Site map literal splits, Graph columns), Scanner tasks│issues, Findings detail│viewer, Jobs, Canary fixed strips, Settings |
| UA3–UA6 | `:459-462` | SCAN-04/06, INSERT-01, JOBS-01 feedback; RUN-01..03, FINDINGS-05, SETTINGS-03 key truth; SCOPE-01 wording; QA-2466/2467/2468 |
| L12+ / S5+ | `:291`, `:178` | Services `Job runs`/`Findings` stub groups → filtered links |
| J5+ | `:192` | `ctrl+e` opens config.toml in external editor (today copies path) |
| 3.1 importers, 4.3 Oracle correlation | `:444`, `:449` | HAR/OpenAPI/… into graph; callback → causing request + finding |
| Plugin view follow-ups | QA-2570 | per-action hints, `+N cols` menu, text-pane drag select, keymap picker |
| **Familiar** | — | **no mention anywhere in `docs/` or the checklist of this worktree** (named in the brief; cannot verify) |
| Apprentice Tier 3 effects here | `apprentice-tier3` memory | Scanner shows `Apprentice` "Started by" mark already; Tier 3 lane held off main |

---

## 9. Where the 2026-11-24 audit is now wrong or stale

| # | Old claim | Now |
|---|---|---|
| 1 | `map-card`: `Act::Import` does nothing | Enter unfolds/folds the import command (MAP-03 fixed, `card_ops.rs:272`). `Act::Job` still only opens Jobs. |
| 2 | `map-urls` "partly / suspect under lens" | Drawn under lens, takes the tree's place at every width (UA1/UA2). |
| 3 | `signals-canary` partly: `canary.hit.open` only toasts, cross-tool pivot is a follow-up | Opens detail on the hit side with highlight; menu has Send to Recast/Ritual/Comparer + `canary.hit.show_in_traffic` (new action). |
| 4 | Card sections "Requests / Findings / Services / Facts / Next" | 12 kinds: Facts, Services, URLs, Requests, Params, Cookies, Findings, Credentials, Jobs, Imports, Related(edge), Next (`hexe-core/src/graph/card.rs:127`). |
| 5 | `scans-menu` issue menu = Open, Create finding, Send to Recast | + Send to Ritual, Open in Traffic, prev/next view, Scry mark/compare rows; task menu gained Send to Recast/Ritual. |
| 6 | Scanner layout `tasks:404 issues:673 detail:811` | `draw_tasks :356`, `draw_ran :540` (new Ran card), `draw_issues :644`, `draw_detail :872`, `draw_unlisted :140`; layout tree (PL1). |
| 7 | Insertion dropdown = checks∩context menu | Shared Quick Cast menu (Casts header + saved Casts + check rows). |
| 8 | Tool slots = raw index | `TabId` + `TabRegistry`; per-tab `TabDescriptor`; plugin tabs at slot ≥16 (TV1–TV3). Plugin tabs did not exist in the old inventory at all. |
| 9 | Extensions = list + Details/Activity | Details gained `views` block (go-to plugin tab) and `keys` block (suggested/lost keys). |
| 10 | `ORACLE-01` Show payloads silent while off | says Oracle is off (UA2 `7371bb53`). |
| 11 | `scanner` keys had no `m` | `scanner.mark` `m` (Scry A/B); global `scry.anchor` `shift+f12`, `scry.compare` `ctrl+f12`. |
| 12 | Line refs (e.g. Target `mod.rs:3863`, `:1566`, `:261`) | shifted: `handle_with :3936`, `Start the target scope? :1636`, scope empty `:263`, creds empty `:295`, render switch `:5259`. |
| 13 | Jobs gutters missing (PL4 line) | `render.rs:71` records `note_gutters_late`; PL4 note may be stale. |
| 14 | Oracle backend implied interactsh-only | `hexe-oracle` backend selectable; Oracle UI text still interactsh-only (new gap). |

## 10. New issues spotted (not in old audit)

1. Oracle: Off-screen snippet, "not an interactsh server" head and privacy prose ignore the `hexe-oracle` backend (`oracle/render.rs:911`, `:1494-1503`).
2. Hard-coded key labels: Jobs toast `alt+z wraps` (`jobs/mod.rs:785`), `HINT_RESULTS/OUTPUT` `enter`, Jobs form footer, Findings transfer footers, Canary `ctrl+shift+.` hint, insertion toast `Tab next · Enter … · Esc`, Oracle `Shift+drag` tip.
3. Target descriptor `settings_section = Wordlists` although a `Target` section exists — "Open settings for this tool" lands on Wordlists.
4. Plugin tab descriptor has empty `lens` while `lens_hint` makes `lens_shown` report a lens: two sources of truth for plugin lens placement.
5. `ViewEvent::Input` declared, no widget sends it — plugins cannot get text input.
6. Jobs hint/`show_in_services` names "Services", a classic-only view, under the lens.
7. K3 checkbox unticked though crate + backend merged (`8d516597`).

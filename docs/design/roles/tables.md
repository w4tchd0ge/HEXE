# Roles group C — tables, lists and filters (`vibe/roles-tables`)

Design note, Phase 1 (ROLES-COMMON.md). Evidence: `tree-sweep-SUMMARY.md` / `tree-sweep-ROUNDS.md`, verified against code @ main `93e9761dd`; corrections marked ⟲. Paths relative to `crates/` (`TUI` = `hexe-tui/src`, `CORE` = `hexe-core/src`); `km:` = `hexe-tui/assets/keymap.default.toml`.

## 1. Inventory

### 1.1 Sorting (sweep R1.1 ⟲: 6 tables sort, not 3 — Logger inherits Traffic's; Target URLs and the browser's refused-hosts list sort too)

| View | Sort ids (defined) | Key | Sort state | Header nodes | Handler |
|---|---|---|---|---|---|
| Traffic history | `history.sort_next_column/.toggle_sort_dir/.sort.<col>` (`TUI/tools/proxy/actions.rs:191,279`) | `s`/`S` km:483 `[history]` | `(HistoryColumn, SortDir)` `proxy/table.rs:166` | `ColumnHeader` + Primary + `SORT_ASC/DESC` `traffic_view.rs:291-313` | `proxy/mod.rs:1403` → `table.rs:1351,1365,1381` |
| Logger | same ids, via chain `keymap/mod.rs:611` | `[history]` km:776 | own `HistoryTable` | same builder, `logger/mod.rs:1887` | `logger/mod.rs:1203` |
| Findings | `findings.sort.<col>`, `.toggle_sort_dir` (`findings/actions.rs:80,321`) | only `S` km:819; per-column click/palette | `findings/mod.rs:392` | `findings/tree.rs:409-417` | `findings/mod.rs:2354` |
| Ritual results | `ritual.sort_next_column/.toggle_sort_dir/.sort.<col>` (`ritual/actions.rs:211,386`) | `s`/`S` km:555 `[results]` | `ritual/results.rs:184` | `ritual/tree.rs:871-880` | `ritual/mod.rs:3096` |
| Target URLs | `target.urls.sort`, `.sort_by.*` (`target/actions.rs:271,710`) | `s` km:650 `[service_urls]` | `urls.rs:288` | ⟲ none — classic header `url_render.rs:512` | `url_actions.rs:200` |
| Browser refused hosts | `browser.refused_sort` (`jobs/browser.rs:22,41`) | none (menu/palette) | `browser.rs:97` | classic menu | `browser.rs:717` |
| Jobs, Scanner, Oracle, Canary, sockets, Map tree/services, Scry, Apprentice, Settings, Extensions, Recast, Transmuter, plugin tables | none | — | — | `ColumnHeader` without action: `jobs/tree.rs:330`, `scanner/tree.rs:303`, `oracle/tree.rs:495`, `canary/tree.rs:337`, `plugin_tab/tree.rs:541`; none at all in `tools/target/`, websockets, intercept | — |

Mechanics: Traffic/Logger/Findings sort **in the store** (SQLite blocking pool, paged window, stale queries dropped by `gen`: `proxy/table.rs:636,171`; `findings/mod.rs:726`); Ritual sorts an **in-memory index** on the UI thread (binary-search insert, `ritual/results.rs:689`); Target URLs re-sort indices on change (`urls.rs:358,623`). Five state shapes behind one concept, no shared type. Sort arrow/value already shared (`ui/roles/table.rs:58-60,360`); a header click runs the header's Primary via the existing gesture (`dispatch.rs:450`).

The `s` key: sort in `[history]`/Logger, `[results]`, `[service_urls]`; **status menu** in `[finding_list]` km:816; `show_in_site_map` in `[services]` km:635; `show_in_services` in `[jobs]` km:835; section jump in `[settings_sections]` km:908; tier3 in `[apprentice_run]` km:1160. `[service_urls]` deliberately shadows `[services]` (pinned `keymap/mod.rs:1462`).

### 1.2 Rows: Enter, navigation, marks, expand, peek, `x`

- **Enter** is hand-coded per tool (`Action::Confirm` arms): Traffic opens the exchange (`proxy/mod.rs:1590`); Findings focuses detail (`findings/mod.rs:2565` ⟲ — the `mouse.findings_open` id is the duplicate-hint link `:2420`, though the row node carries `FindingsCmd::Open` as Primary `findings/tree.rs:485`); Oracle interactions focus detail (`oracle/mod.rs:970`), payloads filter (`oast.filter.payload` km:575); Ritual results focus response (`ritual/mod.rs:2584`); Jobs toggles Output/Results (`jobs/mod.rs:1462`); Scanner `scanner.open` km:999; Canary hits `canary.hit.open` km:989, token list **nothing** (`canary/mod.rs:1299`); Held focuses message (`intercept.rs:1573`); sockets open a peek (`websockets.rs:829`); Map services toggle / `URLs` row (`target/mod.rs:3887`); Settings edit (`settings/mod.rs:3235`); Extensions jump to the plugin view (`extensions/mod.rs:1050`); Scry compares (`scry/mod.rs:858`); Apprentice opens (`apprentice/mod.rs:1352`); plugin rows `activate()` (`plugin_tab/mod.rs:1303`); Recast attempts ⟲ mouse-only `recast.history_select` (`recast.rs:2738`), keyboard `history_next/prev`, no list context.
- **Home/End/page**: bound in `[list]` km:457-465 wherever the chain has `list`; effect needs a tool-side `ScrollTop/Bottom` arm. Works in 13 views (Traffic `proxy/mod.rs:1587`, Logger, Findings `findings/mod.rs:2562`, Jobs `jobs/mod.rs:1457`, Oracle, Ritual, Settings, Target, Scry, Extensions, Held, sockets, plugin panes). ⟲ Scanner/Canary **have** the bindings but no arm (`scanner/mod.rs:2503`, `canary/mod.rs:1299`) — the shared fallback `tools/mod.rs:2853` handles only up/down/page, so Home/End toast "not available yet". Recast attempts: no list context at all.
- **Marks, three schemes**: (a) Scry A/B compare marks — `ritual.mark`=`m` km:565, `scanner.mark`=`m` km:1015, `insertion.mark`=`m` km:1050 (ordered pair feeding `scry.compare`); (b) Q1 "Mark rows" modal mode — `[mark_rows]` km:1299 (space/a/c/enter), `Marks` trait `tools/mod.rs:2087`, implemented by Traffic (`proxy/mod.rs:3658`), Recast (`recast.rs:2664`), Scanner (`scanner/mod.rs:2889`); plus per-view `target.urls.mark`=space km:653; (c) row **annotations** — `history.highlight_next`=`h` / `comment`=`c` km:479-481, Traffic+Logger only, drawn as the table's mark cell (`ui/roles/table.rs` `Look.marks`).
- **Expand/collapse**: Map tree `target.expand/collapse`=right/left km:595 (surface `target/surface.rs:396`); Services `target.services.expand/collapse` km:630; Scanner issues `scanner.issue_expand/collapse` **unbound** km:1020 (row toggle button `scanner/tree.rs:431`); Recast groups `recast.group_collapse`=ctrl+shift+f5 km:370. Left/right mean other things in Findings detail, Settings fields, Cast Settings, Apprentice.
- **Peek `v`**: `traffic.peek` (`[history]` km:490, `[websockets]` km:505), `map.peek` (km:1401, 1412), `apprentice.peek` (km:1124) — 4 views, confirmed.
- **`x`**: clears the filter in **8** lists ⟲ (sweep said 7): history km:485, websockets km:504, oast km:548, ritual km:557, findings km:818, target km:601, services km:636, canary km:990; elsewhere unloads a plugin (km:863), clears finished scans (km:1001), deletes a handoff (km:1078), clears marks (km:1051).
- **Overlay lists** (R9.1): palette + Transmuter catalog have arrows+page **only** (km:526,745; `palette.rs:513`); context menus arrows+home/end+page, letters jump (`menu.rs:1095`); findings menu + Scry overlay have the full set incl. j/k/g/G (km:1438,1416); Go/Space/Mode menus arrows+home/end+letters, no page (km:1182+). In text-entry overlays letters type; in non-text ones they jump.

### 1.3 Filter inputs (⟲ more than the sweep's ~9; node types TextInput / shape-shifting / none)

| View | Node today | Match logic | Threading |
|---|---|---|---|
| Traffic/Proxy | `TextInput` slot `field` `traffic_view.rs:388` | full query language, 14 fields (`CORE/history/filter_lang/mod.rs:71`); E9 completion `proxy/filter_note.rs:90` | store-side async, 150 ms debounce, keyset paging (`proxy/table.rs:1321`) — off UI thread |
| Logger | same builder (`logger/mod.rs:2040`) | same + `complete_filter` `logger/mod.rs:883` | same |
| Findings | ⟲ `TextInput` when editing, **`Button`** otherwise (`findings/tree.rs:437`) | own `host:`/`tag:` terms → `FindingsQuery` (`findings/mod.rs:244,725`) | async engine query, 150 ms debounce |
| WebSockets | `TextInput` slot `field` (`websockets/view.rs:211`) | `WsFilter` (`websockets.rs:485`) | async store query, 150 ms debounce |
| Target site map | `TextInput` (`target/nodes.rs:476`) | `TreeFilter` (`target/tree.rs:61`) | engine blocking pool (`target/surface.rs:7`) |
| Target services | `TextInput` (`nodes.rs:618`) | `Needle` (`services/mod.rs:163`) | ⟲ **synchronous per keystroke, UI thread** (`services/mod.rs:884`) |
| Target URLs | `TextInput` (`nodes.rs:693`) | own mini-language `UrlQuery` (`urls.rs:97`) | ⟲ synchronous per keystroke |
| Apprentice activity | `TextInput` (`apprentice/tree.rs:347`) | substring `contains` | ⟲ **per frame in render** (`apprentice/render.rs:1524`) |
| Jobs find | `Group`, `TextInput` when editing else `Button` (`jobs/tree.rs:500`) | incremental line search (`jobs/find.rs:419`) | UI thread, incremental; next/prev exist (`find.rs:554`), **unbound** |
| Settings find | one `TextInput` while typing (`settings/tree.rs:365`) | jump-to-row (`settings/mod.rs:3383`) | UI thread |
| Oracle, Ritual results, Canary, Scanner, Scry, Extensions | **no text filter** — chips/cycles only | — | — |
| Palette, catalog, help, project picker | `TextInput` query | fuzzy / substring per call (`palette.rs:410`, `recipe/mod.rs:1992`) | UI thread per call |

⟲ Sweep corrections: "Map `complete_pivot`" is not filter completion (`app.rs:5893` finishes a pivot; the Map's text completion is `assets_complete` `target/api.rs:93`); "otree has next/previous match `n`/`N`" — no otree in this repo; the only match navigation is Jobs find, unbound. Completion today exists only for Traffic's E9 field names (`history.filter.complete`, Tab code-driven `proxy/mod.rs:871`), re-used by Logger.

## 2. Target role design

Code lives in `ui/roles/table.rs` (`SortState`, `sort_header`), `ui/roles/search.rs` (new: SearchBox node, `SearchState`, `ListFilter`), `tools/mod.rs` (`list_nav` + fallback ScrollTop/Bottom), `CORE/tree/role.rs` (`SearchBox`), `dispatch.rs` (Enter-runs-Primary on `Row`/`ListItem`; gesture already covers `ColumnHeader`). No new dependencies; no `Cargo.toml` touch.

### 2.1 `Table` + `ColumnHeader` own sorting
- **Shared sort state**: one `SortDir { Asc, Desc }` in `hexe-core` (adopted by findings, ritual, target) and a TUI-side `table::SortState<C: Copy> { column: C, dir: SortDir }` with the three mechanics every table has: `sort_by(col)` (same column flips dir), `next_column()` (wraps), `toggle_dir()`. Per-tool column enums stay (they map to store columns); the state machine is shared.
- **One sort action per header node**: every sortable `ColumnHeader` carries its sort as `Primary` (the pattern Traffic/Findings/Ritual already use); value `ascending`/`descending`, arrow drawn by the role; click runs it via the existing gesture. Existing ids keep working (`history.sort.*`, `findings.sort.*`, `ritual.sort.*`, `target.urls.sort_by.*`); tables that gain sorting get new ids as `{table.sort.<column>}` placeholders — **no new default chords**.
- **Role API**: `table::sort_header(columns, &SortState, resolve) -> NodeSpec` emits the header row. Store-side execution stays store-side (§4). Keyboard `s`/`S` keep their per-context bindings to the per-tool `sort_next_column`/`toggle_sort_dir` ids; those handlers collapse onto `SortState`.

### 2.2 `Row`/`ListItem` own open, navigation, marks, expand
- **Open**: Enter runs the focused row's `Primary` action — one dispatcher rule (spec §8), not per-tool `Confirm` arms. What "open" means stays the tool's choice, declared as the row's Primary (Jobs' row Primary = toggle Output/Results; Oracle payloads' = `oast.filter.payload`).
- **Navigation**: one shared `list_nav` helper (next to `handle_pane_navigation`, `tools/mod.rs:2853`) behind a small trait `ListNav { move_by(d), move_to(Top|Bottom|Page) }` over each list's existing selection state; the fallback gains `ScrollTop/ScrollBottom`. `[list]` bindings (km:457) unchanged. Scanner/Canary get Home/End by implementing the trait (R2.3 fix).
- **Marks, one action id**: row set-marks unify under `{list.mark}` (placeholder) on the `Row` node — the Q1 mode's `mark.toggle` and `target.urls.mark` port onto it; the `Marks` trait stays as the per-tool storage. Compare marks (A/B for Scry) and annotations (h/c) are not this feature (§4).
- **Expand/collapse**: `{list.expand}`/`{list.collapse}` (placeholders) on `Row`/`TreeItem` with `EXPANDED`/`COLLAPSED` state; existing ids (`target.expand`, `scanner.issue_expand`, `recast.group_collapse`) bind to them or alias — id changes listed in §5. Arrow-key bindings stay per context.

### 2.3 New `SearchBox` role owns filtering
- **Core**: additive `Role::SearchBox` (`CORE/tree/role.rs`) — a HEXE role mapping to AccessKit `TextInput` + role description "search box" (ARIA has `searchbox`; AccessKit 0.25 has no separate role per spec §5's verified list — **verify** at adapter build).
- **One node shape everywhere**: the filter input is always a `SearchBox` node (fixes the Findings/Jobs TextInput↔Button shape-shift), a child of its list/table (keeps the typed chain `list`, per the ST5 lane B decision in `docs/design/decisions.md`). Actions on it: `{search.open}` (today `nav.search`=`/`), `{search.apply}` (Enter), `{search.clear}` (today per-tool `*.filter.clear`=`x`), `{search.complete}` (where a query language exists), `{search.next_match}`/`{search.prev_match}` — **new, no default chords, placeholders for the user**.
- **Role API**: `SearchState` (LineInput + open/editing + before-text for Esc-restore + 150 ms debounce — today duplicated per tool) + one trait behind which match logic stays when the data needs it: `trait ListFilter { type Query; fn compile(&str) -> Result<Query, FilterError>; }` with two apply paths — in-memory (`matches(&Query, &Row)`, incremental kept-indices) and store-backed (`query(&Query) -> StoreQuery`, async, stale dropped by `gen`). Fuzzy pickers (palette, catalog, help, project picker) implement it with the existing `CORE/fuzzy.rs`.
- **Completion** lives on the SearchBox: Traffic's E9 `filter_note` becomes the role's completion provider (field names from `filter_lang::Field::ALL`); Logger's `complete_filter` and the Tab wiring collapse into it. Path completion (`assets_complete`, Settings `complete_path`) stays a separate field kind (§4).
- **Next/previous match**: the role keeps match positions incrementally (Jobs' `find_refresh` pattern, `jobs/find.rs:419`) and offers `{search.next_match}`/`{search.prev_match}` on every SearchBox whose list has matches. Today only Jobs has it, unbound.

## 3. What moves and what gets deleted (per tool)

- **Traffic/Logger**: sort state → `SortState` (store execution unchanged); header builder → `sort_header`; filter input + key handlers (`proxy/mod.rs:945-979`, `logger/mod.rs:948-965`) → SearchBox; `filter_note` → role completion provider; nav arms → `list_nav`. **Deleted**: per-tool sort arms (`proxy/mod.rs:1403`, `logger/mod.rs:1203`), duplicated filter key handling, `complete_filter` wiring. h/c annotations stay.
- **Findings**: filter node shape-shift deleted (always SearchBox); sort arms (`findings/mod.rs:2354`) → `SortState`; `input_key` (`:2262`) → SearchBox keys.
- **Ritual**: sort → `SortState` over its in-memory index (binary-search insert unchanged); nav arms → `list_nav`. Filter chips stay (no text filter).
- **Target**: URLs classic header (`url_render.rs:512`) → tree `ColumnHeader`s; URLs sort → `SortState`; 3 filter inputs → SearchBox (services/URLs matching moves behind `ListFilter`, debounced — today synchronous per keystroke; measure, §6); site-map filter keeps its off-thread `SurfaceJob`.
- **Oracle, Canary, Jobs, sockets, plugin tables**: gain sortable headers (new `{table.sort.*}` ids, click/palette only) + `list_nav`; Canary token list gets a declared row Primary or explicitly none (§5.7).
- **Scanner**: Home/End via `list_nav` (fix); issue expand/collapse onto `{list.expand}`; `scanner.mark` stays (compare mark, §4).
- **Apprentice**: activity filter → SearchBox with incremental matching (today per-frame in render).
- **Overlay lists**: Home/End/page in palette + catalog (additive); letter-key differences stay (§4).
- **Everywhere**: per-tool `Confirm` arms for rows deleted as rows declare Primary; per-tool `*.filter.clear` ids fold into `{search.clear}` (id changes in §5.4).

## 4. Differences that stay, and why

- **Store-side vs in-memory** sort/filter: Traffic/Logger/Findings/WebSockets query SQLite off the UI thread (100k rows never scan in the TUI); Ritual sorts an in-memory index; Target services/URLs match in memory. The role drives both behind `ListFilter`; the data decides — unifying execution would regress the 100k-row constraint.
- **Enter's meaning** stays per view, declared as the row's Primary (Jobs toggle, Oracle payloads filter, Scry compare). Only the mechanism unifies.
- **Annotations** (`history.highlight.*`/`comment`) are per-row data columns, not marks; drawn via `Look.marks`. **Compare marks** (A/B → Scry) are an ordered pair, a different feature from set-marks; `ritual.mark`/`scanner.mark`/`insertion.mark` stay (the user may want one id — §5).
- **Left/right arrows** keep per-context meanings (expand in trees, step values in Settings, views in Cast Settings).
- **Letters in overlays**: text-entry overlays type them; non-text overlays jump. Not unifiable without breaking typing.
- **Peek `v`** is a layout feature with per-view ids (`traffic.peek`/`map.peek`/`apprentice.peek`); outside the row role's scope — listed in §5.
- **Path completion** (`assets_complete`, `complete_path`) is a different field kind (paths, off-thread), not a list filter.
- **Recast attempts strip**: mouse-only select, no list context — a strip of tabs, not a list; left to lane D.
- **Ritual marks positions** (insertion points), not rows — sweep rec. 4; untouched.

## 5. Key changes a user would notice (for the user — listed, not decided)

1. **`s` in Findings** means "status menu" today (km:816); Traffic/Ritual use `s`=sort. If Findings gains `s`=sort-next-column, the status menu loses its key. Recommendation: keep `s`=status there; sort stays on header click/`S`/palette. **the user decides.**
2. **New sortable tables** (Oracle, Canary, Jobs, sockets, Map services/URLs, plugin tables): proposed click + palette only, `{table.sort.*}` ids, no default chord. The user may want `s` bound per context.
3. **`{search.next_match}`/`{search.prev_match}`**: new actions on every filter with matches. The research pick suggested `n`/`N`, but `n`/`N` are bound to unrelated actions in several contexts (km:651 `target.urls.next_new`; canary/jobs `n`=new…). **No default chord proposed; the user picks.**
4. **Id unifications change keymap ids** (user keymaps bind ids): `*.filter.clear` → `{search.clear}` (8 contexts), `target.urls.mark` + `mark.toggle` → `{list.mark}`, `target.expand`/`scanner.issue_expand`/`recast.group_collapse` → `{list.expand}`/`{list.collapse}`. The **letters stay the same**; ids need aliases or a migration in the keymap loader. **the user decides the migration.**
5. **Scanner/Canary Home/End start working** (R2.3 fix) — behaviour change, listed.
6. **Palette/catalog gain Home/End**; Go/Space/Mode menus gain page keys — additive, listed.
7. **Enter on a row** runs the row's declared Primary: any view where that differs from today's hand-coded Enter is listed in its port's commit (e.g. Canary token list: Enter does nothing today). None decided here.
8. **Agent exposure**: sort/filter/open stay `Read`; nothing that sends stays `Never` (pinned per port, as lane C did).

## 6. Port order (one view per commit, simplest first) and test plan

1. **Sorting onto tables that have none**: Jobs → Oracle → Canary → sockets → Map URLs (classic header → tree) → plugin tables. Each: `SortState` + `sort_header` + snapshot.
2. **Navigation**: `list_nav` + fallback ScrollTop/Bottom; port Scanner + Canary first (fixes Home/End), then collapse the other views' arms one per commit (Traffic, Findings, Ritual, Oracle, Jobs, Target, Settings, Extensions, Scry, Held, sockets, Apprentice, plugin panes).
3. **Marks**: `{list.mark}` on rows; port the Q1 mode + `target.urls.mark` + the three `Marks` impls.
4. **Expand/collapse**: `{list.expand}`/`{list.collapse}`; port Scanner issues, Map tree/services, Recast groups.
5. **SearchBox**: Apprentice activity → Target services → Target URLs → WebSockets → Findings → Logger → **Traffic last** (richest: query language + completion + store-side). Then pickers (palette, catalog, help, project picker).
6. **Measure Traffic before/after** every step that touches it (100k-row sort + filter; key→frame < 16 ms; `testkit::cpu` timing assert, skill §6). Baseline before any Traffic port (debug build, in-test fake store, `testkit::cpu::Work`, 2026-12-20): sort by Status 644 ms · filter `/login` 108 ms · one-row nav 46 µs · End 96 µs. Production sorts and filters in the store on the blocking pool, so these upper-bound the UI thread's share.

**Test plan**: a tree snapshot per ported view (insta; `.snap.new` left out of commits, listed in the report); behaviour tests per action (sort flips/wraps, nav top/bottom/page, mark toggle/advances, search open/type/debounce/apply/Esc-restore/clear, completion, next/prev match wraps); dispatcher tests (every tree action resolves, every help key resolves — spec §15); existing cell snapshots byte-identical except where a look unifies (each listed); the keymap shadow pin (`keymap/mod.rs:1462`) keeps passing; agent-exposure pins per port; no regressions in `cargo test -p hexe-tui`.

# L7 — Entity graph, pivots, planned UI (inventory, main @ design-overhaul worktree, 2026-11-27)

Read-only code read; nothing run live. Paths: `core/` = `crates/hexe-core/src/`, `tui/` = `crates/hexe-tui/src/`, keymap = `crates/hexe-tui/assets/keymap.default.toml` (km:line).
Default shell is **lens** (`tui/config/settings.rs:311`). Status: **OK** = code path complete; **PART** = works but does less than its label / imprecise; **DEAD** = row offered, does nothing useful; **MISS** = no path.

## 0. Model and mechanics

- Nodes (`core/graph/node.rs:17`): Request, Host, Service, Endpoint, ParamName, ParamValue, Cookie, Jwt, Cred, Finding, InsertionPoint, Session (12). No node kind for scan issue, canary hit, oracle interaction, job: those surface only as Request via `graph_node`.
- Edges (`core/graph/edge.rs:52`): ResendOf, ResentAs, ProducedBy, AlsoProduced, OnHost, HasService, RequestTo, AppearedIn, CarriesParam, CarriesCookie, HasValue, DecodesAsJwt, HasFinding, FindingOf, SameSession, HasCredential, AppliesToHost, HasInsertionPoint, OfParam, OnRequest (20).
- PivotAction (`core/graph/pivot.rs:117`): FilterHistory, FocusNode, OpenRequest, OpenFinding, ShowInTraffic, SendToRecast, SendToRitual, SendToComparer, RevealInsertion, OpenInTransmuter, SendUrlToRecast, FocusService, Orchestrate (13).
- Derivation `Graph::pivots` `core/graph/derive.rs:1153` (per-kind fns 1170–1650); Map card Next rows `core/graph/card.rs:1091-1125`, run rows `card.rs:1534`.
- TUI: `graph_node` impls — Proxy `tui/tools/proxy/mod.rs:2443` (row, or param/cookie selection in request editor), Logger `logger/mod.rs:1903`, Recast `recast.rs:1573` (selection only), Target/Map `target/mod.rs:4719` + `target/surface_ops.rs:1143` (host/service/path), Findings `findings/mod.rs:3657`, Scanner `scanner/mod.rs:1537` (task base row / issue txn), Canary `canary/mod.rs:1122` (hit txn), Comparer `comparer/mod.rs:1217` (item origin). **None** for Oracle, Ritual, Jobs, Transmuter, Apprentice, Dashboard.
- Menu: `.` = `graph.pivot_open` in `[list]` (km:416) and Space menu (km:1119); context menu `shift+f10`/`menu`/`alt+m` (km:102) or right-click; pivots lead (`tui/menu.rs:1293` `pivot_entries_for`, `:1328` `pivot_entries`, `Menu::prepend` `:729`); first shows `Pivot · loading…` (open follow-up: 3–5 s, U8 note).
- Dispatch `tui/app.rs:4276` `run_pivot` → nav / `pending_pivots` → `complete_pivot` `app.rs:4393` (Recast/Ritual/Comparer). `OpenRequest` and `RevealInsertion` both just preload Recast (`app.rs:4404`). Card rows run via `target/card_ops.rs:706`.
- Send-to never switches tab: toast `… · Alt+Shift+R shows it` → "+1" to view (`recast.switch_to` km:104).

## 1. Pivot table

Keys from the source row selected / tab focused. k = keystrokes (chords count 1), c = clicks. `↓n` = arrow presses to the row (depends on menu content; typical value shown).

| # | From → To | Keys (k) | Mouse (c) | Code path | Status |
|---|---|---|---|---|---|
| 1 | Traffic/Proxy row → Recast tab | `Ctrl+R` (1; +1 view) | right-click row, click `Send to Recast` (2) | `proxy/mod.rs:786-822`, logger `logger/mod.rs:940-960` | OK |
| 2 | Traffic row → Ritual | `Ctrl+I`/`Alt+I` (1) | right-click, click (2) | same | OK |
| 3 | Traffic row → Comparer | no global chord (km:125 `[]`); `Space` `d` (2) or `.`/ctx `↓n` `Enter` (~4) | right-click, click (2) | `app.rs:5257`; pivot `derive.rs:1189` | OK (keyless by default) |
| 4 | Selection → Transmuter | `Ctrl+Shift+T`/`Alt+Shift+D` (1) | right-click, click (2) | logger `logger/mod.rs:986`, recast settings `recast/settings.rs:865` | OK |
| 5 | Traffic row → requests to same host | `.` `↓~4` `Enter` (~6) | right-click, click (2) | `derive.rs:1207` → `ShowLoggerFilter` | OK |
| 6 | Request (resend) → its original | `.` `↓` `Enter` → Recast or Traffic (~4) | 2 | `derive.rs:1217-1229` | OK |
| 7 | Request → other requests in same session | `.` … `Enter` (~5) | 2 | `derive.rs:1231-1246`; `app.rs:4345` toasts `Session/lineage filters aren't supported in Logger yet` (`HistoryFilter::logger_text` ignores `session_id`, `pivot.rs:88`) | **DEAD** (says why) |
| 8 | Request → finding on it | `.` `↓n` `Enter` (~5) | 2 | `derive.rs:1249`, `app.rs:4323` | OK |
| 9 | Request → host's other open ports (enrich) | `.` `↓n` `Enter` → Map row (~5) | 2 | `derive.rs:1279-1290`, `surface_ops.rs:117` | OK (MENU-01 fixed) |
| 10 | Cookie → JWT → Transmuter | `.` `↓n` `Enter` (JWT card) + `.` `Enter` (~7) | 4 | `derive.rs:1586`, `:1483`; lens pushes Jwt on card trail `surface_ops.rs:179` | OK, long |
| 11 | Param/value selection → all requests carrying it | select token (shift+arrows ~3+), `Shift+F10`, `Enter` (~5+) | drag-select, right-click, click (3) | `node_for_selection` (proxy:2443, recast:1573), `derive.rs:1445-1462` | **PART**: count is body-aware, but Logger text filter (`logger_text`) drops `search_bodies`/`has_params` → body params under-listed |
| 12 | Cookie selection → requests with cookie | as #11 (~5+) | 3 | `derive.rs:1464-1476` | PART: filter is bare `name=` text (also matches query/body `name=`) |
| 13 | Finding (list) → Recast | `Ctrl+R` (1) or `.` `Enter` (2) | right-click, click (2) | `findings/mod.rs:2439` `send_evidence`; `derive.rs:1511` | OK (FINDINGS-01/02, MENU-03 fixed) |
| 14 | Finding → its request in Traffic | `.` `↓` `Enter` (3); `findings.show_in_traffic` no chord (km:690) | 2 | `findings/mod.rs:2369`, `derive.rs:1521` | OK |
| 15 | Finding → its host/Map | — | — | FindingOf/host edge exists (`derive.rs` finding target), no pivot built | **MISS** |
| 16 | Finding → Ritual | `Ctrl+I` (1) | 2 | `findings/mod.rs:2443` | OK |
| 17 | Scan issue → Recast / Ritual | `Ctrl+R` / `Ctrl+I` (1) | 2 | `scanner/mod.rs:1207`, `:1736` | OK (SCAN-01 fixed) |
| 18 | Scan task/issue → requests in Traffic | `t` (1, provisional km:883) | 2 | `scanner/mod.rs:724` | OK |
| 19 | Scan issue → finding | `Alt+F` (1) then `Ctrl+G` `f` to view (3) | 2 | findings create_from | OK |
| 20 | Canary hit → Recast/Ritual | `Ctrl+R`/`Ctrl+I` (1) on HITS/DETAIL | 2 | `canary/mod.rs:1139` | OK |
| 21 | Canary hit → Traffic | no chord (`canary.hit.show_in_traffic` unbound); ctx menu (~3) | 2 | `canary/mod.rs:469` | OK (keyless) |
| 22 | Oracle interaction → Recast (callback copy, `Oracle #N`) | `Ctrl+R` (1) | 2 | `oracle/mod.rs:960`, `:1206` | OK |
| 23 | Oracle interaction → the request that planted the payload | — | — | no node, no edge; planned BK 4.3 (`PROJECT_CHECKLIST.md:449`) | **MISS** |
| 24 | Oracle interaction → pivot menu | `.` gives no pivots (no `graph_node`) | — | `oracle/mod.rs` | MISS |
| 25 | Map host → its services | `Right`/`Enter` expand (1); or `.` `↓` `Enter` (3) | click ▸ (1) | `surface_ops.rs:117 show_node` | OK |
| 26 | Map service → run nmap/ffuf/nxc/sslscan | `r` on card (km:1250) / `Space` `o` (2) → Run ▸ list `↓` `Enter` → confirm `Enter` (~4) | click card run row (1) + confirm (1) = 2 | `card.rs:1534` Orchestrate, `app.rs:4298`, `target` `orchestrate_with` | OK (scope-confirmed) |
| 27 | Map host → `→ run a tool on host` pivot | `.` `↓↓` `Enter` (4) opens Run ▸ | 2 | `app.rs:4280-4296` | OK (MENU-01 fixed, lens only; classic just shows Graph) |
| 28 | Map path → Traffic | `t` (1, provisional km:1238) | card row `these N requests in Traffic` (1) | `surface_ops.rs:454`, `card.rs:1460` | OK |
| 29 | Map path → Recast (newest request) | `Ctrl+R` (1) | card `recast #N` (1) or ctx `Send to Recast` (2) | `surface_ops.rs:758`, `card.rs:1100` | OK (MENU-02 fixed) |
| 30 | Map unseen path (ffuf found) → Recast | `Ctrl+R` (1) | card `request it · send to Recast` (1) | `card.rs:1112`, `app.rs:4305` | OK |
| 31 | Map path → "insertion points on #N · in Recast" | card row (1) | 1 | `card.rs:1095` → `RevealInsertion` → plain Recast | **PART**: opens Recast, does not enter insertion mode (QA-1242) |
| 32 | Insertion point → Quick scan | focus request pane, `F9`, `Tab`×n, `Enter` (dropdown), `↓n` `Enter` (~5) | hover point, click, click check (2) | `app.rs:5204-5205`, `scanner::CheckRegistry::checks_for_point` | OK |
| 33 | Selection → Quick Cast | select, `Space` `z` (provisional) or ctx `Quick Cast · …` `Enter` (~3+select) | right-click, click (2) | `app.rs:2262` `run_verb(QuickCast)`; `scan.quick_cast` unbound globally (km:132) | OK (keyless outside leader) |
| 34 | Insertion-point node → its request | `.` `Enter` (2) | 2 | `derive.rs:1532-1552` | OK; first row `→ Open in Recast (for insertion points)` = PART (no reveal) |
| 35 | Cred → hosts it applies to | Target › Credentials row `.` `Enter` (2) | 2 | `derive.rs:1486-1500` | PART: Credentials view has no `graph_node` (only Graph view / Map card) — reachable only from Graph view rows |
| 36 | Host → credentials (HasCredential) | — | — | host_pivots has no cred row (`derive.rs:1263`) | MISS (Graph view classic drill only) |
| 37 | Comparer item → Traffic / Recast | default row `Show in Traffic` `Enter` (2); `Ctrl+R` (1) | 2 | `comparer/mod.rs:742`, `:866` | OK |
| 38 | Ritual result row → Recast | `Ctrl+R` (1) | 2 | `ritual/mod.rs:2087-2104` | OK; no pivot menu (no `graph_node`) |
| 39 | Jobs output row (ffuf URL) → Recast | via Map card #30 / service URL table; Jobs tab itself none | — | `tools/jobs` has no SendToRecast/graph_node | MISS in Jobs |
| 40 | Graph view node → neighbour (classic) | `Enter` drill, `Esc` back (1) | click row (1) | `target/graph.rs:158` | OK (classic only; lens replaces with Map) |

Most frequent (expected daily use; key count): #1 Traffic→Recast **1k/2c**; #13 Finding→Recast **1k/2c**; #17 Scan issue→Recast **1k/2c**; #28/#29 Map path→Traffic/Recast **1k/1c**; #32 Insertion point→Quick scan **~5k/2c**. Longest common: #10 cookie→JWT→Transmuter ~7k/4c; #11 param→requests ~5k+/3c.

### Old audit dead pivots — status on main
| ID | Old | Now |
|---|---|---|
| MENU-01 | FocusNode/FocusService/OpenFinding rows did nothing | fixed: `app.rs:4280-4296`, `surface_ops.rs:117`; self-`open the finding` dropped `app.rs:448-480,4134` |
| MENU-02 | Map path menu lacked Send to Recast | fixed: `surface_ops.rs` menu (Path → SendToRecast/Ritual / "Request it in Recast") |
| MENU-03 | finding row silently sent to Recast | fixed: relabelled `→ Send its request to Recast` + `→ its request in Traffic` `derive.rs:1511-1525` |
| MENU-04 | mouse-opened menu hid pivot rows | layout issue in `ui/menu.rs`; not verified here (UA2 claims fix) |
| FINDINGS-01 | scan-issue finding had no request | fixed: `finding_request` falls back to evidence `source_history` `derive.rs:1074-1099` |
| FINDINGS-02 | Ctrl+R `Nothing to send` on findings | fixed `findings/mod.rs:2439` |
| still dead/partial | — | #7 session pivots (request + Session node), #11/#12 filter imprecision, #31/#34 RevealInsertion = plain Recast, #35 Credentials view not pivotable |

## 2. Pivot gaps (edge known, no UI pivot)

| Edge | Pair | Gap |
|---|---|---|
| ResentAs | request → its resends/mutations | no "→ resent as" pivot (only parent direction) |
| ProducedBy / AlsoProduced | row → producing scan step / Recast tab, siblings | `origin_ref` filter not expressible in `logger_text`; no pivot at all |
| SameSession | row ↔ session siblings | pivot offered but DEAD (#7) |
| CarriesParam / CarriesCookie / HasValue / OfParam | request → its params/cookies; name ↔ values | only via manual text selection in an editor; no "params of this request" list in lens (Graph view classic only) |
| HasInsertionPoint / OnRequest | request → points | RevealInsertion never opens insertion mode |
| FindingOf → host | finding → host/service on Map | MISS (#15) |
| HasCredential / AppliesToHost | host ↔ cred | host→cred MISS; cred→host only from Graph view |
| DecodesAsJwt | cookie → JWT | works but 2 menus deep (#10) |
| (none) | oracle interaction ↔ planting request; canary hit ↔ oracle; scan issue as node; job as node | no node kinds; BK 4.3, M7 [v2] |
| HasService (reverse OnHost) | service → requests | OK (`derive.rs` "requests to host:port") |

## 3. Planned / not built UI

| Name | Source | UI it needs | Code stub |
|---|---|---|---|
| **Familiar** | grep of repo (`*.md`,`*.rs`,`*.toml`) | — | **absent everywhere** (0 hits) |
| Coven CO1–CO9 (+V6) | `PROJECT_CHECKLIST.md:303-317`, `docs/design/coven.md`; no `docs/ux/coven.md` | Coven tab: link wizard (fingerprint), members/roles, sync/conflicts, backups/restore, inbox; send-request/send-finding preview (CO5) | none: no crates `hexe-coven-*`, no `core/coven`; only `[coven]` reserved key `core/project/manifest.rs:13,38` and creds `CovenCredentialRef` |
| Oracle server K3 | checklist:122 | Settings health-check button (waits J2) | crate `crates/hexe-oracle/` built, awaiting review |
| K8 `docs/ORACLE.md` | checklist:127 | — | written, awaiting review |
| K7 settings/health | checklist:126 `[~]`, :691, :713 | backend picker screen, health check, token → keychain | partial |
| Apprentice Tier 3 (AT1, AT3 driver-run, AT4, AT6, AT5·AT7–AT11) | checklist:759-844, `docs/design/apprentice-tier3.md` | goal/constraint entry, run/coverage views, approval policy UI, remote posture | core `core/apprentice/tier3/*` (orchestrator, planner, worker, gates…), TUI `tui/apprentice/tier3.rs` + snapshots (coverage, allow-always, ended run) |
| Apprentice AP open items | `docs/ux/apprentice.md` §13, decisions.md:79 | status-left wording, run_check confirm | `ToolId::Apprentice` exists (`tools/mod.rs` registry) |
| EG5 entity-graph-on-world UI | checklist:489, `docs/ux/entity-graph.md` P1–P6 | merged hosts, endpoint+method rows, params per endpoint/location, new read-only rows, live refresh; pivots as providers | `core/graph/world/*` (EG1–EG4 done), `world/pivot.rs:27 PivotProvider` not wired into TUI |
| EG5b tag/note editing | checklist:490, entity-graph.md:637 | `graph.tag_add`/`tag_remove`/`note_edit` (no chord) | `core/graph/overlay/*` (props/store) |
| EG6 plugin pivot providers | checklist:491 | plugin-contributed pivot rows, `docs/EXTENSIONS.md` | PivotProvider trait only |
| M9b/M9c deferrals | decisions.md:60-61 | visual node-link canvas; auto-suggest without click; multi-tool chaining; in-flow credential picker (QA-1370..1375) | Orchestrate pivots exist; rest none |
| M6 insertion deferrals | decisions.md:69 | multi-point / scan-all, recipe suffix, Intercept-request reveal, scan filter/sort, latched Ctrl-pointer reveal | none |
| M7 Canary [v2] | decisions.md:70 | reverse-match deep scan, Canary↔Oracle payload cross-link; `Insert Canary…` in editor (`menu-layout.md:522`) | none |
| BK 4.3 Oracle correlation | checklist:449 | callback → causing request pivot, promote finding | none |
| BK 1.1 Replay-as | checklist:438 | identities matrix, cell pivots to Recast | none |
| BK 1.2/1.3, 2.1–2.3, 3.1–3.3, 4.1–4.2, 5.x, QoL | checklist:439-451 | capture rules, re-auth macros, pipe-to-shell everywhere, copy-as/paste-as, importers into graph, JS harvest, smart columns, report from graph, macros, grimoire, MCP drive | P0.1–P0.5 primitives done; `pipe.to_shell` leader `v` exists; P0.6 shared table not built |
| Cauldron N1–N5 | checklist:293-301, `docs/ux/cauldron.md` | Cauldron tab (`ToolId::Cauldron`), Transform-selection overlay, Find & replace dialog | `core/ops/*`, `core/recipe/*` exist (boxes unticked); **no TUI tab** (not in ToolId list) |
| Map lens U8/U9 | checklist U8/U9 `[x]` | follow-ups: pivot menu loading 3–5 s, QA-2270..2273 | done |
| Q10 managed browser | checklist `[~]` | real-app display test | built |
| Panels PL0–PL6 | checklist:383-424 | move/dock panes, per-view layout, resize for ~20 views | partial resize only |
| TV6 slim ToolView | checklist:478 | none (refactor) | — |
| UA3–UA6 audit fixes | checklist:459-462 | feedback/keys/wording fixes | in progress |
| Scanner H1/H2/H4 | checklist:111-114 | passive checks/issue dedup/OAST checks (H4 built with M8, awaiting review) | M5/M8 runner exists |
| S8 SMTP actions | checklist:181 | Run ▸ rows | none |
| S5+/J5+/L11b/L12+/R5+ folds | checklist:178,192,273,290,291 | polish rows | — |

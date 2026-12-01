# 01 — HEXE UI inventory (before the overhaul)

Code state: `main` `1140e381` (2026-11-27), default shell **lens** (`[ui] shell = "lens"`,
`assets/config.default.toml:57`), classic still available. Paths are relative to
`crates/hexe-tui/src/` unless they start with `assets/` (= `crates/hexe-tui/assets/`),
`docs/` or `core/` (= `crates/hexe-core/src/`).

**How this was made.** Seven read-only inventory lanes walked the code, starting from the
2026-11-24 UI audit (`docs/ui-audit/2026-11-24/`, untracked in the shared checkout) as a
checklist and correcting it (165 commits landed since then). Their raw sheets are kept as
**detail appendices** in `docs/design/inventory/`; this file is the synthesis and the
reference the captures, the audit and the work packages cite by **view ID**.

| Appendix | Content |
|---|---|
| `inventory/A1-shell-overlays.md` | shell chrome, every overlay, menus, dialogs (21 app-level), modes, onboarding, tutorial, Apprentice, Scry, Cast form, plugin chrome; widths; 18 corrections |
| `inventory/A2-traffic-bench.md` | Traffic (proxy/sockets/all), Held, Recast (+groups, Cast Settings), Ritual, Transmuter, Comparer, Quick Cast, editor, render view, external editor, evidence, Dashboard |
| `inventory/A3-map-signals-jobs.md` | `ToolView` trait, tab registry/descriptors, Map (tree, card, URLs, scope, creds, run flow), Findings, Oracle, Canary, Jobs, Scanner, insertion, Extensions, plugin tabs, Settings |
| `inventory/A4-keymap.md` + `inventory/keymap-matrix.csv` | full keymap: 56 contexts, 97 chains, 188 chords × 56 contexts, kitty collapse column |
| `inventory/A5-mouse.md` | hit targets, mouse pipeline, parity both ways, double/triple/right-click per tool |
| `inventory/A6-design-system-before.md` | every token × palette (hex/256/16), contrast, depth detection, raw style use, borders, constraints, breakpoints, glyphs, modifiers |
| `inventory/A7-pivots-planned.md` | graph model, 40 pivot paths with counts and status, graph gaps, planned UI |

---

## 1. The screen model

### 1.1 Lens shell (default) — nesting tree

```
Terminal frame                                   ui/mod.rs:64 render
├─ < 60×16 ─► TOO-SMALL notice                    ui/mod.rs:509 render_too_small
│              still drawn over it: Dialog, Projects, Walkthrough, CastForm
└─ ≥ 60×16
   ├─ RAIL (W ≥ 150, not hidden) cols 0..16 + `│`   shell/rail.rs:270
   │    ◆ project · 6 lens rows + counts · Bench (Recast tabs, Ritual attacks, scan tasks, groups)
   │    · Apprentice block · Proxy block (listener, Intercept)
   ├─ ROW 0
   │    ├─ CONTEXT LINE over the list column      shell/context_line.rs:1623
   │    │    chip · view switcher · crumbs · filter · chips · badges · count (Recast: target + attempts)
   │    └─ EXCHANGE LINE over the exchange column shell/exchange_line.rs:92   (#id · source · time)
   ├─ BODY = active tab's ToolView::render        width ladder shell/levels.rs:22-36
   │    <100     one column: list OR opened exchange (Enter / Esc); `v` peek under the list
   │    100–149  list max(56,48 %) │ exchange (≥36)
   │    ≥150     rail 17 │ list 62 │ exchange
   │    panes = header rule (`─ Title · meta ─`, focused `━ ▸ Title`), `│` separators,
   │            layout tree tools/layout (PL1, persisted `[layout.<tool>.<view>] tree`)
   │    in-body overlays: insertion legend row, Mark-rows `+`, Resize heavy gutter
   ├─ TIP STRIP (3 rows, only while a live tip shows) ui/live.rs:305
   └─ STATUS LINE                                 ui/status_bar.rs:1966
        left: Lens › Pane / editor Ln,Col,caveat · middle: listener · Intercept · pending · TLS ·
        OAST · Apprentice · Run · Scry A · right: newest toast, else live-keymap hints (`^P palette` pinned)
 Over the frame, in draw order (ui/mod.rs:271-327):
   1 Scry overlay (AppState::scry)  2 Apprentice window "beneath"  3 backdrop dim
   4 ONE Overlay (app.rs:155, 12 variants): Palette | Dialog | Menu | Projects | Help |
     Walkthrough | Terminal | Apprentice | Quick(Go/Mode/Space) | GoToId(prompt) | Tutorial card | CastForm
   5 Tutorial layer  6 Tour box  7 Hover paint (ui/mod.rs:480)
 Before the app: Startup prompt (ui/mod.rs:441) + Projects overlay. Outside: external editor, CLI errors.
```

### 1.2 Classic shell (`[ui] shell = "classic"`)

```
row 0      TAB BAR (ui/tab_bar.rs:151): 16 built-in tabs + plugin tabs `◇ Title`, ‹ › overflow, project label
rows 1..   active tool: optional sub-tab strip row, framed panes (pane_block: ┏━┓ focused / ┌─┐), decks
row h-1    STATUS BAR
```
No rail, context line, exchange line, bench, Recast action bar or groups UI; tutorial,
tips and tours are lens-only.

### 1.3 Tabs, lenses and places

16 built-in tabs (`tools/mod.rs:144 builtin_tabs!`), each with a `TabDescriptor`
(`tools/descriptor.rs:25`) from which tab bar, lens tables, Go/Space rows, rail counts and
layout keys are derived. Plugin tabs take slots ≥ 16 (`tools/tab.rs:25`, max 32).

| Lens (lens shell) | Views (context-line switcher) | Tool(s) / ToolId | Classic tab |
|---|---|---|---|
| **Traffic** | `proxy` · `sockets` · `all` | Proxy (History, WebSockets), Logger | Proxy, Logger |
| **Held** | — | Proxy (Intercept) | Proxy › Intercept |
| **Map** | `surface` · `scope` · `creds` | Target | Target (Site map, Services, Scope, Credentials, Graph) |
| **Findings** | — | Findings | Findings |
| **Signals** | `oracle` · `canary` | Oracle (`ToolId::Oast`), Canary | Oracle, Canary |
| **Jobs** | `tools` · `scans` | Tools (`jobs::Jobs`), Scanner | Tools, Scanner |
| **Apprentice** | `inbox` · `thread` · `activity` · `cage` · `memory` | Apprentice | Apprentice (16th tab) |
| Bench (rail/Go menu) | Recast tabs, Ritual attacks, scan tasks, groups | Recast, Ritual, Scanner | Recast, Ritual |
| Places (lens menu "Go to …") | — | Transmuter, Comparer, Dashboard, Extensions, Settings | same tabs |
| Plugin tab `◇` | plugin views (1–4 panes) | `tools/plugin_tab/` | `◇ Title` tab |

---

## 2. Surface catalog (every view, with its ID)

IDs are used by `captures/INDEX.md`, `02-audit.md`, `REDESIGN.md` §4 and the work packages.
"States" lists what exists in code; the full strings are in the appendix named in the last column.

### 2.1 Shell chrome

| ID | Surface | Render (file:line) | States | App. |
|---|---|---|---|---|
| S-CTX | Context line | `shell/context_line.rs:1623` (fit `:1518`) | idle filter / active / editing; switcher full / windowed / collapsed; chips dropped by give-way; crumbs; badges (`N new ↓`, `paused`, `updating…`); count only; Recast target unset / editing / attempts strip; owned row; plugin `◇` view; unfocused under overlay | A1 §1.1 |
| S-EXL | Exchange line | `shell/exchange_line.rs:92` | not drawn (<100, list shown); opened exchange with chip; no selection; comment | A1 §1.2 |
| S-RAIL | Rail | `shell/rail.rs:270`, model `shell/app_rail.rs:141` | hidden (persisted), <150 not shown, classic, focused/unfocused, active row, short-terminal give-way, bench scrolled, Apprentice `● T1 · local`/`○ off`/`● run · 2 wait`, Intercept on/off | A1 §1.3 |
| S-TABBAR | Tab bar (classic) | `ui/tab_bar.rs:151` | fits / overflow `‹ ›` / project label shown or moved | A1 §1.4 |
| S-PANE | Pane chrome | `tools/mod.rs` `pane_block` (lens rule `:2355`, classic `:2307`); copies `tools/deck.rs:190`, `tools/findings/render.rs:1145`; deck `tools/deck.rs` | focused / unfocused / caveat `!` / deck titles | A1 §1.5, A6 §4 |
| S-STATUS | Status line | `ui/status_bar.rs:1966` | normal (give-way), toast showing, modal-keys, tool modal window, under overlay, overlay hints, Apprentice/Quick open, first start, plugin tab, insertion bar, mode bar, tutorial; 80 / 120 / 200 forms | A1 §1.6 |
| S-TOAST | Toast | `toast.rs`; drawn in status right | Info/Success 4 s, Warn 6 s, Error 8 s; background toasts held 1.5 s; **no history** | A1 §1.7 |
| S-SMALL | Too small | `ui/mod.rs:509` | plain; with Dialog/Projects/Walkthrough/CastForm on top; "too small to review this command" | A1 §1.8 |
| S-HOVER | Hover | `ui/mod.rs:480 paint_hover` | none / lit / disabled skipped | A1 §1.9 |

### 2.2 Overlays, menus and modes

| ID | Surface | Render (file:line) | Opened by | States | App. |
|---|---|---|---|---|---|
| O-GO | Navigation menu ` Go to ` | `ui/quick_menu.rs:227`; rows `shell/app_quick.rs:138` | `ctrl+g`, `ctrl+shift+g` | lens / classic rows, counts, plugin block (hidden < 20 rows), overflow scroll, example project | A1 §2.1 |
| O-MODE | Mode menu ` Mode ` | `ui/quick_menu.rs:227`; rows `app_quick.rs:262` | `f8` | row on / disabled with reason / Intercept warn | A1 §2.2 |
| O-SPACE | Space menu (`[leader]`) | `ui/quick_menu.rs:519` | `space` in lists, `alt+;` | Go / Act on / Find / App columns, disabled reasons, short names at 80, plugin group, overflow | A1 §2.3 |
| O-PROMPT | Prompt line (go to id, pipe, set var) | `ui/quick_menu.rs:728` | Space ▸ Find `g`, `pipe.to_shell`, `vars.set_from_selection` | empty, typing, inline error, busy | A1 §2.4 |
| O-PALETTE | Command palette | `ui/overlay.rs:220` | `ctrl+shift+p`, `ctrl+p` | empty query, filtering, `No matching actions`, scrolled | A1 §3 |
| O-HELP | Help overlay | `ui/help.rs:178` | `?`, `f1` | populated, filtering, no match, scrolled, classic | A1 §4 |
| O-MENU | Context menu (+ pivot section, lens, view, project, Apprentice chip, Copy as, Act on marked, Hooks, plugin actions) | `ui/menu.rs:350`; built `app.rs:3056` | `shift+f10`, `alt+m`, `menu`, right-click, `.` | keyboard- vs pointer-anchored, submenu, disabled reason, `explains` dialog, `Pivot · loading…`, refreshed rows "unseen", paged | A1 §5 |
| O-QCAST | Quick Cast menu (= insertion checks dropdown) | `tools/quick_cast.rs:91` | Space ▸ Act `z`, editor menu, insertion point Enter/click | saved Casts / none, new-Cast rows, `Checks for <ctx> · N ▸` submenu, no target, flat (tutorial) | A1 §5, A3 §4.3 |
| O-CASTFORM | Quick Cast form | `ui/cast_form.rs:27` | Quick Cast menu `New Cast…` / from file / Cast card | default, field error, working, overwrite confirm | A1 §13 |
| O-DIALOG | Dialog widget + 21 app-level dialogs + tool dialogs | `ui/overlay.rs:862`, widget `dialog.rs:293` | many | default button, armed destructive, grace, checkbox, command review (scroll), too small | A1 §7 (catalogue) |
| O-PROJECTS | Project picker | `ui/overlay.rs:1324` | project label, palette, startup | New / Open / Recent / Startup / Save-as modes, empty, no match, disabled, checking, refusals | A1 §8 |
| O-STARTUP | Startup prompt | `ui/mod.rs:441` | `[startup] mode = "prompt"` | normal, < 3 rows | A1 §8 |
| O-WALK | First-run walkthrough | `ui/onboarding.rs:304` | first start, `app.walkthrough` | 4 steps, platform tabs, live check, closed early | A1 §9 |
| O-TERM | "Your terminal" | `ui/onboarding/terminal.rs:184` | first start, `terminal.choose` | detected / unknown / chosen | A1 §9 |
| O-TUT-Q | Tutorial first-start question | `ui/live.rs:70` | first start | Full / Tips / Off | A1 §10 |
| O-TUT-MAP | Tutorial map card | `ui/tutorial.rs:1140` | `tutorial.start` | chapters done/active, leads, classic refusal | A1 §10 |
| O-TUT-STEP | Tutorial step (Look/Press/Do) | `ui/tutorial.rs:56` | Continue | box / line / strip forms, `Not yet · …`, paused | A1 §10 |
| O-TUT-LAST | Tutorial complete | `ui/tutorial.rs:1296` | finish | — | A1 §10 |
| O-PRACTICE | Practice list | `ui/live.rs:124` | Go `b` | tasks done/open, outside example | A1 §10 |
| O-TIP | Live tip strip | `ui/live.rs:305` | triggered | OK / Don't show again (no key) | A1 §10 |
| O-TOUR | First-visit tour box | `ui/live.rs:425` | first visit | 12 tours | A1 §10 |
| O-APPR | Apprentice window / sheet | `apprentice/render.rs:152` | `ctrl+shift+a`/`alt+shift+a`, chip, rail | unavailable, off, halted, listening, driver intro, remote endpoint, prompt disabled/answering, cards (Recipe, Cast, Note, Send, Check, Refusal, Task, Memory), pending sends | A1 §11.1 |
| O-APPR-T3 | Tier-3 run panel | `apprentice/tier3.rs:540` | palette, rail run row, Run chip | not started, starting, running, paused, waiting N, detail, compose, ended | A1 §11.2 |
| O-SCRY | Scry compare overlay | `scry/render.rs:615` | `shift+f12` mark A, `ctrl+f12` compare | loading, comparing, identical, missing side, too large, failed, binary, decoded vs raw, unified/side-by-side | A1 §12 |
| O-EXTED | External editor handoff | `external_editor.rs` | `ctrl+e` | configured / not, read-only, applied, no changes, errors | A1 §14 |
| M-INS | Insertion-points mode | `tools/insertion/mod.rs`; legend `ui/mod.rs:334`; bar `ui/status_bar.rs:1075` | `f9`/`alt+g`, Mode `i`, Space ▸ Act `c` | on, no points, wrong focus, marked (no scan-all), hot point; hosts: Recast request, Proxy history request only | A1 §6 |
| M-MARK | Mark rows mode | `shell/app_quick.rs:953` | Mode `m` (no chord) | marks, cap, paused; Traffic proxy + Recast bench only | A1 §6 |
| M-RESIZE | Resize panes mode | `shell/app_quick.rs:968` | Mode `r`; `shift+f11`/`ctrl+f11`/`ctrl+shift+f11`; gutter drag | no split, at minimum, saved on leave | A1 §6 |
| M-ICPT | Intercept on/off | `proxy.intercept_toggle` `ctrl+t` | Mode `t` | on / off, N pending | A1 §6 |

### 2.3 Tool views

| ID | View | Render (file:line) | Panes and split | States (summary) | App. |
|---|---|---|---|---|---|
| V-TRAFFIC | Traffic › proxy (history list) | `tools/proxy/render.rs:324`, list `tools/proxy/lens_list.rs:870`; classic `render.rs:487` | list; │ exchange column ≥100; peek `v` <100 | empty (`No traffic yet` + listener/CA), loading, unavailable, filtered to zero, populated, 100k rows (windowed), proxy stopped (**list still says "Point your browser…"**), filter editing, comment editing, marked, peek open | A2 §1.1 |
| V-EXCH | Opened exchange / exchange column / peek / brief view | `tools/proxy/lens_render.rs:19`, `tools/peek.rs:1014`, `tools/brief.rs:213` | request │ response 50/50 (stacked <80); column: request over response | no selection, loading, load error, no response, >256 KiB cut, binary/encoded hex, non-UTF-8 escaped, read-only, enrichment line | A2 §1.2 |
| V-WS | Traffic › sockets | `tools/proxy/websockets.rs:1201` | table + peek (**no exchange column at any width**) | empty, loading, no match, unavailable, deleted, close frame, binary→hex | A2 §1.3 |
| V-LOG | Traffic › all (Logger) | `tools/logger/render.rs:203` | as V-TRAFFIC | empty, paused, cleared, loading, unavailable, no match; Show-in-Traffic landing with mark | A2 §1.4 |
| V-HELD | Held (intercept) | `tools/proxy/intercept_render.rs:47` | toolbar │ message editor │ Pending list (≤⅓); **same at every width** | off, on idle, pending empty, loading, edited, framing warning, too large, proxy starting | A2 §2 |
| V-RECAST | Recast | `tools/recast/render.rs:47` | ctx line + action bar + request │ response (stack <80); Cast Settings under response / 3rd column ≥182 / deck | no tab, target unset/editing, template tab, draft edited, in flight, cancelling, failed, settled, body not kept, h2 fallback, vars not filled, group member not sent, Scry anchor, change marks, rename/paste modals | A2 §3 |
| V-GROUP | Recast groups: chip, bench tree, group dialog | `tools/recast/group.rs:276`, dialog `:1710` | dialog Add/Edit/capture sub-form | empty group, caps, out-of-scope confirm, not-sent members; **lens only** | A2 §3.1 |
| V-CASTSET | Cast Settings (spec's "Inspector") | `tools/cast_settings/render.rs:41` | views selection/request/response/options | nothing selected, waiting, failed, decoding, too large, too short; Edit decoded, Transmute picker | A2 §3.2 |
| V-RITUAL | Ritual | `tools/ritual/render.rs:158` | views Positions (60/40) / Payloads / Options / Results (table / req│resp) | no tab, no positions, starting, running/paused, not started, no results, filtered, table full, ended, viewer states | A2 §4 |
| V-TRANSMUTER | Transmuter | `tools/transmuter/render.rs:207` | Input + up to 9 output panels (rows) + bar | nothing yet, no output, failed, waiting, working, empty result | A2 §5 |
| V-COMPARER | Comparer | `tools/comparer/render.rs:550` | lists (≈35 %) / bar / diff halves (stack <80) or unified | nothing, no items, no comparison, comparing, not compared, identical | A2 §6 |
| V-EDITOR | Message editor widget (all request/response panes) | `editor/render.rs:163` | text / hex view | binary, content-encoded, chunked, too big to highlight, UTF-16/32, CT mismatch, read-only, non-UTF-8/bidi escapes, small pane; **no find** | A2 §8 |
| V-RENDER | Render view | `render_view/draw.rs:304` | chips + body | idle, pending, failed, ready text/pixels, scaling, page cut, no sandbox, SVG text note, blocked requests | A2 §9 |
| V-EVIDENCE | Evidence viewer (Scanner only) | `tools/evidence.rs:53` | one side | past cap, deleted | A2 §11 |
| V-DASH | Dashboard (**stub**) | `tools/dashboard.rs` | Tasks / Event log (static text) | always the same | A2 §12 |
| V-MAP-TREE | Map surface tree | `tools/target/surface_render.rs:217` | tree │ card (≥100); peek `v` / full card <100 | error, loading, empty, nothing in scope, filter hides all, `… N more`, map full, `updating…` | A3 §1.2 |
| V-MAP-CARD | Map node card (+ request preview, exchange) | `tools/target/card_render.rs:105` | sections Facts · Services · URLs · Requests · Params · Cookies · Findings · Credentials · Jobs · Imports · Related · Next | nothing selected, loading, unreadable, preview loading/error, deleted | A3 §1.2 |
| V-MAP-URLS | Discovered URLs table | `tools/target/services/url_render.rs:193` | replaces the tree; detail wide ≥160 | unavailable, loading, none, no match | A3 §1.2 |
| V-MAP-SCOPE | Map › scope rules | `tools/target/render.rs:1338` | one pane | no rules, all disabled; rule form | A3 §1.2 |
| V-MAP-CREDS | Map › creds | `tools/target/render.rs:1493` | one pane | none, keychain unavailable (3 reasons) | A3 §1.2 |
| V-RUN | Run ▸ menu + run confirm / blocked / edit command / nmap form / batch | `tools/target/run.rs:271`, `:1706` | dialogs | checking, engine starting, no action, out of scope, tool not installed, needs creds/wordlist | A3 §1.3 |
| V-CL-SITEMAP / V-CL-SERVICES / V-CL-GRAPH | Classic Target views | `tools/target/render.rs:200`, `services/render.rs:134`, `target/graph.rs:546` | strips, decks | as old audit | A3 §1.2 |
| V-FINDINGS | Findings list / detail / viewer / transfer form | `tools/findings/render.rs:35`, transfer `findings/transfer.rs:639` | list over (detail │ viewer 55/45; deck <80) | empty, filtered, loading ×3, no selection, validation errors, export/import refusals | A3 §2 |
| V-ORACLE | Signals › oracle | `tools/oracle/render.rs:161` | strip + payload bar + interactions table │ detail; payloads view; off screen | off, connecting, polling, unreachable, wrong server, client mismatch, no payloads, no interactions, no match | A3 §3.1 |
| V-CANARY | Signals › canary | `tools/canary/render.rs:105` | (canaries │ (forms / hits)) / detail 62/38 | no canaries, no selection, no hits, inline field errors | A3 §3.2 |
| V-JOBS | Jobs › tools | `tools/jobs/render.rs:49` | table 45 / Output│Results 55; browser strip; Run-a-tool form | empty, none selected, queued, running, done, failed, timed out, cancelled, interrupted, browser states | A3 §4.1 |
| V-SCANS | Jobs › scans (Scanner) | `tools/scanner/render.rs:72`, rerun form `form_render.rs:37` | (tasks │ issues) / issue detail 60/40; Ran card | no tasks, no issues, reloaded task, refused, inconclusive, n/a, cancelled, interrupted, rerun refusals, Scry marks | A3 §4.2 |
| V-EXT | Extensions | `tools/extensions/render.rs:20` | list │ details (views, keys, activity) | no plugins, faulted, loading, disabled | A3 §5.1 |
| V-PLUGIN | Plugin tab | `tools/plugin_tab/render.rs:57` | 1–4 panes: List / Table / Text / KeyValue | fault, loading, waited 30 s, empty model, unsupported widget | A3 §5.2 |
| V-SETTINGS | Settings (23 sections) + keymap editor | `tools/settings/render.rs:426`, `keys_render.rs` | sections │ fields (+ doc column ≥140) | problems, read-only notes, empties, error banner, secret reveal, key capture | A3 §6 |
| V-APPR-LENS | Apprentice lens | `tools/apprentice/render.rs:284` | list │ detail; 5 views | no handoffs, no conversation, no tool calls, nothing dropped, cage off, memory off/none/error | A1 §11.3 |

Counts: **9 chrome surfaces, 29 overlay/menu/mode surfaces, 32 tool views** (70 IDs);
about **210 shell/overlay states** and **≈ 260 tool-view states** with their exact strings in
the appendices. 16 built-in tabs, 12 `Overlay` variants + Scry, 21 app-level dialogs, ~40
tool-owned dialogs.

### 2.4 Cross-cutting state coverage

| State class | Where it exists | Gaps |
|---|---|---|
| Empty | every list and pane has headline + 1–2 muted teaching lines with `{action.id}` placeholders | Dashboard static; Proxy-stopped not reflected in Traffic/Held empty text |
| Loading | `Loading …` rows, spinner `⠋…` only in Render; `Pivot · loading…` | pivot menu can sit on loading 3–5 s (U8 note) |
| Overflow (long / 10k–100k rows / 10 MiB) | windowed lists (`table.rs`), `N+` counts, 256 KiB editor cut with caveat, lazy long lines (4096), off-thread highlight > 256 KiB, Map caps 2 000 / 50 000 / 200 000 | Oracle table cap 5 000, Ritual table full toast, Jobs scrollback 5 000 |
| Error | inline `unavailable / reason` panes, toasts, dialogs | toasts are not retrievable (no event log) |
| Disconnected / unavailable | proxy stopped (status line only), Oracle unreachable, keychain unavailable, engine starting, Apprentice off/halted | Traffic/Held copy ignores proxy stopped |
| Read-only | all Traffic editors, hex view, evidence, brief view | — |
| Focused / unfocused | rule `━ ▸` vs `─`; list `▸` accent on selection vs muted; 16/none reverse bar | — |
| Modes | insertion, mark rows, resize, intercept; Scry anchor | mark rows on 2 lists only; insertion on 2 hosts only |

---

## 3. Keymap

### 3.1 Structure

- 56 contexts (`keymap/mod.rs:227`), every one a table in `assets/keymap.default.toml`;
  97 known chains (`KNOWN_CHAINS`, `keymap/mod.rs:453`). Lookup is innermost-first, `[global]`
  last; a text-entry level (`editor`, `palette`, `text_input`) swallows every unmodified
  typing key (`keymap/chord.rs:313`).
- 498 bound actions, 627 chords, 188 distinct chords, 84 lines tagged `provisional`
  (the user's keymap pass, `docs/ux/keybindings.md` §3.11).
- ~835 action ids: 378 with a chord; **329 bindable with no chord** (80 explicit `[]`, 249
  with no entry); 125 runtime/pointer actions (`mouse.*`, `input.*`, …) that cannot be bound.
- Legacy aliases (`decoder`/`repeater`/`intruder`/`collaborator`) read with a warning
  (`keymap/legacy.rs`).

### 3.2 KEYMAP MATRIX

Full matrix (188 chords × 56 contexts, with kitty-only and legacy-arrival columns):
**`docs/design/inventory/keymap-matrix.csv`** (generated by the A4 script from the TOML; its
54 shadows equal the expected list in the code's own test `keymap/mod.rs:1259`).

Readable slice: the 48 keys that matter most × the 16 busiest contexts (empty = inherits).

| key | no kitty → arrives as | global | list | history | editor | recast | ritual | results | map_tree | map_card | scanner | finding_list | canary_hits | extensions | apprentice | leader | go_menu |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| `enter` |  | nav.confirm |  |  |  |  |  |  |  |  | scanner.open |  | canary.hit.open |  |  |  |  |
| `esc` |  | nav.cancel |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `tab` |  | focus.next |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `space` |  |  |  | leader.open |  |  |  | leader.open | leader.open | leader.open | leader.open | leader.open | leader.open | leader.open |  | leader.open |  |
| `/` |  |  | nav.search |  |  |  |  |  |  |  |  |  |  |  |  | nav.search |  |
| `.` |  |  | graph.pivot_open |  |  |  |  |  |  |  |  |  |  |  |  | graph.pivot_open |  |
| `?` |  | app.help |  |  |  |  |  |  |  |  |  |  |  |  |  | app.help |  |
| `delete` |  |  |  | history.delete |  |  |  |  |  |  | **scanner.cancel** | findings.delete |  |  |  |  |  |
| `x` |  |  |  | history.filter.clear |  |  |  | ritual.filter.clear |  |  | **scanner.clear_finished** | findings.filter.clear | canary.filter.clear | **extensions.unload** | apprentice.note_delete | transmuter.send_to | extensions.show |
| `s` |  |  |  | history.sort_next_column |  |  |  | ritual.sort_next_column |  |  |  | **findings.set_status** |  |  |  | lens.signals / scanner.show | lens.signals / scanner.show |
| `r` |  |  |  |  |  |  |  |  |  | target.run_action | scanner.rerun |  |  | extensions.reload |  | recast.send_to | recast.go_new |
| `t` |  |  |  |  |  |  |  |  | map.show_in_traffic | map.show_in_traffic | scanner.open_traffic |  | canary.hits.source |  |  | lens.traffic / tab.select.5 | lens.traffic / tab.select.5 |
| `n` |  |  |  |  |  |  |  |  |  |  |  | findings.new |  |  | apprentice.send_deny | target.scope.include / canary.show | canary.show |
| `m` |  |  |  |  |  |  |  | ritual.mark |  |  | scanner.mark |  |  |  |  | lens.map | lens.map |
| `a` |  |  |  |  |  |  |  |  |  |  |  |  |  |  | apprentice.note_accept | apprentice.show / oast.show | apprentice.show |
| `c` |  |  |  | history.comment |  |  |  |  |  |  |  |  |  |  | apprentice.recipe_copy | insertion.toggle | tab.select.8 |
| `d` |  |  |  |  |  |  |  |  |  |  |  |  |  | extensions.disable | apprentice.note_discard | comparer.send_to | tab.select.1 |
| `e` |  |  |  |  |  |  |  |  |  |  |  |  |  | extensions.enable |  | extensions.show | settings.show |
| `y` |  |  |  |  |  |  |  |  |  |  |  |  |  |  | **apprentice.send_approve** | act.copy_as | example.close |
| `v` |  |  |  | traffic.peek |  |  |  |  | map.peek | map.peek |  |  |  |  |  | pipe.to_shell |  |
| `i` |  |  |  |  |  |  |  | ritual.show_interactions |  |  |  |  |  |  | apprentice.recipe_import | ritual.send_to | ritual.go_new |
| `o` |  |  |  |  |  |  |  | ritual.outlier_next |  |  |  |  |  |  | apprentice.recipe_transmuter | target.run_action / tab.select.2 | oast.show |
| `u` |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  | target.scope.exclude / tab.select.9 | tab.select.7 |
| `p` |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  | app.palette | tab.select.2 |
| `f2` |  |  |  |  |  | recast.tab_rename | ritual.tab_rename |  |  |  |  |  |  |  |  |  |  |
| `f5` |  |  |  |  |  | recast.cast |  |  |  |  |  |  |  |  |  |  |  |
| `f8` |  | shell.mode_menu |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `f9` |  | insertion.toggle |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `shift+f10` |  | nav.context_menu |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `ctrl+g` |  | shell.go_menu |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `ctrl+r` |  | recast.send_to |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `ctrl+i` | tab | ritual.send_to |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `ctrl+t` |  | proxy.intercept_toggle |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `ctrl+f` |  | proxy.forward |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `ctrl+d` |  | proxy.drop |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `ctrl+w` |  |  |  |  |  | recast.tab_close | ritual.tab_close |  |  |  |  |  |  |  |  |  |  |
| `ctrl+n` |  |  |  |  |  | recast.tab_new | ritual.tab_new |  |  |  |  |  |  |  |  |  |  |
| `ctrl+l` |  |  |  |  |  | recast.edit_target | ritual.edit_target |  |  |  |  |  |  |  |  |  |  |
| `ctrl+e` |  | editor.external |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `ctrl+space` |  |  |  |  |  | recast.cast |  |  |  |  |  |  |  |  |  |  |  |
| `ctrl+shift+t` | **ctrl+t** | transmuter.send_to |  |  |  | recast.tab_reopen |  |  |  |  |  |  |  |  |  |  |  |
| `ctrl+shift+w` | **ctrl+w** | proxy.show_websockets |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `ctrl+shift+m` | **enter** | canary.show |  |  |  |  | ritual.pause |  |  |  |  |  |  |  |  |  |  |
| `ctrl+p` |  | app.palette |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `ctrl+shift+p` | ctrl+p | app.palette |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `alt+;` |  | leader.open |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `alt+m` |  | nav.context_menu |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `shift+f12` |  | scry.anchor |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `ctrl+f12` |  | scry.compare |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  |

`leader`/`go_menu` cells with `a / b` hold the lens row / the classic row (same letter, two
meanings by shell).

### 3.3 Flags

| Kind | Count | Examples (A4 §3–§9 has all, with lines) |
|---|---|---|
| Conflicts (same chord twice in one table) | 9 | all lens-vs-classic menu rows (`n`/`u`/`o`/`t`/`s`/`j`/`a` in Space and Go menus); intended, but muscle memory differs by shell |
| Shadows (inner hides outer) | 54 | all intended (`recast` `ctrl+shift+t` reopen hides Send to Transmuter; `ritual` `ctrl+shift+m` pause hides Canary; editor `ctrl+shift+y` hides copy payload, which then has **no key in any editor**) |
| **Legacy collapses into a consequential key** | 7 chords | `ctrl+shift+t`→`ctrl+t` **intercept toggle**; `ctrl+shift+w`→`ctrl+w` **close tab**; `ctrl+shift+m`/`shift+enter`→`enter` (**Apprentice send**, confirm); `ctrl+shift+a`→`ctrl+a`; `ctrl+shift+z`→`ctrl+z` undo; `ctrl+.`/`ctrl+,`→ **bare `.`/`,` typed into an editor**. The guard test (`keymap/mod.rs:2164`) does not catch these |
| Same action, different keys | 10 | Go vs Space menu letters disagree on 7 of ~15 rows; `findings.new` `ctrl+n`/`n`; `map.show_in_traffic` `t`/`w`; `target.run_action` `r`/`o`; scope include `a`/`n` |
| Same verb, different keys across tabs | 12 verbs | delete (`delete` vs `x`/`d`; `delete` = cancel in Jobs/Scanner, reset in Settings); clear (`x` = clear filter in 8 lists, clear finished scans in Scanner); copy (`ctrl+c`/`y`/`c`; `y` = approve send in Apprentice); new (`ctrl+n`/`n`/`a`); sort (`s` = set status in Findings); mark (`m`/`space`) |
| Actions with no key | 329 | history sort/highlight/filter chips (57), target filters/sorts (46), findings status/severity/export (34), `view.brief/raw/hex`, `shell.rail_*`, `tip.ok`/`tip.dismiss_forever`, `comparer.send_to`, `scan.quick_cast`, `findings.show_in_traffic`, `canary.hit.show_in_traffic` |
| Dangerous adjacent keys | 6 groups | Extensions `d`/`x`/`e`/`r` (unload no confirm); Scanner `x` clear finished (no confirm) / `r` rerun (sends); insertion `s` scan beside `x`; Tier-3 `shift+a` allow always; Space `q` quit; global `ctrl+f`/`ctrl+d` forward/drop next to `ctrl+e`/`ctrl+s`/`ctrl+c` |
| Bare keys live while typing | 1 context | `[apprentice_prompt]`: `enter` sends, `up`/`down` history (intended) |

---

## 4. Mouse

### 4.1 Pipeline and targets

Capture is **always on** (`terminal.rs:314`, `?1003h` with `[mouse] hover`); no runtime or
config switch releases it. Events → `hit.rs:701 ClickTracker::translate` → `Action`.
13 `HitTarget` variants, ~330 non-test push sites:

| Variant | Sites | Press | Double / triple | Right | Wheel | Drag | Hover | Fires |
|---|---|---|---|---|---|---|---|---|
| `Button(Action)` | 179 | its Action | same Action | **focused pane's menu** (except project label, Apprentice chip) | pane beneath, else nothing | — | yes | press |
| `ReleaseButton(Action)` | 16 | — | — | as Button | as Button | drag-off cancels | yes | release |
| `Tab(TabId)` / `TabBar` | 1 / 1 | select tab / — | — | nothing | **switches tool** | — | yes / no | press |
| `Label{press,double,middle}` | 3 | select | double = rename | tab menu | beneath | — | yes | press; middle = close |
| `Pane{tool,pane}` | 39 | focus + tool acts | editor token / line | focus + menu | scroll, **no focus move** | editor selection | no | press |
| `PaneGutter` | 18 callers | nothing | — | falls through | — | **resize** | yes | drag |
| `Row{tool,pane,row}` | 37 | focus + select | per tool (see A5 §3.6) | select + row menu | pane | — | yes | press |
| `Point` (insertion) | 1 | open checks dropdown | same | menu | beneath | — | yes (hot) | press |
| `PaletteRow` / `MenuRow` | 2 / 2 | highlight | — | ignored / reopen | page | — | lit (palette: not selected) | release |
| `Backdrop` / `Overlay` | 8 / 31 | swallow / close | — | re-target beneath | — | — | no | — |

`[mouse]` config has only `double_click_ms` (400), `scroll_lines` (3), `hover` (bool).

### 4.2 MOUSE PARITY MATRIX

(a) Keyboard actions → mouse path. Every action has at least the palette (the `^P palette`
status hint is clickable and rows run on click), so "no" below means "palette only".

| Action group | Mouse path | How / gap |
|---|---|---|
| quit, help, palette | partial | status hints; help only via palette / Space ▸ App |
| project new/open/recent/save | yes | project label click / right-click menu |
| switch tab / lens / view | yes | tabs, rail rows, lens chip menu, switcher items |
| Go / Mode / Space menus | yes | rail, status mode label, Space hint |
| focus next/prev pane | yes | click a pane |
| list move / page / top / bottom | yes / partial | wheel, click; top/bottom only via minimap cell |
| open (Enter) | partial | double-click opens in most lists; **Canary: no** |
| back / cancel (Esc) | yes | backdrop, Cancel buttons |
| context menu / pivot | yes | right-click (pivots lead) |
| filter (`/`) | yes | context-line filter slot |
| status filter chips 2xx…5xx | yes (mouse-first) | chips exist; **no chord** |
| sort | yes | header click (keyboard only cycles with `s`) |
| peek `v`, comment `c`, highlight `h` | **partial / no** | peek has no click target; comment/highlight menu only |
| grow / shrink split | yes | gutter drag; **toggle orientation: palette only** |
| Recast cast/cancel/tabs/target/history | yes | action bar (lens only), labels, attempts strip, target slot |
| Recast under classic | partial | no action bar |
| Ritual start / pause / cancel / add § | partial | start via button; pause/cancel/add § menu or palette |
| Intercept toggle / forward / drop | yes | Held toolbar, rail Proxy block, menu |
| message sends / copy-as / cut-copy-paste / wrap | yes | editor menu |
| editor undo / redo / find | **no** | not in the menu; find does not exist |
| Render toggle / cycle / raw | yes | border chips |
| insertion toggle / open / scan | partial | hover/click a point; **mark a point: no mouse path**; Shift+click and Ctrl-hover reveal promised in menu-layout §8, **not built** (`MouseAt.mods` never read) |
| Mark rows: mark a row | **no** | keyboard only |
| Map include/exclude/run/expand/crumbs | yes | tree arrows (1 cell), menus, crumbs |
| Graph forward | **no** | only back / crumb |
| Canary new/rename/remove | partial | menu / palette |
| Extensions enable/disable/unload | partial | menu |
| Apprentice approve/deny/halt | yes | window buttons, chip, `S-F9 halt` hint |
| tutorial / tip buttons | yes (mouse-first) | `tip.ok`, `tip.dismiss_forever` have **no key** |

(b) Mouse-only interactions → keyboard equivalent.

| Mouse | Keyboard | Gap |
|---|---|---|
| wheel scrolls an unfocused pane | focus first, then arrows | inherent |
| drag select / double token / triple line | Shift+arrows, expand selection, Ctrl+A | triple-line has no key |
| gutter drag | `shift+f11`/`ctrl+f11`, Resize mode | ok |
| middle-click closes tab / double-click renames | `ctrl+w` / `f2` | ok |
| header click sorts by a chosen column | `s` cycles, `S` flips | partial |
| status chips 2xx…5xx | `history.filter.*` (no chord) | **gap** |
| minimap cell, attempt N, crumb depth | PgUp/PgDn, history step, Esc per level | partial |
| group chip `▾` mode menu, render brief/raw/hex chips | no chord | **gap** |
| tip `[ OK ]` / `[ Don't show again ]` | none | **gap** |

### 4.3 Mouse problems found

1. Capture cannot be released; Shift-drag bypass documented only in help and the Dashboard.
2. Right-click on a status hint, chip, rail row or action-bar button opens the **focused
   pane's** menu (`app.rs:4790`).
3. Horizontal wheel returns 0 (`tools/mod.rs:2170`); wheel over status/context line/rail is dead;
   the rail bench cannot be wheeled.
4. Wheel over the classic tab bar switches tool (debounced, not blocked).
5. Destructive controls that fire on **press**: Apprentice Stop, browser Close, `S-F9 halt` hint.
6. Double-click needs the same cell (`max_distance: 0`); triple-click opens in 5 tools, acts as
   a single click in 4; Canary double-click does not open.
7. 1-cell targets: vertical gutters, tree arrows, minimap cells, Recast cancel glyph, Cast-form
   `‹ ›`, Scanner form `▾`.
8. No drag-resize in Held, sockets, Transmuter, Settings, Apprentice lens; no tab reorder.

---

## 5. Pivots (entity graph → UI)

Model (`core/graph`): 12 node kinds (Request, Host, Service, Endpoint, ParamName, ParamValue,
Cookie, Jwt, Cred, Finding, InsertionPoint, Session), 20 edge kinds, 13 `PivotAction`s.
Pivot popup = the context menu's first section (`.` in lists, Space ▸ Find `.`, right-click).
`graph_node` is implemented by Proxy, Logger, Recast (selection), Map, Findings, Scanner,
Canary, Comparer — **not** Oracle, Ritual, Jobs, Transmuter, Apprentice. **Send-to never
switches the tab**: viewing the new Recast/Ritual tab costs one more chord
(`recast.switch_to` `ctrl+shift+r`/`alt+shift+r`).

| # | From → to | Keys | Clicks | Status |
|---|---|---|---|---|
| 1 | Traffic row → Recast | `ctrl+r` = 1 (+1 to view) | right-click, row = 2 | OK |
| 2 | Traffic row → Ritual | `ctrl+i` = 1 (+1) | 2 | OK |
| 3 | Traffic row → Comparer | `space d` = 2 | 2 | OK, no chord |
| 4 | selection → Transmuter | `ctrl+shift+t` = 1 (**collapses to intercept toggle without kitty**; `alt+shift+d`) | 2 | OK |
| 5 | row → same-host requests | `. ↓~4 ⏎` ≈ 6 | 2 | OK |
| 6 | resend → original | `. ↓ ⏎` ≈ 4 | 2 | OK |
| 7 | row → same-session requests | ≈ 5 | 2 | **DEAD** (toast "not supported in Logger yet") |
| 8 | request → its finding | ≈ 5 | 2 | OK |
| 9 | request → host's other ports | ≈ 5 | 2 | OK |
| 10 | cookie → JWT → Transmuter | ≈ 7 | 4 | OK, long |
| 11 | param selection → requests with it | select + `shift+f10 ⏎` ≈ 5+ | 3 | PART (body params lost in filter) |
| 12 | cookie selection → requests with it | ≈ 5+ | 3 | PART (bare `name=` filter) |
| 13 | finding → Recast | `ctrl+r` = 1 | 2 | OK |
| 14 | finding → its request in Traffic | `. ↓ ⏎` = 3 | 2 | OK (no chord) |
| 15 | finding → host on Map | — | — | **MISS** |
| 16 | finding → Ritual | `ctrl+i` = 1 | 2 | OK |
| 17 | scan issue → Recast / Ritual | 1 | 2 | OK |
| 18 | scan task/issue → Traffic | `t` = 1 | 2 | OK (filter chip text partial) |
| 19 | scan issue → finding (+ view it) | `alt+f` + `ctrl+g f` = 3 | 2 | OK |
| 20 | canary hit → Recast / Ritual | 1 | 2 | OK |
| 21 | canary hit → Traffic | menu ≈ 3 | 2 | OK, no chord |
| 22 | Oracle interaction → Recast | `ctrl+r` = 1 | 2 | OK |
| 23 | Oracle interaction → planting request | — | — | **MISS** (BK 4.3) |
| 24 | Oracle interaction → pivot menu | — | — | **MISS** (no `graph_node`) |
| 25 | Map host → services | `→` = 1 | arrow = 1 | OK |
| 26 | Map service → run nmap/ffuf/nxc | `r ↓ ⏎ ⏎` ≈ 4 | card run row + confirm = 2 | OK, scope-confirmed |
| 27 | Map host → "run a tool" pivot | `. ↓↓ ⏎` = 4 | 2 | OK |
| 28 | Map path → Traffic | `t` = 1 | card row = 1 | OK |
| 29 | Map path → Recast | `ctrl+r` = 1 | card row = 1 | OK |
| 30 | unseen (ffuf) path → Recast | 1 | 1 | OK |
| 31 | Map path → insertion points in Recast | card row = 1 | 1 | **PART** (opens Recast, insertion mode not entered) |
| 32 | insertion point → quick scan | focus, `f9`, `tab`×n, `⏎`, `↓n ⏎` ≈ 5 | hover, click, click = 2 | OK |
| 33 | selection → Quick Cast | select + `space z` ≈ 3+ | 2 | OK, no chord |
| 34 | insertion-point node → request | `. ⏎` = 2 | 2 | OK (first row PART) |
| 35 | cred → hosts | from Graph view only | — | PART |
| 36 | host → credentials | — | — | **MISS** |
| 37 | Comparer item → Traffic / Recast | 2 / 1 | 2 | OK |
| 38 | Ritual result → Recast | 1 | 2 | OK (no pivot menu) |
| 39 | Jobs output (ffuf URL) → Recast | — | — | **MISS** in Jobs (via Map card only) |
| 40 | Graph node → neighbour (classic) | `⏎` = 1 | 1 | OK, classic only |

Totals: 26 OK, 8 partial, 1 dead, 5 missing. Graph edges with **no** UI pivot: `ResentAs`,
`ProducedBy`/`AlsoProduced` (row → scan step / Recast tab / siblings), `SameSession` (dead),
`CarriesParam`/`CarriesCookie` ("params of this request" list), `FindingOf → host`,
`HasCredential` host → cred (A7 §2).

---

## 6. The "before" design system (raw values)

Full tables with every hex, c256 and c16 value: `inventory/A6-design-system-before.md`.

### 6.1 Colour tokens

37 colour tokens (`theme/palette.rs:100-175`) in two built-in palettes, **`dark`** (default)
and **`light`**; `ansi` is the 16-colour column of either (cap ≤ 16, may use the terminal
background). **No high-contrast palette.** 44 syntax style tokens, 7 severity/confidence
tokens, 14 state-style helpers. Key values (dark / light, truecolor · 256 · 16):

| token | dark | light | role |
|---|---|---|---|
| `bg` | #16181d · 234 · Reset | #fbfbfc · 231 · Reset | screen |
| `surface` | #22252c · 235 · Reset | #e8ebf0 · 255 · Reset | bars, overlays (1.16:1 vs bg; absent in 16/none) |
| `border` | #4a505c · 239 · BrightBlack | #a9b0bb · 249 · BrightBlack | rules, unfocused |
| `border_focus` = `accent` | #ff8c42 · 209 · BrightYellow | #b03a0a · 130 · **Blue** | focus, controls |
| `text` = `key` | #d8dce3 · 253 · Reset | #1f2328 · 235 · Reset | body |
| `text_muted` | #8f96a3 · 246 · BrightBlack | #59616e · 241 · BrightBlack | secondary |
| `text_disabled` = `control` | #636a76 · 242 · BrightBlack | #868d98 · 246 · BrightBlack | unavailable |
| `danger` / `warn` / `ok` / `info` | #f47067 / #e8b339 / #5fb86c / #6cb6ff | #c4291c / #8a5a00 / #17702f / #0b62c4 | status |
| `selection` | #33415a · 238 · Reverse | #c8daf4 · 189 · Reverse | selected rows |
| `hover` | #2a2e37 · 236 | #dde1e8 · 254 | pointer (underline in 16/none) |
| `match` | #5c4b00 · 58 · Yellow | #ffe17a · 222 · Yellow | search hits |
| `insertion` | #4d2e12 · 52 · Magenta | #ffd6ad · 223 · Magenta | insertion bg (**also used as fg: 1.45 / 1.31:1**) |
| `role.name/keyword/string/literal` | #6cb6ff / #dcbdfb / #8ddb8c / #56d4dd | #0b5cad / #7a3fc2 / #17702f / #0a6f78 | syntax |
| `highlight.*` (9) | red…gray | | user row highlights `●` |

Collisions: dark `warn` = `escape` = `highlight.yellow`; dark `info` = `role.name` =
`highlight.blue`; **light 16-colour `accent` = `info` = `role.name` = Blue**; `border`,
`text_muted`, `text_disabled`, `control` are all BrightBlack in 16 colours.

Contrast gaps the validator does not check: `text_disabled` on `surface` 2.8:1 and on
`selection` 1.9–2.4:1; `insertion` used as text 1.45:1 / 1.31:1; `border` as backdrop text.

### 6.2 Depth, NO_COLOR, glyph mode

Order (`theme/detect.rs:185`): `[ui] color` explicit (wins over `NO_COLOR`) → `NO_COLOR` →
chosen terminal profile → `COLORTERM` → `TERM *256color` → detected profile → 16. 16/none use
`reverse_states()` (REVERSED/UNDERLINED for selection, tabs, buttons). `[ui] glyphs =
auto|unicode|plain`: plain only replaces the size bar, minimap, dashed rule and change mark;
`─ ━ │ ▸ ● ✓ ✗ ⚠ → ·` still draw; ~25 ad-hoc `Glyphs::Plain` branches.

### 6.3 Raw styling outside the theme

| Item | Count | Worst cases |
|---|---|---|
| Colour literals | 19 (18 legitimate: images, testkit) | `ui/tutorial.rs:658` `Color::DarkGray` |
| HTTP status → colour mappers | **6** | `tools/proxy/render.rs:919`, `tools/ritual/render.rs:1205`, `tools/target/services/url_render.rs:110`, `shell/context_line.rs:1365`, `tools/recast/render.rs:1654`, `tools/cast_settings/render.rs:325` — disagree on 1xx (muted vs danger), 3xx, 4xx, bold; `theme.syntax.http_status_*` unused outside the editor |
| Severity styles | 3 copies + menu tag always `danger` | `tools/findings/render.rs:162`, `tools/scanner/render.rs:22`, `tools/target/surface_render.rs:770`; `ui/menu.rs:453` |
| Hand-built "chip on" (`BOLD\|REVERSED`, BOLD+UNDERLINED) | 14 + ~10 | status bar, rail, context line, logger, proxy, ritual, target, URL table |
| `key_label()` hand-rolled | 27 (helper used 13×) | |
| Modifiers outside theme | 355 (BOLD 284, UNDERLINED 35, REVERSED 25, ITALIC 6, DIM 3, CROSSED_OUT 2) | tutorial emits DIM in none mode |

### 6.4 Borders, padding, constraints, sizes

- Pane chrome: one function `pane_block` (lens `Borders::TOP` rule `━`/`─`; classic
  `Borders::ALL` Thick/Plain) — **copied** in `tools/deck.rs:190` and
  `tools/findings/render.rs:1145`. 15 overlay frames hand-built (`Borders::ALL` + Thick +
  `border_focus` + `surface`), one Plain overlay (Scanner picker). No Rounded/Double.
- Padding: no `Padding::`/margin anywhere; `padded()` (`tools/proxy/render.rs:469`, lens 1 left)
  used by 12 of ~40 bordered panes; ~45 panes draw flush to `block.inner()`.
- Constraints: 77 (mostly `Percentage`/`Fill(1)`/`Length(1)`, `Ratio(1,3)` in Recast); most
  layout is manual `Rect` arithmetic. Split clamp 6 cols / 3 rows.
- Fixed sizes: rail 17, list 62 / 56 / 44, exchange ≥ 36, too-small 60×16, dialog 58 (fit ≤ 100),
  palette 88×16, menu ≤ 56, quick menus ≥ 40, Space ≤ 100, help ≤ 100, walkthrough 84×26,
  Cast form 76, tutorial callout 64, Apprentice window 68×20, Tier-3 110×32, toasts **42 / 44 / 48**,
  form label columns **10 / 11 / 12 / 14 / 17**.
- Width breakpoints (19): 60 (too small, Canary), 70 (short text), 72, **80** (stack below; 13
  sites), **100** (two columns, wide status, Apprentice window, Scry), 110 (peek side by side),
  **120** (graph, scan tasks), 140 (Settings doc column), **150** (rail), 160 (URL detail),
  **182** (Recast 3rd column). No 200 breakpoint.

### 6.5 Glyphs

About 70 distinct glyphs. Vocabulary (`.claude/skills/hexe-tui-design/SKILL.md` §4): `▸` focus,
`━`/`─` rule, `‹ ›`, `·`, `│`, `┄`, size bar `▏…█`, `▀`, `▎`, `●`, `◆`, `↻ ✗ •`, `✓ ! ✗`, `»`, spinner,
`N+`. Drift: `▸` has 4 meanings (focus, cursor, submenu, cycle); `⚠` used in 4 files where the
vocabulary says `!`; one-offs `⏎ ⚑ ◷`; `◇` plugin marker; `×`/`○` scope marks.

---

## 7. Planned / not built

| Item | Source | UI it needs | Code today |
|---|---|---|---|
| **Familiar** | named in the brief | — | **not mentioned anywhere** in the repo (0 hits) — PLANNED, undefined (OPEN-QUESTIONS Q-02) |
| Coven (CO1–CO9, V6) | `PROJECT_CHECKLIST.md:303-317`, `docs/design/coven.md` | Coven tab: link wizard, members/roles, sync/conflicts, backups, inbox, send-request/finding preview | none (reserved `[coven]` key only) |
| Cauldron (N1–N5) | checklist:293-301, `docs/ux/cauldron.md` | Cauldron tab, transform-selection overlay, find & replace | core `ops`/`recipe` only, no `ToolId` |
| Oracle server K3/K7/K8 | checklist:122-127 | backend picker, health check, `hexe-oracle` copy | crate + backend exist; UI copy interactsh-only |
| Apprentice Tier 3 (AT*) | checklist:759-844 | goals/constraints entry, coverage, approval policy | run panel built, lane held off main |
| Entity graph EG5 / EG5b / EG6 | checklist:489-491, `docs/ux/entity-graph.md` | merged hosts, endpoint+method, params per endpoint, live refresh, tag/note dialogs, plugin pivot providers | core `graph/world` done; TUI not wired |
| M9c deferrals | decisions.md | visual node-link canvas, auto-suggest, chaining, in-flow cred picker | Orchestrate pivots exist |
| M6 insertion deferrals | decisions.md | multi-point scan-all, Intercept-request reveal, latched Ctrl-hover | none |
| Canary v2 | decisions.md | reverse deep scan, Canary↔Oracle cross-link | none |
| BK 1.1–5.x | checklist:438-451 | replay-as matrix, capture rules, importers, smart columns, macros, grimoire | P0 primitives |
| PL3–PL6 panels | checklist:383-424 | move/swap/dock panes, decks with user membership | resize only |
| Event log / toast history | shell.md, Dashboard | retrievable messages | Dashboard static placeholder |
| Editor find | keybindings §3.11 | find / next / previous | no action exists |
| UA3–UA6 | checklist:459-462 | feedback, key truth, wording | in progress |

---

## 8. What the 2026-11-24 audit got wrong (now)

Condensed from the appendices (A1 §18, A2 §13, A3 §9, A7 §1):

1. 12 overlay variants (CastForm added) plus Scry as a separate overlay; Apprentice can sit beneath another overlay.
2. Too-small: Dialog, Projects, Walkthrough **and** CastForm draw over it.
3. Lens/view tables come from per-tab descriptors (TV1–TV6); plugin tabs exist everywhere in the chrome.
4. Insertion checks dropdown and Quick Cast menu are **one** menu.
5. Tier-3 run panel, Run chip, Scry anchor chip, `quick cast` hint are new.
6. Apprentice is the 16th classic tab; rail hidden state is persisted; layout is a persisted tree (PL1).
7. Dead pivots MENU-01..03, FINDINGS-01/02 are **fixed**; Map Import row works; URL table is drawn under the lens; Canary hits open and pivot.
8. Response switch is `raw hex render`; Ritual gained Diff/Signal/Words/Lines columns, `outliers` chip, `m b o O`, Byte-range payloads.
9. The Inspector ships as **Cast Settings**; Transmuter/Comparer are places, not bench items.
10. Palette and help no-match strings exist; `hexe-oracle` backend is selectable but the Oracle UI ignores it.

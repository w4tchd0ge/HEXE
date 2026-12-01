# 02 — UI/UX audit of HEXE (before the overhaul)

Code state: `main` `1140e381`, lens shell default. Evidence: the harness captures in
`docs/design/captures/` (cited by file name without the folder; `row` = 0-based screen row),
the real-binary captures in `captures/tmux/`, and code (`crates/hexe-tui/src/…` unless prefixed).
Principles: `00-skills.md` — `hexe-tui-design` (HEXE §n), gfargo `tui-design` (clutter audit,
breakpoint ladder, interaction-patterns), hyperskills `tui-design`, Laws of UX.

**Method.** Five audit lanes (AU1 shell/overlays/modes, AU2 Traffic/Held/editor/render,
AU3 bench tools, AU4 Map/Findings/Signals/Jobs/Settings/plugins, AU5 cross-cutting) read every
capture of their views at 80×24, 120×40 and 200×60, ran the gfargo clutter audit and floor test,
and re-checked the 2026-11-24 audit's findings against captures and code. The lead merged them,
added A-650 from the tmux run, and grouped duplicates (§2). Severity: **blocker** = a task cannot
be done · **major** = frequent harm, safety or wrong information · **minor** · **polish**.

## 1. Summary

| lane | findings | blocker | major | minor | polish | old findings re-checked (fixed / open / obsolete) |
|---|---|---|---|---|---|---|
| AU1 shell, overlays, modes (A-001–A-097) | 97 | 0 | 23 | 43 | 31 | 104 (11 / 88 / 5) |
| AU2 Traffic, Held, editor, render (A-150–A-204) | 55 | 0 | 16 | 32 | 7 | 56 (1 / 52 / 0; 3 partly or unverified) |
| AU3 Recast, groups, Cast Settings, Ritual, Transmuter, Comparer, Quick Cast (A-250–A-301) | 52 | 0 | 18 | 29 | 5 | 73 (1 / 71 / 1 partly) |
| AU4 Map, Run, Findings, Signals, Jobs, Extensions, plugin tab, Settings, Apprentice lens (A-350–A-411) | 62 | 0 | 16 | 30 | 16 | 107 (24 / 78 / 3; 2 partly) |
| AU5 cross-cutting (A-500–A-645) | 100 | 0 | 39 | 42 | 19 | 23 (0 / 21 / 1; 2 partly) |
| lead (A-650) | 1 | 0 | 0 | 1 | 0 | — |
| **total** | **367** | **0** | **112** | **177** | **78** | **363 old: 37 fixed, 310 open, 10 obsolete** |

No blocker remains: UA1 fixed the four from 2026-11-24 and UA2 most dead pivots. About 85 % of
the old findings are still open — UA3–UA6 have not started — so the overhaul's work packages
**absorb UA3–UA6** (OPEN-QUESTIONS Q-05).

What is already good and must be kept (positive findings): frameless lens shell with border
depth 0 and 12 % chrome on Traffic at 80×24; live-keymap hints with a stated give-way order
(A-560); text-entry contexts swallow typing (A-573); terminal restore guard, panic hook and
handover (A-622, verified live in `tmux/real__after-quit__120x40`); on-demand rendering and
windowed lists (A-626); tool runs already follow the outbound recipe — argv review, scope
confirm, excluded never run (A-614); job/scan states pair glyph + colour (A-540); 60×16 floor
holds for Traffic and the too-small notice is correct (A-605).

## 2. Themes (worst first) and duplicate clusters

Each theme lists the findings that say the same thing in different views; the redesign cites the
first id of a cluster. `→ REDESIGN §` names where it is resolved.

| # | Theme | Cluster (duplicates in brackets) | Sev | → REDESIGN |
|---|---|---|---|---|
| T1 | **Outbound actions fire without target + scope + volume on screen.** Four different gates; single Cast has no scope check; Quick Cast fires 1 000 requests on Enter; Ritual target on 1 of 4 views; Tier 2 starts unasked; Tier-3 allow-always on one shifted key; remembered runs queue silently; scan tasks have no target column | A-251 (A-250 = A-607), (A-254 = A-056 = A-368 = A-606), (A-252 = A-608), A-253, A-269, (A-079 = A-612), (A-086 = A-610), A-366, A-367, A-365, A-609, A-615 | major | §2.6 Outbound confirm, §2.6 Target chip, P4 |
| T2 | **Pivots — the core — are slow and hidden.** Send-to never switches (+1 chord on 10 paths); `. pivot` hint only ≥150 cols; pivot rows load late and lead with useless rows; graph edges without UI; no `graph_node` in Oracle, Ritual, Jobs, plugins; Map `Next` can be cut off; "Show in Traffic" has no common key | A-590, (A-007 = A-156 = A-351 = A-301), (A-052 = A-598), A-592, A-593, A-591, (A-355), A-357, (A-594 = A-380), (A-090 = A-595), A-385, A-396 = A-641 | major | §3.5 Pivot flows, P1 |
| T3 | **Navigation is split over four menus with clashing letters.** Go, Space ▸ Go, lens chip menu, palette; `x`/`e` differ between Go and Space; lens vs classic letters reuse `n u o` for scope/run | (A-030 = A-031 = A-561), A-035, A-033, A-050, A-562 | major | §3.1 Keymap, §2.7 Quick menus |
| T4 | **Two chord notations and hard-coded keys in copy.** `^R M-I Sh-F9` vs `Ctrl+R Alt+I`; literal keys in ~15 strings | (A-008 = A-157 = A-082 = A-404), A-268, A-364, A-390, A-176 | major | §2.4 Typography (key labels), §3.4 Help |
| T5 | **Legacy-terminal chord collapse into consequential keys.** `ctrl+shift+t`→intercept toggle, `ctrl+shift+w`→close tab, `ctrl+shift+m`/`shift+enter`→send; guard test blind | (A-563 = A-097 = A-085), A-564, A-565 | major | §3.1 rule K3, WP-04 |
| T6 | **Same verb, different key; destructive bare letters without confirm.** `x` clear-filter vs clear-finished-scans vs unload plugin; `y` copy vs approve; `delete` delete vs cancel vs reset; `s` sort vs set status; no key to cancel a cast; no editor find | (A-566 = A-567 = A-371 = A-391 = A-609), A-568, (A-169 = A-570), A-569, A-574 | major | §3.1 verb table |
| T7 | **State shown wrongly or lost.** Host crumb reads as the proxy listener; filter chips vanish on wider screens; minimap solid red at 50k rows; Cast Settings shows the inactive option in accent; finding status invisible at 80; Oracle health lost at 80; proxy-stopped not reflected; no-project in-memory never stated; toasts not retrievable | (A-001 = A-150 = A-525), (A-003 = A-197 = A-601 = A-352), (A-151 = A-354 = A-506), A-275, A-378, A-384, (A-152 = A-180), A-016, A-059, (A-015 = A-617 = A-188), A-002, A-200 | major | §2.6 Context line, status line, event log |
| T8 | **One design system, many copies.** 6 HTTP-status mappers; severity spelled 4 ways in 3 styles; hand-built chips/key labels/frames; `pane_block` copied; padding helper on 12 of ~40 panes; label columns 10–17; toast widths 42/44/48 | A-520, (A-521 = A-370), A-620, A-024, (A-500 = A-501), A-503, A-621, A-279 | major | §2 Design system, WP-01/02 |
| T9 | **Colour carries meaning alone; weak 16-colour and no high contrast.** Map status bar hue-only; light-16 accent = info = Blue; light-16 warn = Yellow on white; insertion candidates 1.45:1; no high-contrast palette | (A-530 = A-350), A-531, A-532, A-533, (A-534 = A-088), A-536, A-537, A-285, A-195 | major | §2.2 Colour roles |
| T10 | **Responsiveness: a breakpoint zoo, more truncation at 200 than at 80.** 12 distinct widths; columns fixed; Recast/exchange 38-cell halves at 80; hex clipped; Held/sockets ignore the ladder; 200×60 views 4 % ink | A-600, A-510, (A-257 = A-603 = A-168), A-165, (A-177), (A-185), A-602 = A-196, A-604, A-505, A-171 | major | §2.1 Layout tiers |
| T11 | **Mouse: capture cannot be released; wrong right-click; press-fire on destructive.** | (A-028 = A-580), (A-029 = A-581 = A-584), A-582, A-583, A-585, A-586, A-587, A-588, A-589, A-650 | major/minor | §3.3 Mouse model |
| T12 | **Discoverability: help is a 670-row dump with the wrong "Here"; footers favour globals.** | A-046, (A-045 = A-528), A-044, A-047, A-007, A-039, A-571, A-010 | major | §3.4 Help system |
| T13 | **Plugin tabs cannot follow the design system.** 8 style roles, no entity binding, no empty state, own row 0, no consequence flag, no captures | (A-640 = A-395), (A-641 = A-396), (A-642 = A-394), (A-644 = A-397), A-643, A-393, A-398, A-645 | major | §5 Plugin tab contract |
| T14 | **Views off the shared grammar.** Held (60 % chrome, one layout), sockets (no exchange), Ritual header, Comparer lists, Apprentice lens without rules, Dashboard stub, second evidence model | A-181/A-185, A-177, A-279/A-280, A-297/A-300, A-402, A-188, A-193 | major | §4 per-view |
| T15 | **Trust copy.** "your pentest data never leaves this box" while an MCP client is connected | (A-077 = A-403 = A-613) | major | §4 V-APPR-LENS, O-APPR |

## 3. Coverage of the required checks

| Check | Where | Key findings |
|---|---|---|
| Spacing and alignment | AU5 theme 1 + lane clutter tables | A-500, A-501, A-502, A-504, A-505, A-507–A-510, A-019, A-020, A-072 |
| Visual hierarchy, focus, status colour only for status | AU5 theme 2; AU1 S-PANE | A-520–A-529, A-022, A-524, A-356 |
| Colour (16/256/truecolor, NO_COLOR, contrast, colourblind) | AU5 theme 3; tmux colour captures | A-530–A-541; NO_COLOR keeps focus (rule weight, reverse bar: `tmux/traffic__populated-nocolor__120x40`) |
| Keyboard (conflicts, tiers, consistency, modal keys, text fields, dangerous keys) | AU5 theme 4; AU1 | A-560–A-575, A-030–A-033, A-046, A-097 |
| Mouse (targets, hover, drag, wheel, selection) | AU5 theme 5; AU1 S-HOVER | A-579–A-589, A-028, A-029, A-650 |
| Pivot friction (counts, cuts) | AU5 theme 6 | A-590–A-598 (5 cuts: median 3 → 2 keys; 4 MISS reachable) |
| Responsiveness (80×24 breaks, 200×60 waste) | AU5 theme 7; lane floor tests | A-600–A-605; 80×24 failures: tutorial Look strip (A-068), V-EXCH (A-165, A-168); 60 cols captured only for Traffic (holds) |
| Destructive and outbound (target + scope visible) | AU5 theme 8; AU3; AU4 Run/Scans | A-606–A-617, A-250–A-254, A-364–A-368 |
| ratatui 5 dimensions | AU5 theme 9 | architecture A-620/A-621 (redesign), terminal safety A-622/A-623 (good / emoji residue), styling A-624, event handling A-625, render performance A-626 (good) |
| Plugin readiness | AU5 theme 10; AU4 V-PLUGIN | A-640–A-645, A-393–A-398 |

### Clutter audit and floor (merged from the lanes)

| view | border depth | chrome % 80×24 / 200×60 | signals over budget | 80×24 floor |
|---|---|---|---|---|
| Traffic list | 0 | 12 / 30 | 6 signals per row; size twice | holds |
| Traffic exchange | 0 | 24 / 43 | focused rule 4 cues | **fails** (38-cell halves, hex clipped) |
| Held | 0 | **60 / 53** | intercept ×3, empty queue ×3 | weak (Drop missing) |
| Recast | 1 | 61 (incl. line numbers) | shown attempt bold+underline only | wraps at 38 cells |
| Ritual results | 1 | 69 | progress ×4 | fits; controls vanish < 65 cols |
| Map tree | 0 | 12 / 11 | up to 7 per row | holds |
| Map card | 0 | 37 / 24 | — | holds |
| Findings list | 1 | 1:1 chrome:data | count ×3 | status lost |
| Jobs › scans | 2 | 22 / 35 | count ×4 | target lost |
| Oracle | 1 | 42 | — | health lost |
| Canary empty | 2 | — | 4 empty states | holds |
| Transmuter | 0–1 | 83 (one data row) | bar repeats per panel | holds |
| Go / Mode / Space / palette / help / menus / dialogs | 1 | 20–30 | letter 3 cues | holds |
| Tutorial Look strip | 0 | 9 | — | **fails** (A-068) |

## 4. Per-view verdict

**Polish** = keep the structure, fix within it. **Redesign** = the structure itself changes.

| view ID | verdict | because |
|---|---|---|
| S-CTX context line | **redesign** | host crumb misreads, switcher collapses, give-way inverted (A-001–A-004, A-601) |
| S-EXL exchange line | polish | A-005 |
| S-RAIL rail | polish | A-016–A-020 |
| S-TABBAR classic tab bar | polish (freeze) | A-025 |
| S-PANE pane chrome | polish | one exported API, fewer cues (A-022–A-024) |
| S-STATUS status line | **redesign** | notation, hint order, toast takeover (A-006–A-013) |
| S-TOAST toasts | **redesign** | no record (A-013–A-015) |
| S-SMALL too small | polish | A-026 |
| S-HOVER hover | polish | A-027, A-028 |
| O-GO navigation menu | **redesign** | becomes the one navigation surface (A-030–A-033) |
| O-MODE mode menu | polish | A-036, A-037 |
| O-SPACE Space menu | **redesign** | verbs only, same component (A-034, A-035) |
| O-PROMPT prompt line | polish | A-038 |
| O-PALETTE palette | polish | A-039–A-043 |
| O-HELP help | **redesign** | live "Here", priority tiers (A-044–A-048) |
| O-MENU context/pivot menu | polish (+ pivot section redesign) | A-049–A-053, A-592, A-598 |
| O-QCAST Quick Cast menu | polish | outbound footer + confirm (A-054–A-056, A-254) |
| O-CASTFORM Cast form | polish | A-057 |
| O-DIALOG dialogs | polish | key-line placement, quit loss (A-058, A-059) |
| O-PROJECTS / O-STARTUP | polish | A-060, A-061 |
| O-WALK / O-TERM / O-TUT-Q / O-TUT-MAP / O-TUT-LAST / O-PRACTICE / O-TIP / O-TOUR | polish | A-062–A-076 |
| O-TUT-STEP tutorial step | **redesign** | 80×24 strip unreadable (A-068–A-070) |
| O-APPR Apprentice window | **redesign** | trust claim, Tier 2 confirm, start clutter (A-077–A-085) |
| O-APPR-T3 Tier-3 panel | polish (safety) | A-086 |
| O-SCRY Scry | polish | A-087 |
| O-EXTED external editor | polish | no finding |
| M-INS insertion points | **redesign** | colour-only points, landing, hosts (A-088–A-091) |
| M-MARK / M-RESIZE / M-ICPT | polish | A-092–A-097 |
| V-TRAFFIC | polish | A-150–A-163, A-195–A-201 |
| V-EXCH | polish | one-pane form under 100, adaptive hex (A-164–A-168) |
| V-WS sockets | **redesign** | onto the Traffic grammar (A-177–A-179) |
| V-LOG Logger | polish | A-171–A-176 |
| V-HELD | **redesign** | list │ message grammar, honest states (A-180–A-187) |
| V-EDITOR | polish | find, hex, truncation honesty (A-164, A-165, A-169, A-204) |
| V-RENDER | polish | A-189–A-192 |
| V-EVIDENCE | **redesign** | fold into the exchange with marks (A-193) |
| V-DASH | **redesign** | becomes the event log + summary, or retires (A-188) |
| V-RECAST | polish (+ bar redesign) | target + scope next to Cast, state, stacking (A-250, A-256–A-268) |
| V-GROUP | polish | A-269–A-273 |
| V-CASTSET Cast Settings | **redesign** | name and Options view (A-274–A-278) |
| V-RITUAL | **redesign** | bench header, target everywhere (A-252, A-253, A-279–A-290) |
| V-TRANSMUTER | polish | A-291–A-294 |
| V-COMPARER | **redesign** | one list, aligned diff (A-295–A-300) |
| V-MAP-TREE | polish | A-350–A-354 |
| V-MAP-CARD | **redesign** (section order) | Next pinned, Job row lands (A-355–A-357) |
| V-MAP-URLS / V-MAP-SCOPE / V-MAP-CREDS | polish | A-359–A-363 |
| V-RUN | **redesign** | one dialog family, live keys, scope line (A-364–A-366) |
| V-CL-SITEMAP / V-CL-SERVICES / V-CL-GRAPH | polish (freeze) | A-408, A-409 |
| V-FINDINGS | **redesign** (list header, evidence row) | A-378–A-383 |
| V-ORACLE | **redesign** (context line) | A-384–A-388 |
| V-CANARY | polish | A-389, A-390 |
| V-JOBS | polish | A-376, A-377 |
| V-SCANS | **redesign** (task table) | A-367–A-375 |
| V-EXT | polish | A-391, A-392 |
| V-PLUGIN | **redesign** (contract) | A-393–A-398, A-640–A-645 |
| V-SETTINGS | polish | A-399–A-401 |
| V-APPR-LENS | polish | A-402–A-406 |

Totals: **23 redesign, 47 polish**. All redesigns keep the lens shell; none brings back tab bars or frames.

## 5. Lead finding

| id | view ID | capture | principle | sev | finding | fix direction |
|---|---|---|---|---|---|---|
| A-650 | S-PANE, V-TRAFFIC | `tmux/real__drag-gutter__120x40`, `tmux/real__resize-mode-right__120x40` | HEXE §7 mouse parity; interaction-patterns (drag affordance) | minor | In the real binary under tmux, dragging the list │ exchange `│` with SGR press/move/release did not move the split, while Resize mode (`F8 r →`) did. The harness has no drag scenario. Verify (the synthetic SGR sequence may differ from a real terminal's) before fixing. | Add a drag scenario to the capture harness; if confirmed, record the `│` as a `PaneGutter` with a ±1-cell grab margin (A-586). |

## 6. Findings register

The full tables from the lanes, unchanged except for headings. Old-finding status tables follow
each lane's findings.

### AU1 — shell chrome, overlays, menus, modes (S-*, O-*, M-*)

#### Findings
| id | view ID | capture | principle / anti-pattern broken | severity | finding (what, concrete) | fix direction |
|---|---|---|---|---|---|---|
| A-001 | S-CTX | traffic__populated__80x24/120x40/200x60 row 0 | hexe §10 labels; hyperskills labels/units | major | `proxy · 127.0.0.1:9000` glues the view name to the folded Host column. It reads as the proxy listener, which is really `:8080` (rail, quit dialog). | Label the fold `host 127.0.0.1:9000` and keep it apart from the view switcher. |
| A-002 | S-CTX | traffic__empty__80x24 row 0 vs traffic__populated__200x60 row 0 | discoverability layer 1; Hick inverse (hidden options) | major | The switcher shows `all proxy sockets` only while the list is empty. With rows it collapses to `proxy` even at 200 cols, so the other views disappear (SHELL-04). | Keep every view name from 100 cols; give the collapsed form a visible `▾` marker. |
| A-003 | S-CTX | traffic__populated__80x24 vs __120x40 vs __200x60 row 0 | gfargo breakpoint ladder (wider never shows less) | minor | Chips at 80: `2xx 3xx 4xx 5xx static scope`. At 120: only `static`. At 200: `static scope`, no status chips (SHELL-03). | Fit the line across list + exchange width; a wider terminal never shows fewer chips. |
| A-004 | S-CTX | traffic__populated__80x24 row 0 | hexe §7 everything an Action with a key | minor | The status chips 2xx…5xx are mouse-first. Their 57 filter actions have no chord (inventory §3.3), and no hint names a keyboard path. | Add a filter grammar (`status:5xx` in `/`) or chip keys; list them in help. |
| A-005 | S-EXL | traffic__populated__120x40 row 0 | gfargo removal test | polish | `#11 · proxy · 13:41:17 UTC`: "proxy" repeats the active view, so it adds nothing in Traffic › proxy. | Show the source only when it differs from the view (`all` view). |
| A-006 | S-STATUS | traffic__populated__80x24 last row; __200x60 last row | hexe §10 labels; proximity | minor | At 80/120 the left segment is a bare `11/20` with no noun. At 200 it reads `Traffic › 11/20` although the rail already names the lens (SHELL-08/09). | Use `11/20 flows` everywhere; drop the lens name when the rail shows it. |
| A-007 | S-STATUS | traffic__populated__120x40, __200x60 last row | Miller (00-skills §3 cap 5); vision (pivot first) | major | 4 hints at 80, 8 at 120, 11 at 200. 5 of the 11 are app-wide (`^G F8 ^Q ^P Space`). `. pivot` and `/ filter` appear only at ≥150. | Show the pane's verbs first (`Enter open · . pivot · ^R recast · / filter`). Fold the globals into `^P palette · Space menu`. Cap at 5–6. |
| A-008 | S-STATUS, O-MENU, O-PALETTE, O-HELP | traffic__populated__80x24 last row (`^R`, `M-I`); overlay__row-menu__80x24 (`Ctrl+R`, `Alt+I`, `Alt+Shift+D`) | consistency (hexe §13.4); SHELL-10 | major | The compact notation (`^`, `M-`, `Sh-`, `M-Sh-A`) is used in the status line and in body text; the long notation in menus, palette, help, dialogs and the tutorial. The compact form is explained nowhere. | Use one notation app-wide (long form). Allow compact only under give-way, with a legend line in help. |
| A-009 | S-STATUS, S-RAIL | traffic__populated__200x60 rows 58–59 | gfargo signals per state (≤2) | minor | `Intercept off` is shown in the status middle and in the rail Proxy block at ≥150. Below 150 the listener address appears nowhere. | The rail owns proxy state at ≥150. Without a rail, the status shows `127.0.0.1:8080 · Intercept off`. |
| A-010 | S-STATUS | no capture; `ui/status_bar.rs` has no rail-focus branch | interaction-patterns: footer for focus | minor | With the rail focused, the list's hints stay, including a false `Enter open` (SHELL-02). | Give the rail its own hint set (`↑↓ lens · Enter open · Esc back`). |
| A-011 | S-STATUS | traffic__exchange-open__80x24 last row | hexe §10 units/labels | polish | The editor position shows as an unlabelled `1:1`; classic shows `Ln 1, Col 1` (traffic__classic__120x40 row 38). | Use `Ln 1, Col 1`, or `1:1` with a fixed label in help. |
| A-012 | S-STATUS, M-INS | insertion__reveal__80x24 vs insertion__checks-menu__80x24 last row | consistency of mode naming | polish | The mode is called `INSERTION` (caps) and also `Insertion mode`. The other modes are `Mark rows` and `Resize panes`, and the Mode menu says `Insertion points`. | Use one form: `Insertion points · 3/10`. |
| A-013 | S-TOAST | toast__error__200x60 last row | proximity; SHELL-07 | minor | A toast replaces the whole hint segment even with 120+ free cells. At 80 it hides every key. | Draw the toast next to the hints, which give way from the left; replace them only below 100 cols. |
| A-014 | S-TOAST | toast__error__80x24 last row | hexe §10 toasts ≤44 cells, `what · next` | minor | `✗ Could not save the project: disk full (os error 28)` is 52 cells and names no next step. | `✗ Project not saved · disk full`; the detail goes to the event log. |
| A-015 | S-TOAST, O-SPACE | dashboard__stub__80x24 (Event log = welcome text); overlay__space-menu__80x24 row 13 `event log` | hyperskills "durable errors need a retrievable location"; hexe §10 honest | major | Toasts can't be retrieved. The Space ▸ App `event log` row opens the Dashboard's static welcome pane, so a disk-full error is gone after 8 s. | Build a real event log (toasts and errors with time), with a `!N` unread badge in the status line. Until it exists, drop the row. |
| A-016 | S-RAIL, S-STATUS | traffic__populated__200x60 row 0 (`◆` + blanks); overlay__projects-open__80x24 footer `no project · history in memory` | trust/data-loss; START-01/SHELL-09 | major | The project chip is an empty `◆` with no name. Below 150 cols nothing on screen says that no project is open and history lives in memory only. | Chip `◆ no project · in memory` (warn), and the same in the status line below 150. |
| A-017 | S-RAIL, O-GO, O-SPACE | traffic__populated__200x60 rail; overlay__go-menu__80x24 row 6; overlay__space-menu__80x24 row 16 | consistency (one encoding per state) | minor | Findings shows `–` in the rail and the Go menu but no count at all in the Space menu; every other row shows `0`. | One encoding: `–` = not loaded (explained in help), `0` = none. |
| A-018 | S-RAIL | traffic__intercept-on__200x60 row 58 | gfargo truncation (reserve the ellipsis) | minor | `Intercept on · 2` is cut without `…` (pending lost) and starts one column left of the other rail rows. | Use `Held 2 · on`, or cut with `…` on the rail's own indent. |
| A-019 | S-RAIL | traffic__populated__200x60 rows 21–49, 55–57 | gfargo chrome-to-data; removal test | polish | The listener is split over two rows (`● 127.0.0.1` / `:8080`). About 29 rail rows are empty while the bench says `nothing pinned`. | Put `● 127.0.0.1:8080` on one row; use the free rows for recent items and pivots. |
| A-020 | S-PANE, S-RAIL | traffic__populated__200x60 rows 22–57 | gfargo chrome-to-data (30 % at 200×60) | polish | Two full-height `│` separators run through 36 blank rows under a 20-row list (≈72 cells of pure chrome). | Separators end where both neighbours end, or the empty list area gets a muted end-of-list line. |
| A-021 | S-RAIL, S-STATUS, S-CTX | no capture (inventory §4.3 #3) | hexe §7 wheel scrolls what is under the pointer | minor | The wheel does nothing over the rail, status line and context line, and the bench can't be wheeled. | Wheel over the bench scrolls it; over the switcher, cycles views. |
| A-022 | S-PANE | traffic__exchange-open__80x24 row 1 `━ ▸ Request · 245 B ━━` | gfargo budget 1 colour + 1 non-colour cue | polish | A focused rule carries 4 cues: heavy `━`, accent colour, `▸` and bold title. | Keep heavy rule + accent; save `▸` for rows (see A-023). |
| A-023 | S-PANE, O-MENU, O-WALK | overlay__row-menu__80x24 `Highlight ▸`; onboarding__walkthrough-ca__80x24 `[ Next ▸ ]`, `[ ◂ Back ]`; overlay__lens-menu__80x24 `▸ ✓` | hexe §4 a glyph means one thing | minor | `▸` means focus, selected row, submenu and "next" (4 meanings); `◂` is not in the vocabulary. | `▸` only for focus/selection; `›` for submenu; `→`/`←` (or words) on buttons. |
| A-024 | S-PANE | no capture; `tools/deck.rs:190`, `tools/findings/render.rs:1145` | hexe §4 "draw through pane_block"; plugin followability | minor | Two copies of `pane_block` already drift; a plugin tab has no single chrome API to follow. | Delete the copies and expose one `pane_block` (plus deck title) to plugins. |
| A-025 | S-TABBAR | traffic__classic__80x24 row 0 | gfargo overflow cue both sides | polish | Classic at 80 shows 8 of 16 tabs with a `›` on the right only. Findings and Apprentice are off-screen and no project label is shown (SHELL-15). | Scroll the strip so the active tab stays centred, `‹ ›` on both sides, project label in the status line. |
| A-026 | S-SMALL, O-DIALOG, O-TERM | traffic__too-small__50x14; dialog__quit__80x24 `Quit hexe?`; onboarding__terminal__80x24 `HEXE could not tell`; tutorial__question `Welcome to HEXE` | consistency (copy) | polish | The brand is written `hexe` and `HEXE` on adjacent first-run screens. | One spelling in UI copy; `hexe` only for the binary/command. |
| A-027 | S-HOVER | no capture; `theme/mod.rs:236` `Some(_) => st` | hexe §7 mouse parity / §9 feedback | polish | Filled controls (default button, selected row, active chips) get no hover change (SHELL-12). | Hover on a filled control = underline, or a lighter step of its own background. |
| A-028 | S-HOVER (mouse) | no capture; `terminal.rs:314` `?1003h` always on | 00-skills C6; interaction-patterns: mouse off switch | major | Mouse capture can't be released and no action exists for it. Native text selection needs an undocumented Shift bypass (named only on the Dashboard). | Add a `mouse.capture_toggle` action, a status chip while off, and the Shift bypass at the top of help. |
| A-029 | S-STATUS, O-APPR (mouse) | no capture; `app.rs:4790` (inventory §4.3 #2, #5) | Fitts/expectation; destructive on press | minor | Right-clicking a status hint, chip or rail row opens the focused pane's menu. `Sh-F9 halt` and Apprentice Stop fire on press, not release. | Right-click on chrome = that control's menu or nothing; destructive controls fire on release. |
| A-030 | O-GO, O-SPACE | overlay__go-menu__80x24, overlay__space-menu__80x24 (.ansi underlined letters) | consistency; muscle memory; QUICK-08 | major | `x` = Extensions in Go but transmute in Space. `e` = Settings in Go but Extensions in Space. Comparer is Go `C` / Space `d`; Transmuter is Go `u` / Space `x`. | One letter table shared by every quick menu; a letter means one destination. |
| A-031 | O-GO, O-SPACE, O-MENU (lens chip), O-PALETTE | overlay__go-menu (no Dashboard); overlay__space-menu Go column (lenses only); overlay__lens-menu (15 `Go to …` rows incl. Dashboard) | Hick; one way to do one thing | major | Four navigation surfaces, each with a different set of places. A user can't learn where "go" lives. | One navigation menu (Go); the lens chip opens it; Space keeps verbs only. |
| A-032 | O-GO, O-SPACE, O-MODE | overlay__go-menu__80x24.txt (22 of 27 rows show no key) vs .ansi | hexe §4 never colour/weight only; gfargo signal budget | minor | The key letter is drawn inside the word as accent + bold + underline (3 cues). In a plain-text capture, or for a reader who misses the underline, no key shows (TUTORIAL-13). | Key column on the left (`t  Traffic`), letter in `key` colour; drop the in-word underline, or keep it as the only cue. |
| A-033 | O-GO | overlay__go-menu__80x24 rows 3–13 | vision: label + at most one hint; QUICK-07 | major | Go lists Held, Signals, Transmuter, Comparer, Bench, Extensions with no description. The Mode menu describes every row (overlay__mode-menu__80x24). | Add a muted one-phrase hint per row at ≥100, under the highlighted row at 80. |
| A-034 | O-SPACE | overlay__space-menu__120x40 rows 29–39 | L19 "one overlay component"; consistency | minor | Space is a full-width bottom sheet with only a top rule. Go and Mode are centred framed boxes. | One quick-menu component with one placement rule. |
| A-035 | O-SPACE | overlay__space-menu__80x24 rows 12–21 | Hick (33 rows at once) | minor | Four columns, 33 entries. The useful column (`Act on #11`) sits beside a Go column that duplicates O-GO. | Space = Act / Find / App. Navigation moves to Go (see A-031). |
| A-036 | O-MODE | overlay__mode-menu__80x24 rows 6–12 | consistency | polish | Chords are shown for Insertion (`F9`) and Intercept (`^T`) but not for Resize (`Shift+F11` exists). A blank top row sits inside the frame here and not in Go. | Show every row's chord; one padding rule for quick menus. |
| A-037 | O-MODE, M-RESIZE | overlay__mode-menu__80x24 row 9; mode__resize-panes__80x24 last row | honest unavailable (hexe §10) | polish | The Resize row at 80 is offered. Choosing it only repeats its own description as a toast (`Resize panes · one pane here · open the exchange`). | Draw the row disabled (text_disabled + reason); Enter on it does nothing new. |
| A-038 | O-PROMPT | overlay__go-to-id__80x24 rows 20–21 | gfargo states; QUICK-15 | polish | `# 17` gives no valid range. An error is marked by colour/weight only (code `ui/quick_menu.rs:728`). | Placeholder `1–20`; error with `✗` and a word. |
| A-039 | O-PALETTE | overlay__palette-empty__80x24 rows 4–18 | Hick; interaction-patterns recents; QUICK-10 | minor | An empty query lists actions in registry order: Toggle intercept, Sort history…, Highlight… No recents, no ranking for the current pane, no count or scroll cue. | Recents first, then the focused pane; `N actions ↓` in the footer. |
| A-040 | O-PALETTE | overlay__palette-query__80x24 rows 5–8 (`Message:`, `Target:`, `Proxy:`) | vision (names from lens); consistency | major | Palette categories use classic tool names (Proxy, Target, Message) while the lens shell says Traffic and Map. Typing `map` or `traffic` does not find the matching actions. | Category = the lens or place name, with the old name as a search keyword. |
| A-041 | O-PALETTE | overlay__palette-query__80x24 row 8 | precision over recall; QUICK-12 | polish | `send to rec` also lists `Apprentice: Send the prompt to the Apprenti…`. | Score floor: drop matches below a threshold. |
| A-042 | O-PALETTE | overlay__palette-nomatch__80x24 rows 4–5 | empty-state recipe (hexe §10) | polish | `No matching actions` offers no next step, and the footer still says `Enter run`. | Add `? lists keys · Esc clears`; hide `Enter run` while nothing matches. |
| A-043 | O-PALETTE, O-HELP, O-PROJECTS, O-GO | overlay__palette-empty__80x24 rows 19 + 21; overlay__help__80x24 rows 22–23 | gfargo signals (2 for one fact) | polish | Keys are printed twice: the frame footer and the status line both say `Enter run · Esc close`. | Keys in the status line only; the frame footer carries counts and scroll cues. |
| A-044 | O-HELP | overlay__help__80x24 row 3 `Here: global > proxy > history > list` | jargon; QUICK-09 | minor | Help's second line is the internal keymap context chain. | `Traffic list` as a plain heading, or nothing. |
| A-045 | O-HELP | overlay__help__80x24 rows 5–14 | Hick; priority | minor | The first screen shows Space, peek, sort and highlight. `Enter open`, `. pivot` and `^R recast` are absent, and 650 more rows follow. | Lead with the pane's top 5 verbs, then this pane, then elsewhere (collapsed). |
| A-046 | O-HELP, M-MARK, M-RESIZE, O-APPR | no capture; `app.rs:1631-1634` uses `tool_chain()` not `chain()` | key truth; QUICK-02 / APPRENTICE-04 | major | Help opened inside a mode or over the Apprentice window lists the tool's keys as "Here" and the mode's or window's keys as elsewhere / "not active". | Build help from the live `chain()` (mode, overlay or window first). |
| A-047 | O-HELP | overlay__help__80x24 title; overlay__space-menu__80x24 `? keys`; dashboard__stub__80x24 status `? help` | one name per thing | polish | One overlay has three names: Keyboard shortcuts, keys, help. | Call it `Keys` (title `Keys · Traffic list`) everywhere. |
| A-048 | O-HELP | overlay__help__80x24 row 22 `↓ 650 more` | discoverability; QUICK-14 | polish | The footer names no scroll key. | `↓ 650 more · PgDn`. |
| A-049 | O-MENU | overlay__row-menu__80x24 rows 6–22 (no title) vs overlay__copy-as `Copy as` | gfargo destructive shows target; MENU-07 | minor | The row menu has no title, so `Delete…` and `Send…` don't say they act on #11. | Title `#11 POST /api/v1/cart`. |
| A-050 | O-MENU | overlay__lens-menu__80x24 rows 3–17 | gfargo removal test / signals | polish | `Go to` is repeated on 15 rows, and the current row has both `✓` and `▸`. Chords are shown for 2 of 15 rows (QUICK-16). | Header `Go to`, plain place names, every chord shown; merge into Go (A-031). |
| A-051 | O-MENU | overlay__copy-as__80x24 vs overlay__row-menu__80x24 rows 14–16 | one way to do one thing | polish | The Copy as submenu repeats the three copy rows that are already in the row menu. | Row menu shows a `Copy as ›` submenu only. |
| A-052 | O-MENU (pivot) | no capture (pivot needs the engine, MANIFEST); inventory §2.4 `Pivot · loading…` 3–5 s | vision (pivot fast); Doherty | major | Pivot rows, the core interaction, arrive after an async graph query that can sit on `loading…` for seconds. Meanwhile Enter runs the first static row. | Cheap local pivots right away (same host, original, its finding); slow ones stream in below without moving the selected row. |
| A-053 | O-MENU | overlay__row-menu__80x24 rows 7–12 | consistency with help/palette | minor | `Send to Ritual  Alt+I`: the menu shows only the fallback, while the palette shows `Alt+I  Ctrl+I (kitty)`. The Comparer, evidence and copy rows show no chord. | The menu shows the primary chord and the fallback is in help; show the chord for every bound row. |
| A-054 | O-QCAST | insertion__checks-menu__80x24 rows 4, 16 | honest state; MENU-10 | minor | The title `path.segment · no checks match` sits over 5 Saved Casts. The last row repeats it, cut to `No checks ma…` inside a 54-wide box. | Title `Cast at path.segment`; one muted line `no checks for this point`, never cut. |
| A-055 | O-QCAST, S-STATUS | insertion__checks-menu__80x24 last row | key truth for the focused surface | minor | With the menu open, the status line shows insertion-mode keys (`Tab next · Enter for checks · Esc lea…`), cut mid-word, and `Esc` is lost. | The status line shows the menu's keys (`letter/Enter run · Esc close`). |
| A-056 | O-QCAST | insertion__checks-menu__80x24 rows 6–10, 17 | confirmation proportional to impact (hyperskills; 00-skills C5) | major | `Numbers 0–999 · 1,000 requests` and similar rows send at once on Enter (`Enter starts at once · scope checked`). There is no confirm, even at 1,000 outbound requests. | Confirm above a threshold (e.g. > 100 requests) that names target and count; Cancel is the default. |
| A-057 | O-CASTFORM | no capture; `ui/cast_form.rs:27` (inventory §4.3 #7) | Fitts (≥3-cell targets) | minor | The form's `‹ ›` cyclers are 1-cell targets. | Make the whole field clickable; the wheel cycles. |
| A-058 | O-DIALOG | dialog__history-delete__80x24 rows 11, 22 | proximity / one key-line location | minor | The dialog's keys are in its body (`Del or Y deletes · Esc keeps it`) and the status right is empty. Menus and palette put keys in the status line, so this is a third placement. | Dialog keys go in the status line; the body states only target and consequence. |
| A-059 | O-DIALOG | dialog__quit__80x24 row 9; `app.rs:5629-5646` (`held()` warns only for `project.temporary`) | data loss must be named (gfargo confirmation) | major | With no project (history in memory, `main.rs:215`) Quit names only the proxy. It does not say that all captured history is discarded, and Enter = Quit. | Add `20 requests in memory will be lost`, and make Cancel the default in that state. |
| A-060 | O-PROJECTS | overlay__projects-new__80x24 rows 4–6 | START-05; honest affordance | minor | The selected row is an instruction (`▸ Type a project name  letters, digits…`) while the footer says `Enter pick`. | Instruction as a placeholder; `Enter create` only once a name is typed. |
| A-061 | O-PROJECTS | overlay__projects-open__80x24 row 5 | discoverability; START-08 | polish | `No other projects yet  New project… creates one` gives no key, and the example project and tutorial go unmentioned. | Clickable row `New project…` with its key; second row `Open example project`. |
| A-062 | O-WALK | onboarding__walkthrough-check__80x24 rows 12–13 | ONBOARD-03 names | minor | Step 4 says `Proxy › HTTP history` and `Target` under the lens shell, which has Traffic and Map. | Use the shell's names (from the descriptor table). |
| A-063 | O-WALK | onboarding__walkthrough-authorized__80x24 rows 14–20 | gfargo chrome-to-data (28–36 %); ONBOARD-05 | polish | A fixed 26-row box holds 7–12 lines, leaving 7–10 blank rows. Keys are only in the frame footer while the status line is empty. | Size the box to its content (max 26); keys in the status line (A-058). |
| A-064 | O-WALK | onboarding__walkthrough-check__80x24 rows 6–8 `… Proxy starting` | hexe §4 vocabulary (spinner) | polish | `…` is used as a waiting status glyph. | Spinner while waiting, `✓`/`✗` when done. |
| A-065 | O-TERM | onboarding__terminal-first-start__80x24 rows 3–21; `onboarding/terminal_app.rs` (unchanged since audit) | reversibility; ONBOARD-02 | major | One `Up`+`Enter` (Linux console) switches the app to 16 colours and ASCII glyphs and saves it. `This sets:` previews this, but no way back is named. | Add `Change later: Settings › Terminal`, and a toast after applying with an undo key. |
| A-066 | O-TERM, O-WALK, O-TUT-Q | status rows of onboarding__terminal (`Terminal │ first start`), onboarding__walkthrough-* (`Traffic › First-run walkthrough`), tutorial__question (`Welcome │ first start`) | consistency | polish | Three formats for the left segment across the first-run cards. | `First start › <card> · 2 of 4`. |
| A-067 | O-TUT-Q | tutorial__question__80x24 rows 10–16 | button names its outcome | polish | One `[ Start ]` button serves all three rows, including `No tutorial`. | The button label follows the choice (`Start tutorial` / `Tips only` / `No tutorial`). |
| A-068 | O-TUT-STEP | tutorial__step-look__80x24 row 22 | gfargo floor at 80×24; TUTORIAL-03 | major | At 80×24 the Look step is a one-line strip. The text is cut at 36 cells (`Someone browsed the Acme demo shop…`), with no title, no step count and 4 buttons. | Use the box form at 80×24 (3–4 rows, word-wrapped); the strip form only below 18 rows. |
| A-069 | O-TUT-STEP | tutorial__step-look__80x24 last row (`Esc leave` only) | hexe §7 show the key; TUTORIAL-02 | major | A Look step names no key for Next in the status line. | `Enter next · Esc leave` from the live keymap. |
| A-070 | O-TUT-STEP | tutorial__chapter-two__80x24 rows 1–6 | callout must not hide its subject (TUTORIAL-10 sibling) | minor | The callout covers the list header and rows 1–5 of the list the step asks the user to search. | Anchor the callout on the side away from the target rows (bottom here). |
| A-071 | O-TUT-MAP | tutorial__map__80x24 rows 4–15 | gfargo signals | polish | `▸` sits on chapter 1, while chapter 2 has `✓` and the header counts leads. `[ Continue ]` doesn't say which chapter it continues. | `[ Continue: 3 Getting around ]`; selection starts on the next open chapter. |
| A-072 | O-TUT-LAST | tutorial__last-card__80x24 rows 8–11 | gfargo alignment; A-008 notation | polish | `Ctrl+Space cast` breaks the two-column key grid, and the right column touches the border (`a card┃`). Long chords here, compact in the status line. | Fixed key column width = longest label; 1-cell right padding. |
| A-073 | O-TUT-LAST | tutorial__last-card__80x24 last row `Tutorial │ Practice tasks · palette` | copy clarity | polish | The left segment reads like a crumb but is a hint. | `Tutorial complete`; hints on the right. |
| A-074 | O-PRACTICE | tutorial__practice__80x24 rows 8–14 | gfargo always-on markers (7/7); jargon | polish | `[ Hint ]` appears on all 7 rows. `Make a withheld variable fill` is jargon. | Hint for the selected row only (`h hint`); plain task wording. |
| A-075 | O-TIP | no capture; `assets/keymap.default.toml:1224-1225` (`tip.ok = []`, `tip.dismiss_forever = []`) | hexe §7 keyboard-first; TUTORIAL-11 | minor | A tip's OK and Don't-show-again can be done only by mouse or palette. | Put suggested chords in the provisional table (keybindings §3.11) for the user's keymap pass. |
| A-076 | O-TOUR | no capture; `ui/live.rs:425` unchanged since audit | TUTORIAL-10 | minor | The pointer draws over the title, the box covers the rows it describes, and the dismissing key edits what is under it. | Place the box away from the anchor; a tour takes no edit key. |
| A-077 | O-APPR | apprentice__lens-inbox/activity/cage__80x24 row 1; apprentice__window-running__80x24 row 13 `1 MCP client connected` | honesty (spec §13 open); hexe §10 | major | `your pentest data never leaves this box` is shown on every Apprentice view, including while an external MCP client is connected. That client may forward the data to a remote model. | State what is true (`Tier 1 · nothing is sent to targets · your MCP client sees what it asks for`), or show the line only for the local driver. |
| A-078 | O-APPR | apprentice__window__80x24 rows 17, 21, 22 | gfargo signals (3 for one action) | minor | "Start" is offered three times: `[ Start ] … · ^P › Start the Apprentice`, the prompt line `Apprentice is off · ^P › Start the Apprentice`, and the status `Enter start`. | Keep the button and the status key; the prompt line says `off`. |
| A-079 | O-APPR | no capture; `apprentice/app_window.rs:373-374` (`StartTier2 => apprentice_start(Tier::Send)`) | confirmation proportional to impact; APPRENTICE-05 | major | Tier 2, the tier that sends, starts from the palette at once with no question. | Confirm dialog naming scope and cage; Cancel is the default. |
| A-080 | O-APPR | apprentice__window__80x24 last row `Esc hide`; `apprentice/app_window.rs:1291-1315` | gfargo: tell the consequence before; APPRENTICE-03 | minor | Hiding (Esc or a click outside) denies every pending send. This is fail-closed and correct, but the hint says only `Esc hide`, and the lens asks first while the window does not. | While sends are pending: `Esc hide · denies 2`, the same in both places. |
| A-081 | O-APPR | apprentice__window__80x24 row 12 `about  no selection attached` | removal test; APPRENTICE-08 | polish | The `about` row is shown while the Apprentice is off and no prompt exists. | Hide it until a prompt exists. |
| A-082 | O-APPR | apprentice__lens-inbox__80x24 rows 6–7; apprentice__window__80x24 row 17 | hexe §10 `{action.id}` placeholders in long form; APPRENTICE-14 | minor | Body text uses the compact notation: `M-Sh-A opens the window`, `^P › Start the Apprentice`. | Long-form labels in prose (A-008). |
| A-083 | O-APPR | no capture; `apprentice/app_window.rs:2358-2364` (`Err(_) => {}`) | reversibility; silent failure (hexe §12); APPRENTICE-09 | minor | `x` deletes a handoff with no question, no toast and no undo. Other delete errors are swallowed. | Undo toast (`Deleted · u undo`), or a confirm; report errors. |
| A-084 | O-APPR | apprentice__lens-activity__80x24 row 3 | empty-state recipe (headline + next step) | minor | `No tool calls yet` has no teaching line (68 % chrome on that screen). | `Start the Apprentice ({apprentice.start}) and connect an MCP client`. |
| A-085 | O-APPR | no capture; inventory §3.3 legacy collapses | hexe §7 alternates for chords | minor | Without kitty, `ctrl+shift+a` (toggle) arrives as `ctrl+a`, and `shift+enter` in the prompt arrives as `enter`, which sends the prompt. | Refuse a send on `enter` that arrives within N ms of a typed newline sequence, or use the `alt+enter` newline fallback; name it in help. |
| A-086 | O-APPR-T3 | no capture; inventory §3.3 (Tier-3 `shift+a` allow always) | dangerous adjacent keys; confirmation | major | "Allow always", a standing permission, is `Shift` + the approve key. | Open allow-always in a confirm that names the rule; keep it away from `a`. |
| A-087 | O-SCRY | no capture; `scry/actions.rs:63` (`Scry: send both to Comparer`) | vision (label + one hint); one concept one name | minor | Scry (overlay diff, `shift+f12`/`ctrl+f12`) and Comparer (diff tab) are two compare tools. "Scry" doesn't say compare. | Present Scry as "Quick compare" in Comparer's family (title `Scry · quick compare`), or fold it into Comparer. |
| A-088 | M-INS | insertion__reveal__80x24 rows 3–12, 22 | hexe §4 never colour only; §6.1 `insertion` 1.45:1 | minor | The 10 candidate points are marked by background only; the .txt shows none. The legend row repeats the status line (`path.segment path[2]=cart 3/10` twice). | Bracket or underline mark on the hot point; legend or status, not both. |
| A-089 | M-INS | insertion__reveal__80x24 last row `INSERTION  3/10 path.…` | priority under give-way | minor | At 80 the point label, the mode's one fact, is cut while 5 hints are kept. | Label first; hints give way (`Tab · Enter · Esc`). |
| A-090 | M-INS | no capture; inventory §5 pivot #31 PART | vision (pivot lands ready) | major | Map path → "insertion points in Recast" opens Recast without entering insertion mode. The mode exists only on 2 hosts (Recast request, Proxy history request). | The pivot lands in the mode on the first point; add Held and Ritual as hosts. |
| A-091 | M-INS | no capture; inventory §4.2 | mouse parity (hexe §7) | minor | A point can't be marked by mouse; Shift+click and Ctrl-hover reveal (menu-layout §8) are not built. | Shift+click marks; right-click on a point opens its menu with Mark. |
| A-092 | M-MARK | mode__mark-rows__80x24 last row | priority; SHELL-06/QUICK-04 | minor | At 80, `Enter act`, the mode's purpose, is dropped while `M-; menu` stays. | Mode hints rank first: `Space mark · Enter act · Esc leave`. |
| A-093 | M-MARK | mode__mark-rows__80x24 row 12 (`●` of row 11 replaced by `+`) | information loss | minor | The `+` mark is drawn in the user-highlight cell, so a highlighted row loses its `●` while marked. `+` is the only cue, with no tint. | Separate mark column, or a mark tint plus `+`; keep the highlight. |
| A-094 | M-MARK | no capture; inventory §4.2, §2.4 | mouse parity; coverage | minor | No mouse way to mark a row; the mode exists only in Traffic proxy and the Recast bench. | Click in mark mode toggles; extend to Findings, Map URLs, Scanner issues. |
| A-095 | M-RESIZE | mode__resize-panes__120x40 last row | key truth; QUICK-11 | polish | The hint names `←→` only, though a stacked split needs `↑↓`, and `Tab` (next gutter) isn't named. | `←→/↑↓ move · Tab next split · o turn · 0 reset · Esc done`. |
| A-096 | M-RESIZE, O-MODE | mode__resize-panes__80x24 last row | honest unavailable | polish | The refusal arrives as a toast in the hint slot while the left still says `11/20`, so the user can't tell whether the mode is on. | Covered by A-037: a disabled row, never a half-entered mode. |
| A-097 | M-ICPT | no capture; inventory §3.3 legacy collapse `ctrl+shift+t → ctrl+t` | safety; hexe §7 alternates | major | Without kitty, Send to Transmuter (`ctrl+shift+t`) arrives as `ctrl+t` and toggles Intercept, which starts holding all browser traffic. The guard test (`keymap/mod.rs:2164`) misses it. | Never make a consequential key the legacy collapse of another default; add this pair to the guard test; move Send to Transmuter's fallback. |

#### Old findings (2026-11-24) — status

FIXED = verified in code or captures; OPEN = still present (`→` new id if raised again); "code unchanged" = the file has no targeted commit since the audit and UA3–UA6 are not done, so the old evidence stands.

| old id | status | new id / note |
|---|---|---|
| SHELL-01 | OPEN | A-001 |
| SHELL-02 | OPEN | A-010 |
| SHELL-03 | OPEN | A-003 |
| SHELL-04 | OPEN | A-002 (now also at 200 cols) |
| SHELL-05 | OPEN | A-013 (code unchanged) |
| SHELL-06 | OPEN | A-092 |
| SHELL-07 | OPEN | A-013 |
| SHELL-08 | OPEN | A-007 |
| SHELL-09 | OPEN | A-006, A-016 |
| SHELL-10 | OPEN | A-008 |
| SHELL-11 | OPEN | code unchanged (`shell/rail.rs`); folded into A-031 |
| SHELL-12 | OPEN | A-027 |
| SHELL-13 | OPEN | not re-verified (no chip capture); code unchanged |
| SHELL-14 | OPEN | not re-verified (no capture) |
| SHELL-15 | OPEN | A-025 |
| QUICK-01 | OPEN | not raised again: resize chain is `[Resize]` alone (`shell/app_quick.rs:1227`, dated 11-18), but the audit's live repro predates nothing newer → verify live in UA4 |
| QUICK-02 | OPEN | A-046 |
| QUICK-03 | OPEN | `palette.rs:144` keywords have no `help`/`event`; part of A-039/A-015 |
| QUICK-04 | OPEN | A-092 |
| QUICK-05 | OPEN | code unchanged |
| QUICK-06 | OPEN | code unchanged |
| QUICK-07 | OPEN | A-033 |
| QUICK-08 | OPEN | A-030 |
| QUICK-09 | OPEN | A-044, A-045 |
| QUICK-10 | OPEN | A-039 |
| QUICK-11 | OPEN | A-095 |
| QUICK-12 | OPEN | A-041 |
| QUICK-13 | FIXED | help shows the project dir via `display_dir` (`~/…`), `app.rs:1613-1620` |
| QUICK-14 | OPEN | A-048 |
| QUICK-15 | OPEN | A-038 |
| QUICK-16 | OPEN | A-050 |
| MENU-01 | FIXED | UA2 `da52737a`, `4a67096a` |
| MENU-02 | FIXED | UA2 `da52737a`, `cfec022f` |
| MENU-03 | FIXED | UA2 `7f9d2ecf`, `2593b2cd` |
| MENU-04 | FIXED | UA2 `dbc06dd8` (whole menu on screen) |
| MENU-05 | OPEN | code unchanged (`menu.rs`) |
| MENU-06 | OPEN | code unchanged; status line shows no `letter runs` in O-MENU (overlay__row-menu last row) |
| MENU-07 | FIXED (part) | finding menus titled `F-N` (`2593b2cd`); row menu still untitled → A-049 |
| MENU-08 | FIXED | `dbc06dd8` whole menu on screen (no paging cue over title) |
| MENU-09 | FIXED | `dbc06dd8` |
| MENU-10 | OPEN | A-054 |
| MENU-11 | OPEN | not re-verified (no severity rows in the capture) |
| MENU-12 | OPEN | A-052 |
| MENU-13 | OPEN | code unchanged |
| MENU-14 | FIXED | footer `Enter starts at once · scope checked` (insertion__checks-menu__80x24 row 17); impact confirm still missing → A-056 |
| MENU-15 | OPEN | code unchanged |
| MENU-16 | OPEN | overlay__lens-menu vs overlay__row-menu indent differs (A-050) |
| DLG-01 | OPEN | code unchanged (`ui/overlay.rs` no targeted commit) |
| DLG-02 | OPEN | code unchanged |
| DLG-03 | OPEN | code unchanged |
| DLG-04 | OPEN | code unchanged |
| DLG-05 | OPEN | code unchanged |
| DLG-06 | OPEN | code unchanged |
| DLG-07 | OPEN | code unchanged |
| DLG-08 | OPEN | A-058 (body/key-line placement) |
| APPRENTICE-01 | FIXED | UA1 `a549b833`, `32ec17ca` |
| APPRENTICE-02 | OPEN | UA5, code unchanged |
| APPRENTICE-03 | OPEN | A-080 (fail-closed is spec; the warning is missing) |
| APPRENTICE-04 | OPEN | A-046 |
| APPRENTICE-05 | OPEN | A-079; the Off text now explains tiers (part) |
| APPRENTICE-06 | OPEN | rail `Apprentice 0 / ○ off` only ≥150; status line has no Apprentice state below (traffic__populated__80x24) |
| APPRENTICE-07 | FIXED (part) | Off text names Tier 1/2/3 (apprentice__window__80x24 rows 13–19); "leaving it off is fine" still missing |
| APPRENTICE-08 | OPEN | A-081 |
| APPRENTICE-09 | OPEN | A-083 |
| APPRENTICE-10 | OPEN | code unchanged |
| APPRENTICE-11 | OPEN | code unchanged |
| APPRENTICE-12 | OPEN | not re-verified (no inbox-with-rows capture) |
| APPRENTICE-13 | OPEN | code unchanged |
| APPRENTICE-14 | OPEN | A-082 |
| APPRENTICE-15 | OPEN | part of A-085 |
| APPRENTICE-16 | OPEN | code unchanged |
| APPRENTICE-17 | OPEN | code unchanged |
| APPRENTICE-18 | OPEN | not re-verified |
| APPRENTICE-19 | OPEN | not re-verified |
| ONBOARD-01 | OPEN | `Esc: ask again next start` (onboarding__walkthrough-authorized row 22); skip path still unpointed |
| ONBOARD-02 | OPEN | A-065 |
| ONBOARD-03 | OPEN | A-062 |
| ONBOARD-04 | OPEN | code unchanged |
| ONBOARD-05 | OPEN | A-063 |
| TUTORIAL-01 | OPEN | not re-verified (needs a live run); chapters.toml unchanged except `fcae73bc` |
| TUTORIAL-02 | OPEN | A-069 |
| TUTORIAL-03 | OPEN | A-068 |
| TUTORIAL-04 | OPEN | A-033 (Go has no hints) |
| TUTORIAL-05 | OBSOLETE | user decision: under Full, the CA/proxy steps are offered by the last card (decisions.md "Tutorial"); last card has `[ Set up my browser ]` |
| TUTORIAL-06 | OPEN | not re-verified |
| TUTORIAL-07 | OPEN | not re-verified |
| TUTORIAL-08 | OPEN | not re-verified |
| TUTORIAL-09 | OPEN | not re-verified |
| TUTORIAL-10 | OPEN | A-076 |
| TUTORIAL-11 | OPEN | A-075 |
| TUTORIAL-12 | OPEN | code unchanged |
| TUTORIAL-13 | OPEN | A-032 |
| TUTORIAL-14 | OPEN | not re-verified |
| TUTORIAL-15 | OBSOLETE | capture is inside the example; cannot reproduce without a non-example practice state (and the label now reads `Practice │ example project` only inside one) |
| TUTORIAL-16 | OPEN | tutorial__last-card__80x24 row 6 `No leads found yet: they are still there to find.` |
| START-01 | OPEN | A-016 |
| START-02 | OBSOLETE | CLI, outside the TUI (cli__errors skipped); not this lane's surface |
| START-03 | OBSOLETE | CLI `--list-projects` text, outside the TUI |
| START-04 | OPEN | code unchanged (`project_picker.rs`) |
| START-05 | OPEN | A-060 |
| START-06 | OPEN | code unchanged |
| START-07 | OPEN | code unchanged |
| START-08 | OPEN | A-061 |
| START-09 | OBSOLETE | picker footer now `no project · history in memory`; Recent rows not capturable without projects; re-check in UA6 |
| (total) | — | 104: FIXED 11 (MENU-01/02/03/04/08/09/14, QUICK-13, APPRENTICE-01; MENU-07 and APPRENTICE-07 only partly), OBSOLETE 5, OPEN 88 |

### AU2 — Traffic, exchange, sockets, Logger, Held, editor, render, evidence, Dashboard

#### Findings
| id | view ID | capture | principle broken | sev | finding | fix direction |
|---|---|---|---|---|---|---|
| A-150 | V-TRAFFIC | traffic__populated__80x24, held__empty__80x24 | hexe §10 meaningful labels; same word, same meaning | major | The constant-Host fold crumb `proxy · 127.0.0.1:9000` sits where a listener would sit. Held's context line `proxy 127.0.0.1:8080` *is* the listener. The empty state says `Point your browser at 127.0.0.1:8080`. The user reads two proxy addresses. | Label the crumb by its column (`host 127.0.0.1:9000`). Show the listener in one fixed place (rail or status). |
| A-151 | V-TRAFFIC | traffic__many-rows__80x24 (+120x40) | visual-patterns: wrong info; position cue | major | All 21 minimap cells are `▀` fg=bg=`#f47067` (danger). At 50 000 rows every bucket holds a 5xx, and `slice_colour` ranks ServerError above the viewport (`tools/proxy/lens_list.rs:784`). The viewport disappears and the list looks "all errors". | Draw the viewport independently (thumb or bg). Draw error marks as a density, never over the thumb. |
| A-152 | V-TRAFFIC | traffic__proxy-stopped__80x24, __120x40 | hexe §10 unavailable is honest; Doherty | major | A stopped proxy shows only `Proxy stopped` in status-left: no reason, no restart route. The context line and list are unchanged. `app.rs:314` has `· palette: Restart proxy`, but it is not on screen. | Add a context-line chip `proxy stopped · why` with a Restart button and key. Make the empty states read the run state. |
| A-153 | V-TRAFFIC | traffic__filter-applied__80x24 | interaction-patterns: clamp selection after filter | minor | After a filter the status reads `0/9`, no row has `▸`, and the footer still offers `Enter open` (old TRAFFIC-06). | Select the nearest surviving row. Never show `0/N` with N > 0. |
| A-154 | V-TRAFFIC | traffic__failed-row__80x24 | visual-patterns: status paired with text | major | A failed row is `ERR` with blank Size/Type. At 80 the reason is nowhere. At 120 it is only on row 38 of the response pane (TRAFFIC-04). | Put a short cause in the empty cells (`ERR refused`, `ERR reset`). The peek wraps the full reason. |
| A-155 | V-EXCH | traffic__failed-row__120x40 | hexe §10 errors = what happened · next step | minor | `Request failed: upstream connect failed: Connection refused` is a raw chain at the pane bottom, far from the rule, with no next step (TRAFFIC-12). | Bold danger headline at the top of the pane, plain cause, muted detail, then `Only the request was recorded · {recast.send_to} Recast`. |
| A-156 | V-TRAFFIC, V-EXCH | traffic__populated__80x24, traffic__exchange-open__80x24, traffic__populated__200x60 | vision (pivots first); discoverability layer 1 | major | The 80x24 list footer is `Enter open · v peek · ^P palette · Space menu` and the exchange footer is `^R recast · Esc back · ^P palette · M-; menu`. `. pivot` appears only at 200 columns, and `Tab` (to the response) is never shown (TRAFFIC-14). | Rank the row's next steps (`. pivot`, `^R recast`) above the global hints. Add `Tab response` to the exchange footer. |
| A-157 | V-TRAFFIC, V-WS, V-HELD, V-DASH | traffic__empty__120x40, traffic__sockets-empty__80x24, held__empty__80x24, dashboard__stub__80x24 | consistency (Jakob); hexe §10 hints | minor | Key spellings are mixed. Body copy uses `Ctrl+T`, `Alt+Shift+H`, `Shift+F10`, `Alt+I`, `Ctrl+P`. Status lines use `^T`, `M-I`, `M-;`, `^P`. The same Ritual key reads `Alt+I Ritual` in the pane and `M-I ritual` in the footer of one screen. | One key formatter for all copy. Pick one notation. |
| A-158 | V-TRAFFIC, V-EXCH, V-WS | traffic__empty__80x24, __120x40, traffic__sockets-empty__80x24 | hexe §10 empty states | minor | Classic names and lines that cannot apply: status-left `HTTP history` / `WebSockets history`; `Select one in HTTP history`; `Select a row · . pivots…` with no rows; `Ctrl+R Recast · Alt+I Ritual` with nothing selected; `Alt+Shift+H HTTP history` (TRAFFIC-13). | Use lens names. Show the pivot/send lines only when rows exist. |
| A-159 | V-TRAFFIC, V-LOG, V-WS | traffic__populated__80x24, traffic__many-rows__80x24, traffic__filter-nomatch__80x24, traffic__sockets__80x24 vs __120x40 | hexe §10 stable units | minor | Counts come in five forms: `20`, `50000 flows`, `9 of 20 flows`, `12` / `12 messages`, `No matching items · 20 items hidden` (TRAFFIC-13, LOGGER-08). | Always `N flows` / `N of M flows` (`messages` for sockets), at every width. |
| A-160 | V-TRAFFIC | traffic__populated__80x24, traffic__long-url__120x40, traffic__sockets__80x24 | hexe §10 numbers carry units | polish | The Size column is bare (`2844`). Rules read `245 B`, `1.1 KiB`. Sockets reads `21 B` (TRAFFIC-18). | One size formatter, or a header that says `Bytes`. |
| A-161 | V-TRAFFIC, V-EXCH | traffic__populated__80x24 (#11 Size 193), traffic__exchange-open__80x24 (`Response · 156 B`), traffic__classic__80x24 (`Length 193`, `0/156 B`) | wrong info | minor | One exchange gives two sizes: list and peek say 193, the response rule says 156 B. This may be a fixture artefact. If not, the column means wire length and nothing says so. | Verify. If the meanings differ, name them (`wire 193 B · shown 156 B`). |
| A-162 | V-TRAFFIC | traffic__populated__80x24 | clutter: removal test (two signals for one number) | polish | The 4-cell size bar repeats the Size number on 100 % of rows. At 80 it costs 5 cells that Path needs (A-163). | Drop the bar first when Path is cut. Or make it an opt-in column. |
| A-163 | V-TRAFFIC | traffic__long-url__80x24 | visual-patterns truncation (middle for paths) | minor | `/search?q=AAAA…` is cut at the end, so the hostile tail (`&redirect=https%3A%2F%2Fevil.example…`) is never visible in the list. | Truncate in the middle and keep the last parameter. The hover/peek shows it in full. |
| A-164 | V-EXCH, V-EDITOR | traffic__long-url__120x40 | hexe §9 position cue | minor | One wrapped request line fills 16 of 17 request rows. Headers are below the fold and nothing says so (EDITOR-10). | Put `↓ N more` on the rule while content is below. |
| A-165 | V-EXCH, V-EDITOR | traffic__non-utf8__80x24, __120x40 | breakpoint ladder; wrong info | major | The hex row is fixed at 16 bytes (`editor/layout.rs:24`). In a 39-col pane: `00 01 02 ff fe fd 1b 5b  ›`. In a 58-col pane the response ends `3c 61 8›`, a byte cut in half. The ASCII column is never visible (EDITOR-02, TRAFFIC-17). | Choose bytes per row from the pane width (8 or 4) so offset, hex and ASCII always fit. |
| A-166 | V-EXCH, V-HELD | traffic__non-utf8__80x24, held__parked-response__120x40 | glyph `!` must pair with text | minor | `Response !` has no explanation. At 80 the focused pane's caveat (`Binary body · hex view`, shown at 120) is dropped entirely. At 120 Held cuts it to `Content-Type says Text, body looks like…` (TRAFFIC-19, EDITOR-08). | The caveat gives way after `Ln:Col`, not before. Lead with the fact. Hover or focus on `!` shows it. |
| A-167 | V-EXCH | traffic__exchange-open__80x24 vs traffic__classic__80x24 | state needs a label | minor | The lens status shows `1:1` for a read-only Traffic message. Classic says `read-only · JSON`. The lens never says read-only, and the user finds out from a `Read-only message` toast (EDITOR-11). | `read-only` is the last status part to give way. |
| A-168 | V-EXCH | traffic__exchange-open__80x24 | breakpoint ladder (80–119 drill-in) | minor | At 80 there are two 39-cell panes. `User-Agent` wraps, and the JSON body wraps mid-token `"WE│LCOME10"` (TRAFFIC-17, owner). | Under 100 cols show one message full width, with `Tab` switching and a one-line header for the other. |
| A-169 | V-EDITOR | no capture; `editor/` has no find action (inventory A2 §8) | task completion | major | No way to search inside a request or response (EDITOR-01). The keymap comment `alt+f in editors` collides with `findings.create_from`. | A find bar on the focused message pane with match overlay and `k of n`. Default chord goes to the provisional table. |
| A-170 | V-EXCH | traffic__exchange-open__80x24 | discoverability; mouse/keyboard parity | minor | `brief raw hex` / `raw hex render` respond to clicks and the palette only. No chord, no footer hint, no row menu `Peek` (TRAFFIC-15). | `View ▸` rows with ✓ in the pane menu. Chords go to the provisional table. |
| A-171 | V-LOG | traffic__all-logger__120x40 | content priority (Path is load-bearing) | major | Path gets 7 cells (`/api/us…`, `/search…`) while Tool (6) and Host (16) stay. `PATH_MIN` applies only while optional columns remain (`lens_list.rs:13-17`). | Path outranks Host and Tool. Fold or abbreviate Host first. |
| A-172 | V-LOG | traffic__all-logger__120x40 | consistency | minor | The Logger response rule has no view switch (`─ Response · 65 B · 32 ms ───`). The request rule has `brief raw hex`, and Traffic › proxy has `raw hex render`. EDITOR-03 was fixed for proxy only. | Use the same switch on every exchange (UA6 already lists it). |
| A-173 | V-LOG | traffic__all-logger__80x24 vs __120x40 | wider never shows less | minor | Chip `ffuf` is shown at 80 and gone at 120. There is no `apprentice` chip, though Apprentice sends land here (`logger/actions.rs:14-28`) (LOGGER-03). | Source chips outrank crumbs. Add `apprentice`. |
| A-174 | V-LOG | traffic__all-logger__120x40 vs traffic__populated__120x40 | consistency | polish | The exchange header reads `11-14 22:13 UTC` in the Logger and `13:41:17 UTC` in Traffic. The Tool column says `Ritual`, the crumb says `ritual`. | One time format and one case for tool names. |
| A-175 | V-LOG | traffic__all-logger__80x24 | wrong info (verify) | minor | The minimap is all `#8f96a3` although rows 3, 7, 11… are 500. The Logger facets carry no status marks, or the fixture lacks them. | Verify, then feed the Logger facets the same marks as proxy. |
| A-176 | V-LOG | no capture; `tools/logger/render.rs:574` | hexe §7 keyboard first | minor | The cleared state teaches `Right-click › Show cleared and paused requests`, with no key or palette route (LOGGER-01). | Name the menu key from the keymap and offer it in the footer. |
| A-177 | V-WS | traffic__sockets__120x40, __200x60 | breakpoint ladder; layout consistency | major | There is no message pane beside the list at 120 or 200 (25/40 rows blank). The payload is never visible without `v`, and `Enter open` opens nothing visible (TRAFFIC-07). | Use the same list│exchange column rule as proxy from 100 cols. |
| A-178 | V-WS | traffic__sockets__80x24 | glyph vocabulary; label every symbol | minor | Flags are bare letters `Z E D !` with no legend or header hint. `!` already means "caveat" elsewhere. | Words or a legend line (`Z compressed · E edited · D dropped`). Pick a non-`!` glyph. |
| A-179 | V-WS | traffic__sockets__80x24 | clutter: always-on texture; fold rule | polish | The same `wss://chat.example.com/socke…` sits on 12 of 12 rows. Traffic folds such columns, sockets does not. `#1` and `#3` use the same `#` prefix for two id kinds. | Fold a constant URL to a crumb. Write Conn as `c3`, or put it under a header. |
| A-180 | V-HELD | no capture; `tools/proxy/intercept.rs:157` | hexe §10 honest unavailable | major | With the listener stopped, Held still says `Waiting for requests to {proxy.listener}` (HELD-01). | `Proxy is not running · why · restart`. The context line shows `proxy stopped`. |
| A-181 | V-HELD | held__empty__80x24 | clutter: signals ≤ 1 colour + 1 non-colour | minor | "Intercept on" appears 3 times (toolbar `[ Intercept is on ]`, headline, status). "Empty queue" appears 3 times (`0 pending`, `Nothing pending`, `─ Pending ─`). Chrome is 60 %, with 15/24 rows blank. | Keep one state signal (status) and one queue signal. Hide the empty Pending block. |
| A-182 | V-HELD | held__empty__80x24 (.ansi) | disabled ≠ colour only; buttons are verbs | minor | `[ Forward ]` and `[ Drop ]` are dimmed (`#636a76`), but `[ Forward all ]` stays in text colour with 0 pending. The switch is labelled with a state (`[ Intercept is on ]`) (HELD-11). | Don't draw the action buttons while the queue is empty. Make the switch read as a switch (`Intercept ● on`). |
| A-183 | V-HELD | held__parked-response__80x24 | footer = available actions | minor | With a message held, the 80-col footer is `^F forward · ^P palette · M-; menu`. Drop is not offered (HELD-05). | `^F forward · ^D drop` always first. |
| A-184 | V-HELD | held__parked-response__80x24 | Doherty: show time waited | minor | The Pending row shows `22:13:21` only. Nothing shows the wait or the client time-out (HELD-10). | An age column (`12 s`) that turns warn near the time-out. |
| A-185 | V-HELD | held__parked-response__120x40, __200x60 | breakpoint ladder | minor | The layout is the same at every width: 28/40 rows blank and the queue stacked under the message. Traffic uses list│exchange. | From 100 cols: Pending list │ message, the same grammar as Traffic. |
| A-186 | V-HELD | no capture; `tools/proxy/intercept.rs` | confirmation for destructive bulk | major | `Ctrl+T` off forwards the whole queue with no message. Only "with edits" gets a toast (HELD-03). | `Intercept off · N held requests forwarded`. The on-state text names the effect. |
| A-187 | V-HELD | no capture; `tools/proxy/mod.rs:2521` | vision: pivot from any request | minor | A held request cannot reveal insertion points or quick-scan. Only History can. | Make Held's editor an insertion host. |
| A-188 | V-DASH | dashboard__stub__80x24 (+120, 200) | removal test; hexe §10 | minor | It is a static stub. `No tasks yet` duplicates Jobs. The `Event log` holds a welcome text and never logs. Chrome is 47 %. It is the only non-onboarding place that shows the CA file path. | Retire it, or rebuild it as the Jobs/Signals summary. Move the CA path to Settings or the proxy card. |
| A-189 | V-RENDER | no capture; `render_view/draw.rs` unchanged since audit | wrong info | major | A `text/*` body with one control byte renders as a hex dump cut at the pane edge with no `›` (RENDER-01). | Escaped text like raw. A hex dump that fits the pane or ends in `›`. |
| A-190 | V-RENDER | no capture | hexe §10 errors | minor | A failed render prints a Rust debug value cut at `critical…` (RENDER-03). | One plain sentence plus `{render.cycle}` / `{render.toggle}`. The detail goes to the log. |
| A-191 | V-RENDER | no capture; `render_view/mod.rs:306` | discoverability; position cue | minor | Scroll keys are hard-coded and missing from help. There is no `↑ N above / ↓ N more` (RENDER-02). | Keymap context plus rule cues. |
| A-192 | V-RENDER | no capture | truncation; escape model | polish | The header is clipped without a mark and names its category `Other` (RENDER-04). Wrapping splits an escape like `\x1b` (RENDER-05). | Give way in whole parts and say `Text`. An escape wraps as one unit. |
| A-193 | V-EVIDENCE | no capture; `tools/evidence.rs:1-8`, inventory A2 §1.5/§11 | one way per task; vision | minor | There are two evidence models. Scanner opens an inline one-side `EvidenceView`. Findings, Canary and Comparer jump to Traffic › all with marks. The module doc claims canary hits but only Scanner uses it. | One evidence surface: the exchange with marks, reused inline. |
| A-194 | V-EVIDENCE | no capture; `tools/evidence.rs:28` | honest caps | polish | The view is capped at 256 KiB. A mark past the cap is named (UA2), but the cut itself is not shown on the rule. | `showing first 256 KiB of N` on the rule, as the exchange does. |
| A-195 | V-TRAFFIC | traffic__populated__80x24, __120x40 (.ansi), traffic__classic__80x24 | colour not the only signal; marker loss | minor | Highlight `●` is hue only: yellow `#e8b339` on #11, red `#f47067` on #12. On a highlighted and commented row the lens marker (2 cells) drops the comment `*` (`lens_list.rs:10`). Classic shows `▸●*` (TRAFFIC-11, -20). | A third marker cell, or the comment shown on the peek rule. The colour named in the peek. |
| A-196 | V-TRAFFIC | traffic__populated__200x60 | wider never shows less | minor | The list is fixed at 62 cells at 200. Type and Time are dropped, and `from=2026…` is cut beside an exchange of about 120 cells (TRAFFIC-09, owner). | The list grows past 150 cols (for example 40 %). |
| A-197 | V-TRAFFIC | traffic__populated__120x40 (status chips gone); `tools/proxy/render.rs:178-181` | state must stay visible | major | The 4 status chips are one group that gives way whole, even when one is on. At 120 an active `4xx` filter is invisible (TRAFFIC-02). | An active chip is `.lasting()`. `clear` stays with it. |
| A-198 | V-TRAFFIC | traffic__filter-nomatch__80x24; `tools/proxy/filter.rs`, only `logger/mod.rs:298` sets `structured` | one grammar per slot | major | `status:404` in Traffic › proxy gives a silent `No matching items`. The same text works in `all` (TRAFFIC-03). | Read terms in proxy too, or name the mismatch in the no-match state. |
| A-199 | V-TRAFFIC | no capture; history table writes on completion | async visibility | major | A request in flight has no row. A hung one appears only after the client gives up (TRAFFIC-01, owner). | Pending rows (`…`, running time), or an `N in flight` badge. |
| A-200 | V-TRAFFIC | traffic__filter-nomatch__80x24 vs traffic__populated__80x24 | stable panel roles | major | Columns change with the data. No-match shows `Method Host Path Status Size`; populated shows `Method Path Status Size Type Time` with Host folded (TRAFFIC-05, owner). | Fold identity columns only (Host, Method, Tool). Never fold Status, Size or Type. Never let crumbs displace the filter. |
| A-201 | V-TRAFFIC | traffic__populated__80x24 | vision: pivot-rich rows visible | minor | Nothing on a row shows that it is linked to a finding, canary hit or scan. The pivot menu `.` is the only way to find out. | A narrow `links` cue from graph facets (for example `F2`), clickable into the pivot menu. |
| A-202 | V-EXCH | traffic__peek-brief__80x24 | wrong-emphasis default | polish | Brief folds `Host` into `+4 Host · User-Agent · Accept · Content-Length`, though Host is a key fact for a tester. The peek offers `brief raw` but no `hex`. `peek-open` and `peek-brief` are identical captures, because brief is the default. | Keep Host unfolded by default. Name the default in the switch. |
| A-203 | V-LOG, V-TRAFFIC | no capture; inventory A2 §1.5 | keep the user's place | minor | Every Show in Traffic pivot lands in Traffic › all (Logger), even for proxy rows. It switches the view and drops the proxy filter. | Land in the view the row belongs to (proxy row → proxy). |
| A-204 | V-EDITOR | no capture; `editor/` unchanged | silent truncation | minor | A 3 MiB body: `Select all` and copy take only the first 256 KiB, and nothing says so (EDITOR-07). | `… N MiB more not shown` as the last row. The copy toast names the cut. |

#### Old-finding status

| old id | status | evidence | new id |
|---|---|---|---|
| TRAFFIC-01 in-flight | OPEN (owner) | no pending source | A-199 |
| TRAFFIC-02 status chip | OPEN | render.rs:178-181 | A-197 |
| TRAFFIC-03 status: in proxy | OPEN | filter.rs structured only in Logger | A-198 |
| TRAFFIC-04 ERR only | OPEN | traffic__failed-row__80x24 | A-154 |
| TRAFFIC-05 fold | OPEN (owner) | filter-nomatch vs populated | A-200 |
| TRAFFIC-06 no selection | OPEN | traffic__filter-applied__80x24 `0/9` | A-153 |
| TRAFFIC-07 sockets | OPEN | traffic__sockets__120x40 | A-177 |
| TRAFFIC-08 help nav keys | OPEN (not re-captured) | no help capture in lane | — |
| TRAFFIC-09 wide list | OPEN (owner) | populated__200x60 | A-196 |
| TRAFFIC-10 header menu "Pivot ·" | unverified | UA2 MENU-01..04 retitled menus; no header-menu capture | — |
| TRAFFIC-11 comment mark | PARTLY | comment on peek/exchange rule; lens marker still drops `*` | A-195 |
| TRAFFIC-12 error text | OPEN | failed-row__120x40 | A-155 |
| TRAFFIC-13 empty-state names | OPEN | traffic__empty__*, sockets-empty | A-158, A-159 |
| TRAFFIC-14 80x24 footer | OPEN | populated__80x24, exchange-open__80x24 | A-156 |
| TRAFFIC-15 peek/view keys | OPEN | — | A-170 |
| TRAFFIC-16 marked-row actions | OPEN (not re-captured; mode__mark-rows belongs to another lane) | — | — |
| TRAFFIC-17 80x24 two panes | OPEN (owner) | exchange-open__80x24 | A-168, A-165 |
| TRAFFIC-18 sizes 3 ways | OPEN | populated / long-url / sockets | A-160 |
| TRAFFIC-19 `Response !` | OPEN at 80 (120 shows caveat) | non-utf8__80x24 | A-166 |
| TRAFFIC-20 highlight hue only | OPEN (owner) | .ansi `●` colours | A-195 |
| TRAFFIC-21 classic 80x24 | OPEN (owner: leave) | traffic__classic__80x24, 8 rows | — |
| HELD-01 stopped "waiting" | OPEN | intercept.rs:157 | A-180 |
| HELD-02 tour key typed | OPEN (owner) | — | — |
| HELD-03 Ctrl+T silent release | OPEN | — | A-186 |
| HELD-04 Enter blank line | OPEN (owner) | — | — |
| HELD-05 footer Forward only | OPEN | held__parked-response__80x24 | A-183 |
| HELD-06 help "Here" | OPEN (not re-captured) | — | — |
| HELD-07 Pending `/`, `Del` | OPEN (not re-captured) | — | — |
| HELD-08 responses/WS no key | OPEN | toolbar still has no WS state | — |
| HELD-09 Held menu 80x24 | OPEN (not re-captured; UA2 `dbc06dd8` "whole menu on screen" may fix) | — | — |
| HELD-10 no age | OPEN | parked-response__80x24 | A-184 |
| HELD-11 toolbar | OPEN | held__empty__80x24 .ansi | A-182 |
| LOGGER-01 right-click | OPEN | logger/render.rs:574 | A-176 |
| LOGGER-02 clear dialog | OPEN (not re-captured) | — | — |
| LOGGER-03 source chips | OPEN | all-logger 80 vs 120 | A-173 |
| LOGGER-04 bad term silent | OPEN (not re-captured) | — | — |
| LOGGER-05 pause hint | OPEN | all-logger__120x40 footer has no `p pause` | — |
| LOGGER-06 empty panes | OPEN | traffic__empty__120x40 `Select one in HTTP history` | A-158 |
| LOGGER-07 follow under selection | OPEN (owner) | — | — |
| LOGGER-08 count forms | OPEN | — | A-159 |
| EDITOR-01 find | OPEN | no action in editor/ | A-169 |
| EDITOR-02 hex half | OPEN | layout.rs:24 HEX_ROW 16 | A-165 |
| EDITOR-03 view acts on request / no response hex | **FIXED** for Traffic › proxy (`f98f959a`, `ecea59c2`); OPEN for Logger/Recast | all-logger__120x40 | A-172 |
| EDITOR-04 read-only keys toast | OPEN (owner) | editor/mod.rs:215 | — |
| EDITOR-05 editor menu | OPEN (not re-captured) | — | — |
| EDITOR-06 message menu "Pivot ·" | unverified (UA2 retitled pivot menus) | — | — |
| EDITOR-07 256 KiB copy | OPEN | — | A-204 |
| EDITOR-08 caveat cut | OPEN | held parked 120x40, non-utf8 80x24 | A-166 |
| EDITOR-09 brief no select | OPEN (not re-captured) | — | — |
| EDITOR-10 long line no cue | OPEN | long-url__120x40 | A-164 |
| EDITOR-11 read-only only at 200 | OPEN | exchange-open__80x24 | A-167 |
| RENDER-01..05 | OPEN (render_view untouched since audit) | — | A-189, A-190, A-191, A-192 |

### AU3 — Recast, groups, Cast Settings, Ritual, Transmuter, Comparer, Quick Cast

#### Findings
| id | view ID | capture | principle / anti-pattern broken | severity | finding (what, concrete) | fix direction |
|---|---|---|---|---|---|---|
| A-250 | V-RECAST | `recast__request__80x24` row 1, `recast__response__120x40` row 1 | interaction-patterns › Confirmation (friction matches consequence); HEXE rule "respects scope and confirms before firing"; CLAUDE.md Q3 "single [ Cast ] has no scope check (owed)" | major | The context line shows `to http://127.0.0.1:9000` with no in-scope or out-of-scope mark. `Ctrl+Space`/`[ Cast ]` sends with no scope check at all (`tools/recast.rs:674 send`, `:2865`). Cast group, Ritual and Quick Cast all do check. | Put a scope chip after the target (`✓ in scope` / `! out of scope` in `warn` plus the word). An out-of-scope single Cast asks through the shared outbound confirm (A-251). |
| A-251 | V-RECAST, V-GROUP, V-RITUAL, O-QCAST | no capture; `tools/ritual/mod.rs:729`, `:772`; `tools/recast/group.rs:1218`; `tools/recast.rs:674` | HEXE §7 one interaction per job; Jakob's law (internal consistency); interaction-patterns › Confirmation | major | Four outbound gates behave differently: <br>• Ritual out-of-scope: grace period, no accelerators, `Tab, Enter starts it · Esc sends nothing`. <br>• Quick Cast out-of-scope: Ritual's dialog with a different title. <br>• Cast group: `Dialog::destructive` with `casts it` / `sends nothing`. <br>• Single Cast: nothing. <br>In scope, none states the volume (Ritual can fire thousands of requests on `F4`). | One outbound-confirm component (target, scope verdict, request count, mode, the same keys and grace) used by all four, plus a volume threshold (config key) above which an in-scope run also asks. |
| A-252 | V-RITUAL | `ritual__payloads__80x24`, `ritual__options__80x24`, `ritual__results__80x24` (no target row); `ritual__positions__80x24` row 3 (`Target http://127.0.0.1:9000  ^L edit`) | RITUAL-03 re-raised; Visibility of system status; safety | major | `▶ Start F4` is on all four views, but the target appears only on Positions. While the attack runs (Results view) nothing on screen says which host is being hit. | Put `to <host>` plus a scope chip in Ritual's context line on every view, as Recast does (A-279). |
| A-253 | V-RITUAL | no capture at 60 cols; `tools/ritual/render.rs:630-634` | tui-design breakpoint ladder (degrade, never lose controls); Recast's own rule "`[ Cast ]` never drops" | major | When `⏸ Pause M-P  ■ Cancel M-K` is wider than the strip's free room (about <65 cols with four view tabs), the function returns early: **no Pause, no Cancel and no state** for a running attack. The keys still work, but nothing shows them. | `■ Cancel` never drops (as `[ Cast ]`). Shorten to glyphs (`⏸ ■`) before dropping. The state keeps at least `n/N`. |
| A-254 | O-QCAST | `insertion__checks-menu__80x24` (title `path.segment · no checks match`, footer `Enter starts at once · scope checked`, rows `· 256 requests`, `· 1,000 requests`) | Doherty/Peak-End: the fire moment needs the target; interaction-patterns › Confirmation; HEXE §10 copy | major | One `Enter` fires up to 1,000 requests, but the menu never names the host. The `started` toast doesn't either (`Quick Cast: <name> · started · N requests`, `tools/ritual/mod.rs:1194`). The form does: `New Cast → host` (`tools/quick_cast_form.rs:481`). The run lands in a background Ritual tab, and the toast names no key to reach it. | Footer: `Enter fires at <host> · in scope`. Toast: `Quick Cast <name> · N requests → <host> · {ritual.switch_to} shows it`. Out of scope goes through A-251. |
| A-255 | O-QCAST | `insertion__checks-menu__80x24` rows 5, 17 | label comprehension (vision: tab/menu named plus one hint line); HEXE §10 | minor | The menu never says "Quick Cast". Its title is the taxonomy (`path.segment · no checks match`). The last row is cut as `No checks ma…` and repeats the title, with the reason `no check's contexts match this point`. A user cannot link the row `Quick Cast…` in the editor menu to this overlay. | Title: `Quick Cast · path.segment`. Drop the duplicate row, or turn it into a muted header with no cut. |
| A-256 | V-RECAST | `recast__attempts__80x24.ansi` row 1 (`1;4` on `2 404` only) | RECAST-06 re-raised; visual-patterns › signals (one colour plus one non-colour cue) | minor | The attempt being shown is marked only by bold+underline on its number. The response rule (`Response · 45 B`) does not say which attempt it is. | Selection background on `2 404`, and `Response · attempt 2/2 · …` on the rule. |
| A-257 | V-RECAST | `recast__request__80x24` rows 6-7, 12-13 (`User-Agent: … (X11; Linux` / `x86_64)`, `"coupon":"WE` / `LCOME10"}`) | RECAST-03 re-raised; breakpoint ladder; lens shell stacks <100 | major | At 80 columns request and response stay side by side at 38 cells each. Every long header and JSON line wraps. `STACK_BELOW = 80` (`tools/mod.rs:79`). | Owner decision (unchanged): stack below 100, matching the lens one-column threshold; a saved `[layout.recast]` wins. |
| A-258 | V-RECAST | `recast__attempts__80x24` row 1 (`1 POST /api/login  › to …`), vs `recast__attempts__120x40` row 1 (both tabs) | RECAST-08 re-raised; visual-patterns › truncation must be visible | minor | At 80 columns the second tab is hidden behind a bare `›` with no count. | `2 ›` / `‹ 3`, the same as the attempts strip's `‹ 2 more`. |
| A-259 | V-RECAST | `recast__attempts__120x40` last row (`M-Sh-. history`), `recast__attempts__80x24` last row (`^Space cast · ^P palette · M-; menu`), `recast__target-edit__80x24` last row (`Esc cancel · …`) | RECAST-09 re-raised; interaction-patterns › Layer 1 footer hints | minor | <br>• The history hint names only the forward key, which on the newest attempt only says `This is the newest request`. <br>• At 80 columns, with 2 attempts and 2 tabs, there is no history hint and no tab hint. <br>• The target field's footer has no `Enter set`. | Pair hint `M-← M-→ attempts`, shown only when there is more than one attempt. The target field's footer leads with `Enter set · Esc cancel`. |
| A-260 | V-RECAST | `recast__target-edit__80x24.ansi` row 1 (underline + `48;2;51;65;90` only) | RECAST-10 re-raised; HEXE §9 (the screen answers the hand); durable errors | minor | The open target field differs from the idle one only by underline and background (no caret glyph or label in the `.txt`). Errors (`! Not a host and port`) are toasts only and are gone after 6 s. | A `Target` label and caret while editing. The reason stays beside the field in `danger` until the text changes. |
| A-261 | V-RECAST | `recast__request__120x40` row 2 (70 blank cells between `[ Cast ]` and `[ Group… ]`) | Fitts, Law of Proximity | minor | The primary action is on the far left; secondary buttons are pushed to the far right. The target is on a different row (the context line) from the button that fires at it. | Put target and scope next to `[ Cast ]` on the bar (`[ Cast ] → shop.test:443 ✓ in scope`), with secondaries after it. |
| A-262 | V-RECAST | `recast__empty__80x24.ansi` row 2 (`[ Cast ]` fg `99,106,118` = muted); no capture of a tab with no target; `tools/recast/bar.rs:147-149` | RECAST-12 narrowed; HEXE §12 (a control that cannot act looks disabled) | minor | With no tab, Cast and Group are now muted. A tab whose target is unset still draws `[ Cast ]` as available; pressing it only toasts `Set the target first`. | `Look::Disabled` whenever `tab.target()` is unset; the click still explains why. |
| A-263 | V-RECAST | `recast__menu__80x24` (27 rows, `▾ 7 more`, covers rows 1-2) | Hick's law; RECAST-20 re-raised; safety (target hidden at the moment of firing) | minor | The request menu has no title and 27 rows; 7 are hidden at 80 columns. It includes `Send to Recast` inside Recast. At 80 columns it covers the context line and the bar, so the target is hidden while the pre-selected row `▸ Cast request` fires on `Enter`. | Title the menu `Request · → host`. Relabel or drop `Send to Recast` in Recast. Fold the editor rows (Cut/Copy/…) into a submenu. Anchor the menu below the context line. |
| A-264 | V-RECAST | `recast__empty__80x24` rows 11-13 | RECAST-18 re-raised; HEXE §10 (empty state names its key) | polish | `Ctrl+R on any message sends it here / Or paste a request or curl command`: no paste key or action is named, and "sends" collides with "Cast" (rule 9: nothing auto-sends). | `{recast.send_to} on any message opens it here` / `{recast.paste_as_tab} pastes a request or curl command`. |
| A-265 | V-RECAST | no capture (manifest `recast failed-send skipped`); `tools/recast.rs:814` | RECAST-01 re-raised; tui-design state & async (a cancelled write may have reached the server) | major | A cancelled cast leaves only a 4 s toast (`Cancelled · GET /…`). The attempt disappears from the strip and the pane falls back to `No response yet`. | A `■` attempt, and `Cancelled after N s · it may have reached the server` in the response pane. Add a harness state for failed/cancelled. |
| A-266 | V-RECAST | no capture; `tools/recast/render.rs:1864` (`Sending…`) | RECAST-05 re-raised; HEXE §6 (label every wait) | major | A pending cast shows no elapsed time, so a slow target and a hung one look the same. | `↻ Sending · 6 s · {nav.cancel} cancels`, ticking. |
| A-267 | V-RECAST | no capture; `tools/recast.rs:325` | RECAST-02 re-raised; destructive action without notice | major | Typing into an older attempt silently replaces the unsent draft. Undo does not bring it back. | Owner option (b) from the old audit: keep the replaced draft on the undo stack, toast it, and show `draft (from 1/3)`. |
| A-268 | V-RECAST, V-CASTSET, O-QCAST | no capture; `tools/recast/render.rs:1975`, `tools/cast_settings/mod.rs:965,1164`, `tools/cast_settings/render.rs:93`, `tools/quick_cast.rs:554` | HEXE §12 (hard-coded key names in copy) | minor | Literal keys in copy: `Ctrl+Shift+V, Shift+Insert`, `Ctrl+N opens an item`, `drag the splitter or Shift+F11`, `off · Alt+Shift+A opens it`. All are wrong after a rebind. | `{action.id}` placeholders resolved from the live keymap. |
| A-269 | V-GROUP | no capture of a member tab (the harness group state shows only the dialog); `tools/recast/bar.rs:164-170`, `group.rs:1218` | GROUP-01 re-raised; safety | major | `[ Cast group ]` carries no member count (except `at once`) and no targets. In-scope members fire with no preview. Mixed hosts are mentioned only by a toast (`Items use different hosts`). | Bar preview `Cast group · 3 → 2 hosts · sequence`, plus the A-251 sheet for multiple hosts or `at once`. |
| A-270 | V-GROUP | `recast__group-dialog__80x24` last row (`Recast › Group │ … Ln 1, Col 1 · 0/245 B   JSON · ascii · CRLF`) | GROUP-03 + GROUP-10 re-raised; interaction-patterns › Layer 1; modal dialog recipe | major | The group dialog shows no key line anywhere. The status line still shows the editor behind it (`Ln 1, Col 1`). `Enter` on `Mode … ▾` commits the dialog (old evidence; code unchanged). | Dialog key line above the buttons (`Tab next · ←/→ change · Enter add · Esc cancel`). The status line shows the dialog's hints. |
| A-271 | V-GROUP | `recast__group-dialog__80x24` rows 7, 11 | HEXE §10 copy; GROUP-09 re-raised | minor | <br>• `▸ Add POST /api/v1/cart to   New group… ▾`: the sentence is split across label and value, with a double space. <br>• `Nothing is sent.` sits inline with the buttons. <br>• Nothing says what a group is for. | Field `Group  [New group… ▾]`, a one-line purpose (`Cast several items in order, sharing cookies and captures`), and the assurance line above the buttons. |
| A-272 | V-GROUP | no capture (chip not in any harness state); `tools/recast/bar.rs:110-130` ranks (chip mode = 10, drops first) | GROUP-04 re-raised; priority+ give-way | minor | The chip's send mode (`at once` = a race) is the first thing dropped at 120 and 80 columns, though it is the most safety-relevant fact on the chip. | Drop the chip's name and position before the mode. |
| A-273 | V-GROUP | `recast__classic__80x24` (no bar, no chip) | Jakob (consistency); HEXE §7 (every key does something visible) | minor | Under the classic shell there is no group UI at all, but `shift+f5` / `ctrl+f5` stay bound. | Toast `Groups need the lens shell`, or hide the bindings under classic. |
| A-274 | V-CASTSET | `recast__inspector__80x24` rows 14-20 (`Cast Settings  sel  req  resp  opts`, `Body 2`, `Cookies 1`, `Headers 4`, `Points 6`) | vision: a tab is understood from its label plus one hint; CAST-08 re-raised | minor | The pane named "Cast Settings" is mainly an inspector (request breakdown, selection decode). Only `opts` is settings. View chips are cryptic abbreviations. The title is still cut to `Settings` when focused at 80 columns (`tools/cast_settings/render.rs:82-84`, CAST-03). | Owner name call (the spec says Inspector). At least use `selection request response options` and drop to `sel …` only below the breakpoint. |
| A-275 | V-CASTSET | `recast__inspector-options__80x24.ansi` row 20 (`on` accent orange, `off` `1;4` text), rows 21-23 (`a 3xx offers [` / `Follow redirect ]` / `· one hop per clic…`) | CAST-05 + CAST-04 re-raised; HEXE §12 (a second orange that is not focus or a control); signals | major | Wrong info: the inactive choice `on` is drawn in accent orange, while the active `off` is plain bold+underline, so the screen reads as "redirects on". There is no row cursor. A button label is wrapped inside prose and the help is cut. These settings change what the cast sends. | A selected value gets the selection style plus `●`/`○`. A row cursor `▸`. Help on its own row, never wrapping a button. |
| A-276 | V-CASTSET, V-RECAST | `recast__request__80x24` (bar/context line show no HTTP version or redirect policy) | Visibility of system status; safety | minor | Per-request options (HTTP/2, follow redirects) live in a pane that is usually closed. Nothing next to Cast says `h2` or `follows redirects`. | Muted chips after the target when a value is not the default (`· h2 · follow 3xx`). |
| A-277 | V-CASTSET | `recast__inspector__80x24` (request column rows 11-22 blank; settings take 10 of 20 right-column rows) | CAST-09 re-raised; chrome-to-data | polish | At 80 columns Cast Settings shrinks the response to 10 rows while the request column has 12 empty rows. It becomes a column only from 182 cells. | Owner decision (unchanged). Consider the deck covering the request when it is the short side. |
| A-278 | V-CASTSET | no capture; `tools/cast_settings/render.rs:516` | CAST-01 re-raised (was major); Layer 1 hints | major | The Transmute-selection picker never names the key that applies (`ctrl+enter`/`alt+enter`). | A key line above the buttons, resolved from the keymap. |
| A-279 | V-RITUAL, V-RECAST, V-TRANSMUTER, V-COMPARER | `ritual__positions__80x24` rows 1-3 vs `recast__request__80x24` rows 1-2 vs `transmuter__input__80x24` row 3 vs `comparer__two-items__80x24` row 9 | Jakob (internal consistency); vision: plugin tabs must follow the design system | major | Each bench tool has its own header and toolbar: <br>• Recast: context line with `to <target>`, then an action bar. <br>• Ritual: no target in the context line, a views strip with Start at the right, and a classic-style `Target … ^L edit` row on Positions only. <br>• Transmuter: a per-panel chip bar. <br>• Comparer: a ` Compare:` bar between the panes. <br>There is no shared toolbar model a plugin could adopt. | One bench header: context line (item, `→ target` + scope chip) plus one action bar component (primary left and never dropping, give-way ranks, view switch). Ritual's views become the bar's view switch. |
| A-280 | V-RITUAL | `ritual__results__80x24` rows 1-4 | visual-patterns › signals per state (budget 2); RITUAL-06 re-raised | minor | One fact is shown four times: `3 results`, `Results 3`, `3/6`, `█████░░░░░ 3/6 · running · 1 err`. These come from two counters that can disagree (`render.rs:586`, `:510`). | Keep the bar line (`3/6 · running · 1 error`). Drop the context-line count and the strip count while running. Use one counter. |
| A-281 | V-RITUAL | `ritual__results__80x24` row 5 (`#▲ Payload … W  L Δ  ◆  Time Welcome`), rows 6-8; `ritual__results__120x40` (Payload column 50 cells) | visual-patterns › tables (header labels, always-on columns); RITUAL-08 re-raised | minor | `W L Δ ◆` are unlabeled single glyphs, empty on every row. `admin! · 1` joins two sets' payloads with no set labels. The position each row tested is not shown. At 120 the Payload column takes 50 cells and pushes the metrics right. | Hide empty columns. Header `Set 1 · Set 2` or `§1 admin!`. Words for headers (`Words Lines Diff Signal`) when there is room. Cap the payload column width. |
| A-282 | V-RITUAL | `ritual__results__80x24` row 4 (`differs refl outliers 2xx 3xx 4xx 5xx error match`) | RITUAL-11 re-raised; signals (on/off state readable in plain text) | minor | The filter chips have no label, no visible on/off state in `.txt`, no key and no menu row. `refl` is an abbreviation. | `Filter:` label, `[2xx]` when on, and a row per filter in the results menu. |
| A-283 | V-RITUAL | `ritual__payloads__80x24.ansi` row 2 (`0 requests` + `▶ Start F4` bold accent) | RITUAL-19 re-raised; HEXE §12 | minor | Start looks available with 0 requests or no target; pressing it only toasts. | Muted while the estimate is 0 or the target is unset; the click explains why. |
| A-284 | V-RITUAL | `ritual__options__80x24`, `ritual__payloads__80x24` (pane `━ ▸ Options` focused, no row `▸`) | RITUAL-10 re-raised; interaction-patterns › focus indicators | minor | A focused form shows no row cursor until the first key, but `Enter` already edits row 1. | Draw the selected row as soon as the pane has focus. |
| A-285 | V-RITUAL | `ritual__positions__80x24.ansi` row 14 (`48;2;77;46;18` behind `A-1001`, `WELCOME10`) | RITUAL-14 re-raised; HEXE §12 (colour as the only signal; a second orange); NO_COLOR | minor | Positions are only a dark-orange background tint. No number ties them to the list rows `1 sku` / `2 coupon`, and they disappear under `NO_COLOR`/16 colours. | Underline plus a position number in the gutter or legend (keeps 1 byte = 1 glyph). Use a token that is not the accent hue. |
| A-286 | V-RITUAL | `ritual__positions__80x24` rows 6-7 (`1 sku JSON · JSON string`) | RITUAL-21 re-raised; copy | polish | The kind is printed twice and the encoding has no label. | `1 sku · body.json.value · JSON string`, as Insertion's legend prints it. |
| A-287 | V-RITUAL | no capture; `tools/ritual/mod.rs:793-801` | RITUAL-04 re-raised (major); wrong info; dialog recipe | major | `Replace N results?` says `The requests stay in Proxy › HTTP history`, but they are in Traffic › all / Logger. It uses `Tab, Enter`, unlike the sibling dialogs. | `They stay in Traffic › all`, and the shared destructive key line. |
| A-288 | V-RITUAL | no capture; `tools/ritual/mod.rs:780-792`, `:1571-1576` | RITUAL-01, RITUAL-02 re-raised; HEXE §12 (silent state) | major | A zero-width position added at the caret is invisible. The "add next item" field is open (typing goes into it) but not drawn. | A caret-width `§` marker; draw the open field on its row. |
| A-289 | V-RITUAL | `ritual__empty__80x24` rows 11-12 | RITUAL-15 re-raised; empty state | polish | The right pane says `No positions yet / Ctrl+N opens a blank tab`, which offers a tab the user then can only fill by pasting. That route is not named. | `{ritual.send_to} on a message, or paste a request into a new tab`. |
| A-290 | V-RITUAL | no capture; `tools/ritual/mod.rs:804-809` | RITUAL-05 re-raised; pivot path | minor | The `Sent to Ritual #N · {key} shows it` toast drops its key while the go-to action is unbound (U7 unbinds go-to chords). After the send, nothing names a way to reach the tab. | Use the navigation-menu path (`{go.menu} i`), or a clickable toast. |
| A-291 | V-TRANSMUTER | `transmuter__input__80x24` (1 data row of 20; bar row 3), `transmuter__empty__80x24` | chrome-to-data; TRANSMUTER-06 re-raised; HEXE §10 (next step) | minor | <br>• With input typed, no output panel appears and nothing says what to do next. `Pick a transform` lives only in an output panel that does not exist yet; the footer gives `M-S smart` only. <br>• The bar row `Text Hex Decode as ▾ …` repeats in every panel. | One bar for the focused panel. A muted ghost output row `Pick a transform above, or {transmuter.smart_decode}`. |
| A-292 | V-TRANSMUTER | no capture of output panels (the `smart-decode` state shows only the JWT view of the input); `tools/transmuter/mod.rs` | TRANSMUTER-01 re-raised (major) | major | A hand-edited output still claims to be the transform's result, and the edit is dropped without a word. | Mark it `edited · not the transform's output`, or make outputs read-only. Add a harness state with a 3-step chain. |
| A-293 | V-TRANSMUTER | no capture; `tools/transmuter/mod.rs:833-857`, `:760-791` | TRANSMUTER-03/04 re-raised; destructive action without notice | minor | `✕` / `Remove transform` and picking another transform on a middle panel drop every panel below, silently and with no undo. | Toast `Removed 3 steps · {undo}`, or keep the lower steps and recompute them (owner). |
| A-294 | V-TRANSMUTER | `transmuter__input__80x24` row 2 (`Input · 36 B`) | vision: pivot back to the source with no copy-paste | minor | The input does not say where it came from (`Loaded X into Transmuter` is a toast only), so there is no way back to the exchange it came from. | `Input · 36 B · from Traffic #7`, clickable, like Comparer's UA2 `Show in Traffic`. |
| A-295 | V-COMPARER | `comparer__two-items__80x24` rows 3-4 (`Proxy #7 · response`) | label consistency (lens names Traffic) | minor | Item origins use the classic tool name `Proxy #7` under the lens shell, which calls it Traffic. | Origin labels from the shell's name table. |
| A-296 | V-COMPARER | `comparer__two-items__120x40` row 14 (`◂  1/4  ▸  Modified    Text  Hex    Modified  Removed  Added`), `comparer__two-items__80x24` row 9 (no legend) | signals per state; COMPARER-10 re-raised | minor | `Modified` is printed twice (current-difference kind and legend). The legend is dropped at 80 columns, and Removed/Added differ by hue only. | Show the kind once; a `- + ~` gutter (owner option a). |
| A-297 | V-COMPARER | `comparer__two-items__80x24` rows 3-8 (two copies of the same 2-item list; `respon…`, `Proxy #8 ·…` cut) | COMPARER-09 re-raised; Miller/chrome-to-data | minor | The two duplicated lists take 6 rows for 2 items and cut the very label that distinguishes them. | One list with `1`/`2` mark columns (owner option a). |
| A-298 | V-COMPARER | `comparer__two-items__80x24` (left diff 40 cells, right 39) | COMPARER-03 re-raised | polish | The right half is one column narrower, so identical text wraps differently. | Give the odd cell to the gutter, not the right pane. |
| A-299 | V-COMPARER | `comparer__empty__80x24` rows 3-5 and last row | COMPARER-06/07 re-raised; Layer 1 hints | minor | The empty state names `Send to Comparer` with no key or route. The footer never says `Enter compares`. | `Space › Act d sends a message here`; `Enter compare` in the list hints. |
| A-300 | V-COMPARER | `comparer__two-items__80x24` rows 10-13 (aligned only by chance) | COMPARER-01 re-raised (major, owner) | major | The diff sides are not aligned row for row; one-sided lines shift everything below. | Owner option (a): filler rows for one-sided lines. |
| A-301 | V-RECAST, V-RITUAL | `recast__request__80x24` (no `derived ·` line, footer has no pivot key); `recast__menu__80x24` (no pivot section; the harness has no engine, so verify live) | vision: entity graph and pivots are the core; HEXE §7 discoverability | minor | <br>• Recast resolves a `graph_node` (`tools/recast.rs:1573`), but no footer hint names `graph.pivot_open`. <br>• Recast does not show Proxy's `derived · …` enrichment line. <br>• The target in the context line opens the editor, not the host in Map. <br>• Ritual result rows have no pivot hint. | A pivot hint in bench footers; the enrich line over the request; `→ host` in the target slot as a pivot (click = Map host, `Ctrl+L` = edit). |

#### Old-finding status

FIXED: 1. Partly fixed: 1. All other entries are **OPEN**. Except where a capture is cited, OPEN means the code is unchanged since 2026-11-24 (the only commits are UA2 Comparer, P0.2 vars and TV refactors).

| old id | status | new id / note |
|---|---|---|
| RECAST-01 | OPEN | A-265 |
| RECAST-02 | OPEN | A-267 |
| RECAST-03 | OPEN (capture) | A-257 |
| RECAST-04 | OPEN (`tools/recast.rs:2804` still `Handled::Instead(Action::TabNext)`) | — owner |
| RECAST-05 | OPEN | A-266 |
| RECAST-06 | OPEN (capture) | A-256 |
| RECAST-07 | OPEN (no failed capture; error string verbatim) | — |
| RECAST-08 | OPEN (capture) | A-258 |
| RECAST-09 | OPEN (capture) | A-259 |
| RECAST-10 | OPEN | A-260 |
| RECAST-11 | OPEN (no capture) | — |
| RECAST-12 | PARTLY FIXED / partly OBSOLETE: no tab is muted (`.ansi`); no target is still Default | A-262 |
| RECAST-13 | OPEN | — (A-256 fix covers it) |
| RECAST-14 | OPEN (`tools/recast.rs:994`) | — |
| RECAST-15 | OPEN (`tools/recast/template.rs:291` `Target sends them`) | — |
| RECAST-16 | OPEN | — |
| RECAST-17 | OPEN | — |
| RECAST-18 | OPEN (capture) | A-264 |
| RECAST-19 | OPEN | — |
| RECAST-20 | OPEN (capture) | A-263 |
| GROUP-01 | OPEN | A-269 |
| GROUP-02 | OPEN | — (UA3) |
| GROUP-03 | OPEN (capture) | A-270 |
| GROUP-04 | OPEN | A-272 |
| GROUP-05 | OPEN | — |
| GROUP-06 | OPEN | — |
| GROUP-07 | OPEN | — |
| GROUP-08 | OPEN | — |
| GROUP-09 | OPEN (capture) | A-271 |
| GROUP-10 | OPEN (capture) | A-270 |
| GROUP-11 | OPEN | — |
| GROUP-12 | OPEN | — |
| CAST-01 | OPEN | A-278 |
| CAST-02 | OPEN | — |
| CAST-03 | OPEN (`tools/cast_settings/render.rs:82-84`) | A-274 |
| CAST-04 | OPEN (capture) | A-275 |
| CAST-05 | OPEN (capture) | A-275 |
| CAST-06 | OPEN | — |
| CAST-07 | OPEN | — |
| CAST-08 | OPEN (capture) | A-274 |
| CAST-09 | OPEN (owner) | A-277 |
| CAST-10 | OPEN (owner) | — |
| RITUAL-01 | OPEN | A-288 |
| RITUAL-02 | OPEN | A-288 |
| RITUAL-03 | OPEN (capture) | A-252 |
| RITUAL-04 | OPEN (`tools/ritual/mod.rs:793`) | A-287 |
| RITUAL-05 | OPEN | A-290 |
| RITUAL-06 | OPEN (two counters remain) | A-280 |
| RITUAL-07 | OPEN (toast path unchanged; the strip itself says `paused`, `tools/ritual/render.rs:1658`) | — |
| RITUAL-08 | OPEN (capture) | A-281 |
| RITUAL-09 | OPEN | — |
| RITUAL-10 | OPEN (capture) | A-284 |
| RITUAL-11 | OPEN (capture) | A-282 |
| RITUAL-12 | OPEN | — |
| RITUAL-13 | OPEN | — |
| RITUAL-14 | OPEN (capture) | A-285 |
| RITUAL-15 | OPEN (capture) | A-289 |
| RITUAL-16 | OPEN (capture: `^L edit`, `[Add §]`) | — |
| RITUAL-17 | OPEN, worse at 60 columns | A-253 |
| RITUAL-18 | OPEN | — |
| RITUAL-19 | OPEN (capture) | A-283 |
| RITUAL-20 | OPEN | — |
| RITUAL-21 | OPEN (capture) | A-286 |
| TRANSMUTER-01 | OPEN | A-292 |
| TRANSMUTER-02 | OPEN (owner) | — |
| TRANSMUTER-03 | OPEN | A-293 |
| TRANSMUTER-04 | OPEN (owner) | A-293 |
| TRANSMUTER-05 | OPEN | — |
| TRANSMUTER-06 | OPEN | A-291 |
| TRANSMUTER-07 | OPEN | — |
| COMPARER-01 | OPEN (owner) | A-300 |
| COMPARER-02 | **FIXED** (`558a1794`, `f98f959a`: list menu starts with Show in Traffic) | — |
| COMPARER-03 | OPEN (capture) | A-298 |
| COMPARER-04 | OPEN (owner) | — |
| COMPARER-05 | OPEN | — |
| COMPARER-06 | OPEN | A-299 |
| COMPARER-07 | OPEN (capture) | A-299 |
| COMPARER-08 | OPEN (origins shown, but similar rows are still alike) | — |
| COMPARER-09 | OPEN (capture) | A-297 |
| COMPARER-10 | OPEN (capture) | A-296 |
| COMPARER-11 | OPEN | — |
| COMPARER-12 | OPEN | — |

### AU4 — Map, Run, classic Target, Findings, Signals, Jobs, Extensions, plugin tab, Settings, Apprentice lens

#### Findings
| id | view ID | capture | principle / anti-pattern broken | severity | finding | fix direction |
|---|---|---|---|---|---|---|
| A-350 | V-MAP-TREE | `map__surface__120x40.ansi` row 3 | hexe-tui-design: colour paired with text/shape; tui-design "never colour alone" | minor | Every row's `Status` column reads `▄▄▄▄▄▄` in text. Only the SGR colours carry the mix, and 2xx is drawn in the `border` grey (74,80,92), which is almost invisible. There is no legend and no text fallback (old MAP-13). | Put the mix as numbers in the card Facts (`17 2xx · 2 4xx`); in NO_COLOR use letters. |
| A-351 | V-MAP-TREE | `map__surface__120x40` last row | Product vision (pivot first); Hick: the pane's own verbs before globals | major | On a host row with 23 requests the footer keeps `^G go to · F8 mode` and drops `t traffic · . pivot` (`SURFACE_TREE_HINTS`, `tools/target/mod.rs:340`, rank 2). Path rows were fixed in UA2 (`:371`); host and service rows were not. | Give host/service rows the `lead()` traffic + pivot hints the path rows have. |
| A-352 | V-MAP-TREE | `map__surface__80x24` vs `map__surface__120x40` row 0 | Persistent context; wrong info | major | The active filter chips `hide:404 hide:static` show at 80 columns but are dropped at 120 and 200, where the card title shares the context line (`in scope  3 │ shop.acme.test`). On the wider screen the user cannot see that rows are hidden. | Chips outrank the card title. Shorten the title or give it its own rule row before any chip drops. |
| A-353 | V-MAP-TREE | `map__empty__80x24`, `map__empty__120x40` | Footer shows only available actions (tui-design discoverability L1) | minor | With no hosts the footer still offers `Enter open · v peek · a include` (and `e exclude · t traffic` at 120). At 120 the card column says `Nothing selected / Select a host…`, which contradicts `No hosts yet` beside it (old MAP-12 open). | Empty-tree hint set = `i import · / filter`. Hide the card's empty state while the tree is empty. |
| A-354 | V-MAP-TREE | `map__surface__80x24.ansi` col 79 | Clutter: an always-on marker with no information | polish | The minimap column is a solid `▀` thumb (fg = bg 143,150,163) on every visible row while 21 of 27 rows are shown. One column is spent on chrome that says nothing. | Show the minimap only when less than about 60 % of the rows are visible, or show ticks only. |
| A-355 | V-MAP-CARD | `map__node-card__120x40` (card uses 10 of 37 rows); code `tools/target/card_render.rs:338-341` | Keep the needed data in view; hierarchy navigation; vision | major | The capture's card is a fixture (`testkit/capture/lenses.rs:77 host_card()`), so it has no `Next`, which is a capture gap. In real cards, sections run Facts · Services · Findings · Credentials · **Next** · Imports (`crates/hexe-core/src/graph/card.rs:598-633`). `draw_lines` stops at the pane bottom with no `↓ N more` cue, so the pivot rows can sit under the fold unseen (old MAP-04 still open). | Pin `Next` above the preview (old option b) and add `↑/↓ N more` cues. Capture a real path card with Next. |
| A-356 | V-MAP-CARD | `map__node-card__120x40.ansi` rows 2 and 7 | U0: exactly one focus cue on screen | minor | The tree row and the card row both carry the selection background (51,65,90). Only the `▸` colour tells which pane has focus. | An unfocused tree keeps `▸` only, with no bar (as the list rule says). |
| A-357 | V-MAP-CARD | no capture; `tools/target/card_ops.rs` `Act::Job => run_id("lens.jobs")` | Pivot = land on the entity, not on the place | major | A card Job row opens the Jobs lens without selecting that job (the UA2 partial, UA6 open). It is the only card row that drops the user at a list top. | Route through `go_to_id`/job id selection. |
| A-358 | V-MAP-TREE | `map__row-menu__120x40`, `__80x24` | CONV-20 menu titles; submenu affordance | minor | The row menu has no title, while the `.` variant is titled `Pivot · …`. The `Run` row has no `▸` submenu mark. The service row's menu has no Send to Recast or traffic pivot row. The pivot section depends on the engine, so it was skipped in MANIFEST (`overlay pivot-menu skipped`). | Title = node label. `Run ▸`. Capture the menu with an engine-backed pivot section. |
| A-359 | V-MAP-SCOPE | `map__scope__120x40` vs `map__surface__120x40` row 0 | Stable labels (hexe-tui-design layout) | polish | The switcher reads `scope 3` on the surface but `scope` on the scope view. `creds` never shows a count, nor `–` while the keychain check runs. Items change width between views. | One label format whatever the view: `scope 3 · creds 0`. |
| A-360 | V-MAP-SCOPE | `map__scope__80x24` | Proximity / symmetric grouping; safety (what is in scope) | minor | Include rules have no heading but excludes get `Exclude (1)` (a parenthesised count, CONV-12). Rows show only `[x] pattern`: no "covers N hosts" and no "everything else is out of scope" line, so the user cannot see what a rule puts in scope. | `Include · 2` / `Exclude · 1` headings. A muted match count per rule. One closing line about everything not matched. |
| A-361 | V-MAP-SCOPE, V-FINDINGS (cross-view) | `map__scope__120x40`, `findings__detail-evidence__120x40`, `map__empty__120x40` | Proximity of paired actions; one menu chord per lens | minor | Globals are spliced into local pairs: `a include · ^G go to · F8 mode · e exclude` and `M-Right response · ^G go to · F8 mode · M-Left request`. The same lens shows `Space menu` on the tree and `M-; menu` on scope. At 80x24 scope shows only 2 of 6 actions and has no `Enter edit` (old SCOPE-04 open). | Rank 1 globals go after the pane's verbs, never between them. Keep pairs adjacent. |
| A-362 | V-MAP-CREDS | `map__creds__120x40.ansi` row 3 | Disabled state must look disabled | minor | During `Checking the keychain…`, `+ Add` is drawn bold in the normal text colour while Edit/Test/Delete are dimmed. The inventory says Add is disabled until the keychain answers, yet the footer offers `a add`. The toolbar says `Delete` where Scope says `Remove` (old CREDS-02 open). `^Q quit` appears only in this footer. | Dim Add while checking. Use one verb (Remove). |
| A-363 | V-MAP-URLS | **no capture**; `tools/target/services/url_render.rs:193` | Audit coverage | minor | The URL table that the UA1 blocker fix made visible has no capture state in the harness (MANIFEST has no `map urls`), so its chips, marks and stacked detail cannot be audited. | Add `map urls` and `urls-empty` captures. |
| A-364 | V-RUN | no capture; `tools/target/run.rs:1847-1874`, `target/batch.rs:76` | HEXE rule: keys come from the live keymap (`{action.id}`); tui-design L1 | major | The confirm key lines are string literals: `Enter runs · E edits · Space ticks · Esc cancels`, `Tab to Run anyway, then Enter · E edits · Esc cancels`, `Enter runs all · Esc cancels`. A rebinding user sees false keys (old RUN-04/05/14, UA4). | Build the key lines from `cx.labels`. Make the dialog family share one key-line builder (also RUN-01). |
| A-365 | V-RUN | no capture; `run.rs:1390 class_lead`, `:1890-1900` | Safety: target **and** scope visible before a run | minor | The in-scope confirm says `Active action on <target>.` plus the command, but gives no scope verdict. Only the out-of-scope dialog mentions scope. | Add `In scope · rule *.acme.test` (the rule that matched) under the lead. |
| A-366 | V-RUN | no capture; `run.rs:886-900 queued_toast`, `crates/hexe-core/src/actions/prepare.rs:817` | Safety; confirmation pattern (tui-design interaction: undo or say what happened) | major | After `Don't ask again for this action in this project`, a run goes straight to the queue. The toast is `Queued <label>`, which names the action but not the host, so a remembered run fires with its target shown nowhere. | Toast `Queued nmap · 192.0.2.10 · <key> shows it`. The target outranks the key in the fit order. |
| A-367 | V-SCANS | `jobs__scans-tasks__80x24`, `__120x40` | Safety (target visible); keep the needed data in view | major | The task table has `# Check Point Requests Issues` and no target or host column. The target is only in the Ran card's last row (`Target http://127.0.0.1:9000`), and at 80x24 that row is cut below `Shared cookies on`. Which host a scan hit cannot be seen at 80x24. | Add a host column (drops after Point, before Check), and move `Target` to the top of the Ran card. |
| A-368 | V-SCANS (insertion → checks menu) | no capture (no `insertion` dropdown state for scans); `tools/quick_cast.rs:192-198` vs `:297` | Safety: target visible before a scan fires | major | The point menu title is `param.value · 3 checks match`, and its footer says `Enter starts at once · scope checked`. No host is named. A Quick Cast on a selection does name it (`… → example.test`). | Point title `param.value · shop.acme.test · 3 checks match`, with the host never cut (same rule as `title`). |
| A-369 | V-SCANS | `jobs__scans-tasks__120x40` rows 3–6 | One glyph = one meaning | minor | `↻` marks a running task (`3 ↻ Host header…`) and also "rerun of #1" (`4 ✗ Reflected i… ↻1`) in the same table. | Rerun ref `←1`/`re#1` in a muted Point/ref slot; `↻` for running only. |
| A-370 | V-SCANS, V-FINDINGS, V-MAP-TREE | `jobs__scans-tasks__120x40` (`1 MED`, `info`), `jobs__scans-issues__120x40` (`1 HIGH`, `high`), `findings__list__120x40` (`Critical`, `Low`), `map__surface__120x40` (`HIGH`, `MED`) | Consistency: one token per concept (hexe-tui-design copy) | minor | Severity has four spellings across the lane and three on one Scans screen. There is no shared severity token or colour (old SCAN-16 open). | One `severity_cell(sev, width)` with long/short forms and one colour scale used everywhere, plugins included (A-396). |
| A-371 | V-SCANS | `jobs__scans-tasks__120x40` last row | Footer truth; destructive action needs confirm or undo | major | On a done task the footer leads with `Del cancel` (old SCAN-07). `x clear` deletes every finished scan and its issues with no confirm, toast or undo (old SCAN-04, UA3 open). | Hints from the task state (`r rerun · t traffic`). `x` asks `Clear N finished scans?` or offers undo. |
| A-372 | V-SCANS | `jobs__scans-tasks__80x24` header | Content priority under width pressure | minor | At 80 columns Point **and** Issues drop. The row no longer says the scan found something (old SCAN-10 open). | Keep `Issues` (2–5 cells) and let `Check` cut first. |
| A-373 | V-SCANS | `jobs__scans-tasks__120x40` Ran card | Unlabelled numbers | polish | The Ran card shows `Check  Reflected input · info` while the task row says `1 MED`, so the check's declared severity looks like a contradiction. | `Check  Reflected input · declared info`. |
| A-374 | V-SCANS | `jobs__scans-empty__80x24` | Clutter: one fact shown three times; empty state names one route | polish | Three empty states at once (tasks, issues, detail). The empty state names only `F9` (old SCAN-17 open). | One empty state for the lens. The other panes stay blank with a muted title. Name F9 and Quick Cast. |
| A-375 | V-SCANS | `jobs__scans-tasks__120x40` rows 0–1 | Chrome-to-data | polish | Counts appear four times: `scans · 4 tasks`, right `1 running`, rule `Scan tasks · 1 running`, status `1/4`. | Context line OR rule, not both. |
| A-376 | V-JOBS | `jobs__tools-empty__*` only; MANIFEST `jobs browser skipped` | Audit coverage | minor | Only the empty Jobs view is captured. Status glyphs, Output/Results tabs, ETA and the failed/timed-out/interrupted states have no capture, so the run → job feedback loop cannot be judged. | Add `jobs tools-running` and `tools-failed` captures from a fake job. |
| A-377 | V-JOBS | no capture; `jobs/mod.rs` hint for `jobs.show_in_services` | Lens names (shell.md: lens vocabulary) | minor | The Job → Map pivot is labelled `Services`, which is a classic view name the lens does not have (old RUN-11 open). There is no job → finding pivot. | `s map` / `show in Map`. |
| A-378 | V-FINDINGS | `findings__list__80x24` rows 3 and 7 | Keep the needed data in view; wrong info | major | F-5 is `False positive`. The Detail row shows `Status  Draft  Confirmed`, so the selected value is cut off, and the list drops its Status column at 80. The finding's status is shown nowhere on screen (old FINDINGS-05 open). | At narrow width show only the selected value (`Status  False positive ▾`). Keep a 3-cell status glyph column in the list. |
| A-379 | V-FINDINGS | `findings__list__80x24` | gfargo chrome-to-data; Miller | minor | The list pane has 5 chrome rows (rule, filter, 2 always-on chip rows, header) over 5 data rows. | Fold the chips into the filter row (`/ filter · sev:any · status:any`) and expand them on focus. |
| A-380 | V-FINDINGS | `findings__detail-evidence__120x40` rows 15 and 21 | Vision: finding → request with no copy-paste, few steps | major | The evidence row reads `1 Exchange POST /login · truncated · 2 highli…`, with no history `#id` and no host. `findings.show_in_traffic` has no key, so finding → its Traffic row takes Evidence → Enter → `M-;`/`alt+m` → Show in Traffic (4 steps). The footer shows `^R recast` only once the viewer has focus. | Evidence row `#14 POST api.shop.test/login`. Bind a pivot key on Detail/Evidence (e.g. `t` as in Map and Scans) and show `t traffic · ^R recast` on the Evidence row. |
| A-381 | V-FINDINGS | `findings__empty__80x24` | Empty state = next step only; Hick | polish | It leads with the mouse (`Right-click a request…`), ends with `Select one · . pivots`, which cannot apply, and Detail and Viewer add two more empty states (old FINDINGS-15 open). | `No findings yet · Alt+F on any request · n blank`. Leave the other panes muted and blank. |
| A-382 | V-FINDINGS | `findings__list__120x40` rows 0–1, last | Chrome repetition | polish | The count appears three times: `5 findings`, `Findings · 5`, `1/5`. | Drop one (the rule count). |
| A-383 | V-FINDINGS | `findings__list__120x40` rows 2–3 vs detail rows | One "on" mark | polish | Chips mark "on" with a background only, while Detail uses `[Low]` brackets (old FINDINGS-14 open). | One selected style for chips and choice rows. |
| A-384 | V-ORACLE | `signals__oracle-interaction__80x24` row 0 vs `__120x40` row 0 | Persistent status; floor pressure | major | At 80 columns the context line drops the `canary` switcher item, the health `oast.fun ✓ 22:23:32 UTC` and `[ Poll now ]`. The user cannot see whether Oracle is polling or unreachable, or click to Canary. | The health glyph (1–2 cells) and both switcher items outrank the `Interactions 4  Payloads 2` toggles. |
| A-385 | V-ORACLE | `signals__oracle-interaction__120x40` table, detail | Vision: callback → the request that planted it | major | An interaction links to nothing that caused it. `Note` is free text (`Copied`, `Recast #3`), and the only pivot is Send to Recast, which itself "adds a hit from you". Checklist 4.3 is PLANNED. | When a payload is minted from a request/Ritual/Scanner, store `origin_ref` and show a `planted by #N` detail row with a Traffic pivot. |
| A-386 | V-ORACLE | `signals__oracle-interaction__80x24` | gfargo chrome-to-data | minor | 10 of 24 rows are chrome (context, payload bar, rule, type chips, header, detail rule, from-line, payload line, tabs, status), leaving 4 data rows. | Merge the payload bar into the context line below 100 cols. Merge from and payload into one line. |
| A-387 | V-ORACLE | `signals__oracle-off__80x24` | Empty state gives the next step as a key/click; accuracy | minor | The Off screen is prose only, with no key or button to Settings › Oracle (old ORACLE-02 open). The snippet and privacy text are interactsh-only, although config offers `backend = "hexe-oracle"` (K3). `docs/CONFIG.md` is a repo path an installed user does not have. It never says what "Signals" is (old ORACLE-07 half open). | `[ Open Settings › Oracle ]` button with `{settings.show_for_tool}`. Mention both backends. Link the man page or the wiki. |
| A-388 | V-ORACLE | `signals__oracle-interaction__120x40` row 0 | One context-line system | polish | `│ Interactions 4  Payloads 2` is a second view toggle inside the context line, beside the lens switcher, and it repeats the rule `Interactions · 4`. | Make Interactions/Payloads switcher items (`oracle ▸ interactions`), or put them on the rule only. |
| A-389 | V-CANARY | `signals__canary-empty__80x24`, `__120x40` | gfargo border depth; empty-state economy | minor | 4 panes give 4 empty states at once, nested split depth 2. At 120 the canary list is a fixed 30 cols while Forms gets 90 for one line. The footer offers `y copy · Space active` with no canary. | With no canaries show one full-width empty state and no forms/hits/detail panes. Hints by state. |
| A-390 | V-CANARY | no populated capture (MANIFEST `canary-populated skipped`); `canary/mod.rs:112` | Key truth; title format CONV-12 | minor | DETAIL_HINTS hard-codes `ctrl+shift+.`. The hits title is `Hits (N) · src …` (old CANARY-14 open). Duplicate hit rows QA-2468. The populated view cannot be captured, so the UA2 hit pivots are unverified here. | Live label. `Hits · N`. Expose a populated fixture to the harness. |
| A-391 | V-EXT | `extensions__list__120x40` last row | Footer truth; `x` meaning | minor | With no plugin selected the footer offers `e enable · x unload`. `x` unloads at once, with no confirm (old EXT-04), while elsewhere `x` clears filters. `d` is never offered (old EXT-02). | Hints only for a selected plugin. Unload asks or offers undo, on a key other than `x`. |
| A-392 | V-EXT | `extensions__list__80x24` | Empty state names a place exactly | polish | `scripts live in the plugins dir` gives no path and no key to copy or open it. The Details pane adds a second empty state (old EXT-05 open). | `Plugins folder: ~/.config/hexe/plugins · c copies`. |
| A-393 | V-PLUGIN | **no capture** (no plugin fixture in the harness) | Audit coverage of the surface third parties copy | minor | The one tab whose chrome plugin authors follow has no capture at any size or state (fault, waiting, empty, table `+N cols`). | Capture the built-in demo `Hosts seen` view in all 5 states. |
| A-394 | V-PLUGIN | no capture; `tools/plugin_tab/mod.rs:211-216` (`SPECS … empty: &[], hints: &[]`), `crates/hexe-core/src/plugin/view.rs:348` | Design system must be followable (brief); hexe-tui-design empty states | major | A plugin pane with zero rows draws a blank frame. Neither `PaneDecl` nor the model has an empty-state field, and `docs/PLUGIN_VIEWS.md` gives no copy or empty-state guidance. Every built-in pane has a headline + next-step empty state. | Add `empty: [StyledLine; ≤3]` to `PaneDecl`, defaulting to `Nothing here yet`. Add a "Copy and states" section to PLUGIN_VIEWS.md mirroring hexe-tui-design. |
| A-395 | V-PLUGIN | no capture; `crates/hexe-core/src/plugin/view.rs:417 StyleRole`, `plugin_tab/text.rs:257-263` | Tokens: semantic roles complete enough to match built-ins | minor | The roles are Plain/Muted/Accent/Ok/Warn/Error/Heading/Code. There is no severity (crit…info) or HTTP-status role, so a plugin listing findings or responses cannot match built-in colours. | Add `Severity(level)` and `Status(class)` roles mapped to the same tokens as A-370's cell. |
| A-396 | V-PLUGIN | no capture; plugin_tab has no `graph_node` (default None, `tools/mod.rs:1306` group "Sources") | Vision: every row a pivot subject | major | `.` and the pivot popup do nothing on a plugin row. Plugins can only push effects (SendToRecast/OpenExchange/EmitFinding), and EG6 pivot providers are PLANNED. A plugin tab is a pivot dead end. | Allow a row to carry an optional `NodeRef` (host, request id, finding id) so hexe builds the pivot section itself, before EG6 providers. |
| A-397 | V-PLUGIN | no capture; `plugin_tab/render.rs:75-80`, `mod.rs:1242` (`ContextLine::chip("Plugin")`, `owned = true`), `mod.rs:114 HINTS` | One chrome function / one context line (hexe-tui-design layout) | minor | The plugin tab draws its own row 0 (chip `Plugin` + `◇` id + status + buttons) instead of the shared context line, so filter, count and switcher slots differ from every lens. The footer is only `actions`, and plugin `KeyHint` suggestions never reach the footer. | Feed the plugin's title, count and status into the shared `ContextLine`. Footer = the first 3 bound plugin keys + actions. |
| A-398 | V-PLUGIN | no capture; `docs/PLUGIN_VIEWS.md:184` | Pivot: a finding lands where findings live | minor | `EmitFinding` puts a *draft* in the Extensions activity log only, so it never appears in the Findings lens, even as a draft. | Show drafts in Findings with a `◇ plugin` origin chip and a promote action. |
| A-399 | V-SETTINGS | `settings__sections__80x24` rows 2–22 | Scroll cues (tui-design visual patterns) | minor | The section list is cut after `x Actions` (Project, Files hidden) with no `↓ 2 more` (related to old SETTINGS-06). | Add a `↓ N` cue on the last row, and re-clamp the offset. |
| A-400 | V-SETTINGS | `settings__sections__120x40` vs `settings__section-focused__120x40` | Stable labels; quick-menu letter rule (L19) | polish | Most sections mark their letter by underlining it in the name. Four get a prefixed letter (`h Tutorial`, `v Tools`, `x Actions`, `z Project`). When the pane loses focus the letters vanish but the indent stays (`     Tutorial`), which leaves the list ragged. | A fixed 2-cell letter gutter for all, or the prefix only, kept when unfocused (dimmed). |
| A-401 | V-SETTINGS | `settings__section-focused__80x24` | CONV-13 human units; jargon | polish | `100000 B`, range `1024–10485760` (old SETTINGS-12 open). The right column uses cryptic tags `asks`, `1 of 4`, and `^E path`. | `100 KB`, `1 KB–10 MB`. `asks first`. `^E copy path`. |
| A-402 | V-APPR-LENS | `apprentice__lens-inbox__80x24`, `lens-cage__120x40` | One visual system for lenses (shell.md L18 header rule) | minor | The Apprentice lens has no `━ ▸ Title` rule or pane titles, and its empty states are left-aligned, while every other lens has rules and centred empty states. | Use `pane_block` rules (`▸ Inbox · 0`) and the shared `empty_state`. |
| A-403 | V-APPR-LENS | all `apprentice__lens-*` row 1 | Honest copy, safety (spec §13 open question) | major | `your pentest data never leaves this box` is always on, in all 5 views, while the Apprentice is off, and whatever the MCP client is (an external client can send context anywhere). It is an always-on claim the UI cannot back. | Show it only for the built-in local driver. With an external client show `MCP client · <name> · what it sends is up to it`. |
| A-404 | V-APPR-LENS | `apprentice__lens-inbox__80x24` rows 5–6 | CONV-01 no compact chords in prose; one hint line | minor | The body says `M-Sh-A opens the window.` and `Autonomous runs: palette › Tier 3 run panel.`: a compact chord in prose and a route by name only (old APPRENTICE-14 open). | `{apprentice.toggle} opens the window` in the long form (`Alt+Shift+A`). Add a button for the run panel. |
| A-405 | V-APPR-LENS | `apprentice__lens-inbox__120x40` last row vs `findings__detail-evidence__120x40` | Same verb, same key across lenses | minor | Views switch with `M-Right view` here and with `^.`/`^,` (`ctrl+shift+.`/`,`) in Findings, Oracle and Scans. | One view-switch action and chord for all lens switchers. |
| A-406 | V-APPR-LENS | `apprentice__lens-cage__80x24` row 4 | Plain-language labels | polish | The tool list is raw snake_case ids cut at 80 cols (`…list_insertion_points, add_n…`). | `6 tools · read history, read map, …` with the full ids in help. |
| A-407 | cross-view | `map__creds__120x40`, `findings__list__120x40`, `jobs__scans-tasks__120x40`, `settings__sections__120x40` vs `map__surface__120x40` | Always-on globals consistent | polish | `^Q quit` appears in some 120-col footers and not others, depending on the room left, not on meaning. | Never show quit in pane footers (help and palette carry it). |
| A-408 | V-CL-SERVICES | `target__services-classic__120x40` | One entity, one card | minor | The classic host detail (`OS Linux 5.0 - 6.2 (96%)`, `Seen … → …`, `Imports None yet`, no Next or pivots) is a second card design for the same host as the lens card (`nmap guess · 95%`, Next rows). The footer shows `M-M menu`. | Freeze classic, or render the lens card model in the classic detail. |
| A-409 | V-CL-GRAPH | **no capture**; `tools/target/graph.rs:546` | Audit coverage | polish | Classic Graph has no capture, so the old note (`Hosts` printed twice, `(N)` counts) cannot be checked. | Capture it, or retire it with classic. |
| A-410 | all | harness sizes 80/120/200 only | Floor pressure test (60 cols) | minor | No 60-column capture exists for any view in this lane. The 60-col thresholds in code (`HIT_NARROW 60`, Jobs `<60`, Oracle 60x16) are never rendered for review. | Add a 60x20 size to `scripts/capture-ui.sh` for the lens main views. |
| A-411 | V-MAP-CARD | `map__node-card__80x24` last row | Persistent context | polish | With the full-body card open at 80x24 the left of the status line says `Map │` while the tree view says `shop.acme.test │`, so the user loses which node is open. | Status left = node label in both. |

#### Old-finding status

"OPEN (unverified)" means no fix commit in UA1/UA2, the UA3–UA6 boxes are unticked, and neither a capture nor a code read settles it.

| old id | status | evidence | new id |
|---|---|---|---|
| MAP-01 | FIXED | `bccfd27e`, `4585841d` (URL table drawn under lens) | (A-363 capture gap) |
| MAP-02 | FIXED | `da52737a` pivots land on the Map row | – |
| MAP-03 | FIXED | `385f6dd0` import row unfolds | – |
| MAP-04 | OPEN | `card_render.rs:338` no fold cue; Next not pinned | A-355 |
| MAP-05 | PARTLY | path rows fixed (`mod.rs:371`, `cfec022f`); host/service rows still lose pivots | A-351 |
| MAP-06 | OPEN (unverified) | no help capture | – |
| MAP-07 | OPEN (unverified) | `map.reveal_value` still unbound | – |
| MAP-08 | OPEN (unverified) | no request-row card capture | – |
| MAP-09 | OPEN (unverified) | – | – |
| MAP-10 | OPEN (owner decision) | – | – |
| MAP-11 | OPEN (unverified) | – | – |
| MAP-12 | OPEN | `map__empty__80x24` footer | A-353 |
| MAP-13 | OPEN | `map__surface__120x40.ansi` | A-350 |
| MAP-14 | OPEN (unverified) | – | – |
| RUN-01, RUN-02 | OPEN | UA4 unticked | (A-364) |
| RUN-03 | OPEN | UA4 unticked | – |
| RUN-04, RUN-05, RUN-14 | OPEN | `run.rs:1847-1874` literals | A-364 |
| RUN-06..RUN-10 | OPEN (unverified) | no capture | – |
| RUN-11 | OPEN | Jobs `Services` hint | A-377 |
| RUN-12, RUN-13, RUN-15 | OPEN (unverified) | – | – |
| SCOPE-01 | OPEN | UA5 unticked | – |
| SCOPE-02, SCOPE-03, SCOPE-05 | OPEN (unverified) | – | – |
| SCOPE-04 | OPEN | `map__scope__80x24` footer | A-361 |
| SCOPE-06 | FIXED | `map__scope__*` header has no path | – |
| CREDS-01 | OPEN (unverified) | – | – |
| CREDS-02 | OPEN | `map__creds__*` `Delete` vs Scope `Remove` | A-362 |
| SCAN-01 | FIXED | `2172d4e7` | – |
| SCAN-02 | FIXED | `2172d4e7`, `81ead364` | – |
| SCAN-03 | PARTLY | QA-2466 chip `scan:q-…` (UA6) | – |
| SCAN-04 | OPEN | UA3; `x clear` no confirm | A-371 |
| SCAN-05 | FIXED | UA2 issue columns `53770934` | – |
| SCAN-06, INSERT-01, JOBS-01 | OPEN | UA3 unticked | – |
| SCAN-07 | OPEN | `jobs__scans-tasks__120x40` footer | A-371 |
| SCAN-08, SCAN-09 | OPEN (unverified) | – | – |
| SCAN-10 | OPEN | `jobs__scans-tasks__80x24` | A-372 |
| SCAN-11 | FIXED | `dbc06dd8` whole menu on screen | – |
| SCAN-12, SCAN-13, SCAN-14 | OPEN (unverified) | – | – |
| SCAN-15 | OPEN | `1597809c` fixed one check; 13 checks lack text (UA6) | – |
| SCAN-16 | OPEN | captures | A-370 |
| SCAN-17 | OPEN | `jobs__scans-empty__80x24` | A-374 |
| JOBS-02..JOBS-09 | OPEN (unverified) | no populated or form capture | (A-376) |
| INSERT-02 | OPEN | marks still unused (inventory §4.3) | – |
| INSERT-03, INSERT-04, INSERT-06, INSERT-07 | OPEN (unverified) | – | – |
| INSERT-05 | OBSOLETE | dropdown replaced by the shared Quick Cast menu (`tools/quick_cast.rs:91`) | (A-368) |
| FINDINGS-01 | FIXED | `6857359d`, `0ce22d68` | – |
| FINDINGS-02, FINDINGS-03 | FIXED | `99305793` | (A-380 key gap) |
| FINDINGS-04 | FIXED | `1597809c` | – |
| FINDINGS-05 | OPEN | `findings__list__80x24` | A-378 |
| FINDINGS-06 | FIXED | `2593b2cd` menus titled F-N | – |
| FINDINGS-07..FINDINGS-13 | OPEN (unverified) | – | – |
| FINDINGS-14 | OPEN | captures | A-383 |
| FINDINGS-15 | OPEN | `findings__empty__80x24` | A-381 |
| CANARY-01 | FIXED | `e557ddec`, `83b1abe9` | – |
| CANARY-02, CANARY-03, CANARY-04 | FIXED | `171ed867`, `04b1fd45` | – |
| CANARY-05..CANARY-13 | OPEN (unverified) | no populated capture | (A-390) |
| CANARY-14 | OPEN | inventory `Hits (N)` | A-390 |
| ORACLE-01 | FIXED | `7371bb53` | – |
| ORACLE-02 | OPEN | `signals__oracle-off__*` | A-387 |
| ORACLE-03..ORACLE-06 | OPEN (unverified) | – | – |
| ORACLE-07 | PARTLY (counted OPEN) | path now `cx.values.config_dir`; "Signals" still unexplained | A-387 |
| SETTINGS-01, SETTINGS-02, SETTINGS-04, SETTINGS-05, SETTINGS-07, SETTINGS-09..SETTINGS-11 | OPEN (unverified) | – | – |
| SETTINGS-03 | OPEN | UA4 unticked | – |
| SETTINGS-06 | OPEN | `settings__sections__80x24` cut with no cue | A-399 |
| SETTINGS-08 | OBSOLETE | label now honest (`Copy config.toml path`); opening is J5+ | (A-401 wording) |
| SETTINGS-12 | OPEN | `settings__section-focused__80x24` | A-401 |
| EXT-01, EXT-03 | OPEN (unverified) | – | – |
| EXT-02, EXT-04 | OPEN | `extensions__list__120x40` footer | A-391 |
| EXT-05 | OPEN | `extensions__list__80x24` | A-392 |
| DASH-01 | OPEN | `dashboard__stub__80x24` still a stub (V-DASH is outside AU4's views) | – |
| DASH-02, DASH-03 | OPEN (unverified) | – | – |
| APPRENTICE-07 (lens part) | FIXED | `apprentice__lens-cage__*` explains tiers and the off state | – |
| APPRENTICE-14 | OPEN | `apprentice__lens-inbox__80x24` | A-404 |
| APPRENTICE-06, -09, -12, -13, -16, -18 (lens parts) | OPEN (unverified) | no populated lens capture | – |
| APPRENTICE-01 | FIXED | `a549b833`, `32ec17ca` (window lane) | – |
| APPRENTICE-02..05, -08, -10, -11, -15, -17, -19 | out of lane | window/dialog, not the lens | – |

### AU5 — cross-cutting themes

#### Findings
##### Theme 1 — Spacing & alignment

| id | view ID | capture | principle / anti-pattern broken | severity | finding | fix direction |
|---|---|---|---|---|---|---|
| A-500 | all panes | `signals__oracle-interaction__80x24.txt` (chips `dns http smtp` at col 0) vs `traffic__populated__80x24.txt` (col 1), `jobs__scans-tasks__80x24.txt` (`Result` col 0) | hexe-tui-design §layout grid; Proximity | minor | Left gutter differs per tool: `padded()` (`tools/proxy/render.rs:469`) used by 12 of ~40 panes, ~45 panes draw flush to `block.inner()`; Oracle, Jobs › Ran, Extensions start at col 0, Traffic/Findings/Map at col 1–2. | One `content_area(block)` helper (1 left, 1 right in lens and classic) used by every pane; lint that `.inner(` is never drawn into directly. |
| A-501 | forms/cards | `map__node-card__80x24.txt` (12), `jobs__scans-tasks__80x24.txt` (`Shared cookies ` 15), `ritual__options__80x24.txt` (14), `findings__list__200x60.txt` (12) | consistency; Law of Proximity | minor | Label columns are 10/11/12/14/15/17 cells across jobs, cast_settings, findings, onboarding, ritual, scanner form (A6 §4.4); identical "label → value" rows jump between tools. | One `LABEL_COL` token (12) + `label_width(rows)` that grows to the longest label up to 16, shared by every key/value renderer. |
| A-502 | Findings detail | `findings__list__200x60.txt` rows 3–5 | alignment | polish | `Title       Missing…` vs `Status       Draft` vs `Severity     None`: chip rows are one cell right of text rows (chip leading pad). | Chips start at the value column; padding inside the chip, not before it. |
| A-503 | toasts | no capture (code `clipboard.rs:44`, `hooks/app.rs:36`, `tools/target/run.rs:882`) | single source of truth | polish | Toast max width is 44 in five copies, 48 in hooks, 42 in run. | One `TOAST_MAX` in `ui/toast.rs`; delete copies. |
| A-504 | Recast | `recast__request__200x60.txt` row 2 | Fitts; Proximity | minor | Action bar at 200 cols puts `[ Cast ]` at col 19 and `[ Group… ] [ Cast Settings ] [ + New ]` at col 157: 130-cell travel, the bar reads as two unrelated bars. | Left-pack the bar with group spacing (2 cells) and cap its width at the request pane; right-align only the count/status. |
| A-505 | Traffic exchange (lens ≥100) | `traffic__populated__200x60.txt` rows 3–30 vs 31 | content-sized layout | minor | Request pane takes 28 rows for a 9-line request; Response starts at row 31 with 20 blank rows below; 136-col exchange column stacks req/resp while the opened exchange already does req│resp. | ≥160 cols: request│response side by side in the preview; else size the request pane to content (min 6, max 50 %). |
| A-506 | Map tree | `map__surface__80x24.txt` col 79, `traffic__too-small__60x16.txt` col 57 | clutter audit (always-on markers) | polish | Minimap/scroll column `▀` drawn on every row even when the whole list fits (no information, one column lost at 60/80). | Draw the minimap only when content > viewport. |
| A-507 | Findings list | `findings__list__200x60.txt`, `findings__list__120x40.txt` | width-aware columns | minor | At 200 cols `Title` is 23 cells (`Default credentials on…`) while `Host` is 17 and blank `CVSS` 6; at 120 Title 20. Fixed column widths, flex never goes to the primary column. | Title (primary) column takes the Fill; others fixed to content max. |
| A-508 | Jobs › scans | `jobs__scans-tasks__200x60.txt` (`Time-based blind inje…`, `Host header injection…` in an 86-col pane) | same | minor | Check names truncate at 200x60 with 20+ blank cells in the row. | Same rule: name column = Fill. |
| A-509 | Oracle | `signals__oracle-interaction__80x24.txt` (`…a5g00001`, `2001:db…70:7334`) | primary data dominant | minor | Payload id shown as `…a5g00001` (suffix only) and IPv6 middle-cut, while `Detail` column has room. | Keep the distinguishing label (`Custom`) first; IPs never middle-cut below 39 cells when space exists. |
| A-510 | all | 200x60 vs 80x24 counts | responsive layout | major | **More truncation at 200x60 (168 `…`, 80/101 files) than at 80x24 (148).** Tables size columns by constants, not by available width (Findings, Jobs, Oracle, Traffic path). | Shared `table::fit_columns(widths, min, flex)`; one flex column per table; acceptance: no `…` in a primary column at 200x60 when the value is < 80 cells. |

##### Theme 2 — Visual hierarchy

| id | view ID | capture | principle | severity | finding | fix direction |
|---|---|---|---|---|---|---|
| A-520 | Traffic, Ritual, Map URLs, context line, Recast attempts, Cast Settings | `traffic__populated__80x24.ansi` (1xx/None→danger) ; code `tools/proxy/render.rs:919`, `shell/context_line.rs:1365`, `tools/ritual/render.rs:1205`, `tools/target/services/url_render.rs:110`, `tools/recast/render.rs:1654`, `tools/cast_settings/render.rs:325` | tokens not literals; status colour only for status | major | **6 HTTP-status mappers** disagree: 1xx muted vs danger, `None` danger vs muted, URLs 3xx=text and non-401/403 4xx=muted, bold in some; `theme.syntax.http_status_*` unused outside the editor. Same 404 is amber in Traffic, grey in Map URLs. | One `theme.http_status(code: Option<u16>) -> Style` (bold everywhere, 1xx muted, None muted + `—`), delete the six. |
| A-521 | Findings, Scanner, Map, menus | `map__surface__80x24.txt` (`HIGH`,`MED`), `jobs__scans-issues__120x40.txt` (`HIGH` / `high`), `findings__list__200x60.txt` (`Critical`,`Low`), `jobs__scans-tasks__80x24.txt` (`info`), filter chips `crit high med low` | one vocabulary; Jakob | major | Severity is spelled 4 ways (UPPER abbrev, lower, Title, chip abbrev) and styled by 3 copies (`tools/findings/render.rs:162`, `tools/scanner/render.rs:22`, `tools/target/surface_render.rs:770`); menu tag always `danger` bold (`ui/menu.rs:453`). | `theme.severity(level)` + one `severity_label(level, width)` (`Critical/High/Medium/Low/Info`, short `Crit/High/Med/Low/Info` < 6 cells) everywhere incl. menu tags. |
| A-522 | Traffic list | `traffic__populated__80x24.ansi` row 11 | clutter (signals per row) | minor | A row carries 6 signals: `▸`, highlight `●`, bold method, coloured bold status, size bar `███`, muted type/time. Size bar is drawn in `text_disabled` (#636a76, 3.3:1) and lifts to muted only on the selected row. | Make the size bar optional (`[traffic] size_bar`), default off <100 cols; method not bold (status is the scan target). |
| A-523 | modals (all) | `dialog__quit__120x40.ansi` last row `38;2;74;80;92` on `#22252c` | contrast; GLOBAL-10 | minor | Backdrop recolours the status row in `border` (1.9:1), incl. `Traffic › Quit hexe?` — the only place the mode name is shown during the dialog. | Exclude the status row from the backdrop (`ui/overlay.rs:162`) or draw it muted. |
| A-524 | Traffic lens ≥100 | `traffic__populated__200x60.txt` | focus obvious | minor | With the list focused there is no focused rule anywhere in the list column (it has a context line, no header rule); only `▸` + selection band. Request rule `─` unfocused; the eye is drawn to the heavier pane on the right. | Focus cue on the list column: accent `▸ Traffic` crumb in the context line or a `━` under the context line when the list has focus. |
| A-525 | context line | `traffic__populated__80x24.txt` `proxy · 127.0.0.1:9000` vs rail `● 127.0.0.1 :8080`, `dialog__quit__80x24.txt` `The proxy on 127.0.0.1:8080` | wrong info (old SHELL-01) | major | The constant-host crumb after the view word reads "proxy at 127.0.0.1:9000" (the **target**), while the listener is :8080 two columns left and in the quit dialog. Users configure the browser against the wrong port. | Label the crumb (`host 127.0.0.1:9000`) or icon it; never place a host crumb directly after the word `proxy`. |
| A-526 | rail | `apprentice__lens-activity__200x60.txt` (`Traffic –`, `Held 0`, `Findings –`) | consistent counts (CONV-12) | polish | Rail counts mix `–` and `0` without a legend; `–` means "not loaded" in some lenses, "n/a" in others. | `–` only for "unknown/not loaded" with a hover/help line; else a number. |
| A-527 | pane titles | `jobs__scans-issues__120x40.txt` `Issues (1)` vs `Findings · 5`, `Interactions · 4`, `Services 4` | CONV-12 | polish | Count format in titles: `(n)`, `· n`, ` n`. | `Title · n` everywhere (pane_block takes `count: Option<usize>`). |
| A-528 | help | `overlay__help__80x24.txt` | Hick; primary first | minor | Help opens with 670 rows (`↓ 650 more`); the focused-context section starts with `Open Space menu`, then sort/highlight; `Fix Content-Length (intercept)` is listed under Traffic history; header shows internal context names `global > proxy > history > list`. | Help opens on "This screen" (≤12 most-used actions of the focused pane, from A4 §10), then "Everywhere", rest collapsed; context names as user words. |
| A-529 | Space menu | `overlay__space-menu__120x40.ansi` (`cast a check…` `38;2;99;106;118` on surface) | GLOBAL-03/04 | minor | Unavailable rows are `text_disabled` on `surface` (2.81:1) with no reason; in NO_COLOR they differ from live rows only by a non-bold letter. | Reason after the label (`· select bytes first`), muted not disabled; add `TextDisabled on Surface ≥ 3.0` to `contrast_checks` (`theme/mod.rs:672`). |

##### Theme 3 — Colour

| id | view ID | capture | principle | severity | finding | fix direction |
|---|---|---|---|---|---|---|
| A-530 | Map surface | `map__surface__120x40.ansi` row 3 (`▄` in border/info/warn/danger) | never colour alone; colourblind | major | Status column `▄▄▄▄▄▄` is a 6-cell status-class mix encoded only by hue: identical glyphs in every row, unreadable in NO_COLOR, 16-colour amber≈orange, and red/green deficient users. | Replace with counts or glyph-coded runs (`2·3·1` or `✓3 !1 ✗1`); or a proportion bar whose segments use distinct glyphs (`█▓▒░`). |
| A-531 | all (16-colour light) | no capture (code `theme/palette.rs:106-127`) | distinct roles at every depth | major | Light 16: `accent` = `border_focus` = `info` = `role.name` = `highlight.blue` = Blue. Focus rule, 3xx status, low severity and header names are one colour; dark 16: `accent` BrightYellow vs `warn` Yellow (`Intercept on`, 4xx, escapes) differ only in brightness. | Light 16 accent → Magenta (unused by status); dark 16 accent → BrightCyan or keep BrightYellow and move warn to Yellow+BOLD; add a 16-colour role-distinctness test. |
| A-532 | all (16-colour light) | no capture (code `palette.rs:123` Warn c16 light = Yellow) | contrast | major | On a light terminal 16-colour `warn` is ANSI Yellow on the user's white background (≈1.1–2:1 in most palettes): 4xx statuses, `Intercept on`, escapes and warnings vanish. | Light c16 warn → Yellow on default bg is not allowed; use Red+BOLD for warn and BrightRed→Red for danger with a word, or BrightBlack-free dark yellow via 256 when the terminal reports 256. |
| A-533 | all (16-colour) | old `shell-main/120x40__16color.ansi` (conventions §2; still true: `palette.rs:112`) | GLOBAL-09 | minor | `text_muted`, `text_disabled`, `border`, `control` are all BrightBlack; on Solarized-type palettes secondary text = background. | 16-colour muted → default fg (no BrightBlack); BrightBlack only for border/decoration/disabled. |
| A-534 | Insertion mode | `insertion__reveal__120x40.ansi` (7 runs `38;2;77;46;18`) | GLOBAL-02 contrast | major | Candidate points are the `insertion` **background** colour used as foreground: 1.45:1 dark / 1.31:1 light (`theme/mod.rs:293`); the very values the user must read to pick a point are the least readable text on screen. | Candidates: `text` fg + accent underline; hot = filled `insertion`; add `Insertion as fg` to the validator as forbidden. |
| A-535 | tutorial backdrop | no capture (code `ui/tutorial.rs:656-680`) | tokens; NO_COLOR | minor | Second backdrop dimmer: `Color::DarkGray` literal for C16 and SGR 2 (DIM) in `none` mode — the only faint text in the app, and it bypasses the user's `border` override. | Use `ui/overlay.rs` backdrop; no DIM. |
| A-536 | all | no capture | accessibility; hexe-tui-design §theme | major | **No high-contrast palette**; user themes are validated (`theme/mod.rs:774`) but built-ins skip the validator's non-bg pairs; light theme `surface` vs `bg` 1.16:1 (bars barely separate). | Ship `high-contrast` (dark+light) built from the same tokens (text ≥ 7:1 on every surface, disabled ≥ 4.5:1, borders ≥ 3:1); run `contrast_checks` on built-ins in a unit test. |
| A-537 | Traffic, Comparer, tutorial | `traffic__populated__80x24.ansi` (`●` amber vs red), old CONV §2 | never colour alone | minor | Row highlight `●` (9 hues), Comparer diff cell kinds, tutorial "one bright letter / lit row" steps are hue-only. | Highlight: letter or shape per colour in NO_COLOR (`●◆■▲…`); diff kinds: `+ - ~` gutter; tutorial text names the letter. |
| A-538 | depth detection | no capture (`theme/detect.rs:185-207`) | Terminal capability policy | polish | `[ui] color` explicit beats `NO_COLOR` (correct per spec) but nothing tells the user why NO_COLOR is ignored; `TERM=dumb` starts full colour UI with Unicode. | Settings › Display shows "depth: 16 (from NO_COLOR / config / COLORTERM)"; `TERM=dumb` → none + plain. |
| A-539 | glyph mode `plain` | no capture (`shell/glyphs.rs:111-150`, `shell/mod.rs:41-45`) | GLOBAL-11 | polish | `plain` replaces only size bar/minimap/dashed rule; `─ ━ │ ▸ ● ✓ ✗ ⚠ → …` still drawn; ~25 ad-hoc `Glyphs::Plain` branches. | Route every glyph through `Glyphs` (rule, focus, ok/err, ellipsis) with ASCII pairs. |
| A-540 | status/severity glyph pairing | `ritual__results__80x24.txt` (`✓` / blank), `jobs__scans-tasks__80x24.txt` (`✓ ↻ ✗`) | colourblind safety — passes | polish | Positive: job/scan states pair glyph+colour, HTTP statuses always print the number, scope uses `●/○`. Keep; extend the same pairing to A-530/A-537. | — |
| A-541 | match/escape | old conventions §2 | collision | polish | Dark `warn` = `escape` = `highlight.yellow` (#e8b339); an escaped byte in a 4xx-coloured status line is indistinguishable. Underline saves escapes; highlight yellow does not. | Give `escape` its own hue (cyan family) or rely on underline + reverse in 16. |

##### Theme 4 — Keyboard UX

| id | view ID | capture | principle | severity | finding | fix direction |
|---|---|---|---|---|---|---|
| A-560 | global | `traffic__populated__200x60.txt` hints | discoverability tiers | polish | Positive: hints are generated from the live keymap and give way in a stated order (11 hints at 200, 4 at 80, `^P palette` pinned). Keep as tier 1. | — |
| A-561 | Space vs Go menu | `overlay__space-menu__80x24.txt`, `overlay__go-menu__80x24.txt` | consistency; Jakob | major | Two "go to" menus disagree on 7 of ~15 letters (extensions `x`/`e`, jobs `l`/`j`, settings `e`/`,`, Proxy `p`/`o`, Logger `g`/`u`, Oracle `o`/`a`, Dashboard `d`/`l`); lens and classic rows reuse `n u o t s j a` with different meanings (9 conflicts, A4 §3). | One letter table for destinations shared by Go and Space ▸ Go; Space keeps only Act/Find/App. |
| A-562 | Go menu | `overlay__go-menu__80x24.txt` | visible letters | minor | Lens rows show no letter in the `.txt` (letter is styled inside the name); the `Learn` rows show `k b w` before the name. Two letter conventions in one menu. | All rows: letter column before the name (as `Learn`), underline kept as secondary. |
| A-563 | global (no kitty) | no capture (A4 §4; `assets/keymap.default.toml:147,231,347,948`) | dangerous collapse | major | `ctrl+shift+m` (Canary / Ritual pause) and `shift+enter` (Apprentice newline) arrive as `enter` → **`apprentice.send`**, `nav.confirm`, `settings.edit`, scan open; `ctrl+shift+t` (Send to Transmuter, reopen tab) → **intercept toggle**; `ctrl+shift+w` → **close tab**; `ctrl+shift+z` → undo; `ctrl+.`/`ctrl+,` type `.`/`,` into the request. | Default bindings: no kitty-only chord whose legacy arrival is bound in any context it is reachable from; the hint shows the fallback (already done for `M-I`). |
| A-564 | test guard | no capture (`keymap/mod.rs:2141-2156`) | regression guard | major | `consequential()` lists forward/drop/restart/cast/ritual.start + `delete/remove/clear` only; misses `proxy.intercept_toggle`, `*.tab_close`, `apprentice.send`, `apprentice.send_approve`, `editor.undo`, `scanner.rerun`, text insertion. | Mark consequence on the action (`Action::consequence() -> Consequence::{Sends, Destroys, Toggles, None}`) and have the test read it. |
| A-565 | Apprentice prompt | no capture (A4 §9) | text fields; dangerous adjacency | major | In `[apprentice_prompt]` `enter` sends and `shift+enter` (newline) collapses to send on legacy terminals: a user typing a multi-line goal sends half of it. | Newline = `alt+enter` as primary in legacy mode (shown in the prompt hint); send needs a non-empty single-line or `ctrl+enter`/`f5` when multi-line. |
| A-566 | verbs across tabs | no capture (A4 §6) | consistent verbs | major | `x` = clear filter in 8 lists but **clear finished scans** (Scanner, no confirm) and **unload plugin** (Extensions, no confirm); `y` = copy in 3 contexts but **approve send** in Apprentice; `delete` = delete in 7 lists but **cancel** in Jobs/Scanner and **reset** in Settings; `s` = sort but **set status** in Findings. | Verb table (delete=`delete`, clear filter=`x`, copy=`y`, cancel=`ctrl+c`/`delete`?) enforced by a keymap test; destructive verbs never on a letter that is benign elsewhere. |
| A-567 | Extensions, Scanner, insertion | no capture (A4 §8) | dangerous adjacency; confirmation | major | Bare `d`/`x`/`e`/`r` on Extensions (unload no dialog, `tools/extensions/mod.rs:328`); Scanner `r` rerun (sends) next to `t`; insertion `s` scan beside `x`/`m`. | Unload and rerun ask (or undo toast); scan-from-key shows target + count in the status line before firing (see A-606). |
| A-568 | Recast | no capture (`assets/keymap.default.toml:300` `recast.cancel = []`) | keyless important action | major | Cancelling an in-flight cast has no key; only a 1-cell glyph (`tools/recast/render.rs:715`) or the palette. Users wait out a 30 s timeout. | Bind `esc` (while in flight) or `ctrl+c` in `[recast]` to cancel; show it in hints while sending. |
| A-569 | Traffic, Findings, Canary, Comparer | no capture (A4 §7) | keyless pivots | major | Of the 329 keyless actions these matter: status chips `history.filter.2xx…5xx`, `findings.show_in_traffic`, `canary.hit.show_in_traffic`, `comparer.send_to`, `view.brief/raw/hex`, `tip.dismiss_forever` (no key at all), `shell.rail_toggle`, `map.back/forward`. The other ~300 (sort variants, export, vars, render save-default) can stay palette-only. | Bind the 10 listed (provisional table `docs/ux/keybindings.md` §3.11); `t` = "show in Traffic" in every list with a request. |
| A-570 | editor | no capture (inventory §7 "Editor find") | task cannot be done efficiently | major | No in-editor find exists; `alt+f` is Create finding while `keymap.default.toml:54` says "alt+f in editors"; search in a 10 MiB response means reading it. | Build editor find (action ids only; chord in §3.11). |
| A-571 | palette | `overlay__palette-query__80x24.txt` | Hick | minor | Palette lists ~835 actions incl. 249 that exist only there; no scoping to the focused tool. | Rank focused-context actions first and mark `(here)`; hide runtime-only ids. |
| A-572 | modes | `mode__resize-panes__80x24.txt`, `insertion__reveal__80x24.txt` | modal keys visible | minor | Insertion mode at 80x24: status shows `INSERTION  3/10 path.… Tab next · Enter checks · s repeat · m mark · Esc leave` — the context label is cut to `path.…` while the legend above shows it in full; mode name in caps differs from other modes (`Resize panes`). | One mode chip style (`Insertion · 3/10`), legend owns the label, status owns the keys. |
| A-573 | text fields | no capture (`keymap/chord.rs:313`) | text-entry stop — passes | polish | Positive: text-entry contexts swallow unmodified keys; bracketed paste never confirms. Exception `[tip]` sits in front of `editor` (`keymap/mod.rs:653`) and binds nothing today; a future tip letter would steal typing. | Add a test: no binding in a context chained in front of a text-entry level may be an unmodified printable. |
| A-574 | Proxy | no capture (`keymap.default.toml:168-170`) | dangerous adjacency | minor | Global `ctrl+f` forward / `ctrl+d` drop next to `ctrl+e`/`ctrl+s`/`ctrl+c`; `ctrl+f` is "find" in every other app (users try find → forward a held message). | Scope forward/drop to `[intercept]` (toast elsewhere already); keep global only `ctrl+t`. |
| A-575 | Space menu | `overlay__space-menu__80x24.txt` (`quit` row) | dangerous adjacency | polish | `q` quit sits in the same menu as `?` keys / `,` settings; it confirms, but `Enter quits` (A-611) makes `Space q Enter` a 3-key exit. | Quit not in the Space menu (it has `ctrl+q`). |

##### Theme 5 — Mouse UX

| id | view ID | capture | principle | severity | finding | fix direction |
|---|---|---|---|---|---|---|
| A-580 | global | `dashboard__stub__80x24.txt` (`Hold Shift to use your terminal's own selection`) | GLOBAL-06; interaction-patterns §mouse | minor | Capture is always on (`terminal.rs:314`); no `[mouse] capture`, no session toggle; Shift-bypass only in Dashboard/help, not in Settings › Mouse. | `[mouse] capture = true` + `mouse.capture_toggle` palette action + status chip while off. |
| A-581 | status line, context line, rail, action bar | no capture (`app.rs:4790-4796`) | right-click relevance | major | Right-click on any non-pane Button opens the **focused pane's** menu at the pointer (e.g. right-click `2xx` chip → Traffic row menu for #11). | Non-pane buttons: right-click = no-op or their own menu; never another pane's. |
| A-582 | editors, wide tables | no capture (`tools/mod.rs:2175`) | interaction.md §6 promise | minor | Horizontal wheel / shift+wheel return 0; no-wrap editors and Ritual's 200-col results cannot scroll sideways by mouse. | Map Left/Right (and Shift+Up/Down) to horizontal scroll where a pane scrolls horizontally. |
| A-583 | classic tab bar | no capture (`app.rs:4709`) | accidental mode change | minor | Wheel over the tab bar switches tool; an overshooting scroll changes tool. | Wheel over tab bar scrolls the bar only when it overflows; never switches. |
| A-584 | Apprentice, browser, halt hint | no capture (`apprentice/render.rs:902`, `tools/jobs/render.rs:551`, `ui/status_bar.rs:1188`) | press vs release | major | Destructive controls fire on **press**: Apprentice `[ Stop ]`, browser `Close`, `S-F9 halt` hint (spec menu-layout §8 says release). | Use `ReleaseButton` for every control whose action ends/destroys (lint by `Consequence`, A-564). |
| A-585 | all lists | no capture (`hit.rs:639` `max_distance: 0`) | Fitts; trackpad | minor | Double-click requires the same cell; 1 cell of jitter = two single clicks. Triple-click opens in 5 tools, acts as single in 4; Canary double-click does not open (`canary/mod.rs:1185`). | `max_distance: 1` (configurable); double = Enter everywhere; triple = double on rows. |
| A-586 | gutters, tree arrows, minimap, steppers | `map__surface__80x24.txt` (`▼`/`▶` 1 cell), `mode__resize-panes__80x24.txt` | Fitts | minor | 1-cell targets: vertical gutters, tree expand arrows, minimap cells, Recast cancel glyph, Cast-form `‹ ›`, Scanner `▾`. | Expand hit rects to ≥2 cells (arrow+label, gutter ±1). |
| A-587 | menus | no capture (`menu.rs:1079-1081`) | GLOBAL-07 | minor | First click on a row that appeared since the last motion is refused with `The menu changed · click the row again`; with `hover=false` every async pivot reply triggers it. | Time-based settle (row shown ≥ 300 ms or since last input) instead of motion-based. |
| A-588 | Held, WS, Transmuter, Settings, Apprentice lens | `held__parked-response__120x40.txt`, `transmuter__input__120x40.txt`, `settings__sections__120x40.txt` | consistency (PL decisions) | minor | No drag-resize in these five while 13 tools resize; no tab reorder (interaction.md §6 promise). | Wire `SplitPct` hooks for the five; drop the reorder promise or build it. |
| A-589 | insertion, mark rows, peek | no capture (A5 §2a; `MouseAt.mods` unread) | parity | minor | Mark a point / mark a row / peek `v` have no mouse path; Shift+click and Ctrl-hover reveal promised in menu-layout §8 not built. | Shift+click = mark; a `peek` chip on the row hover; or remove promises from the spec. |
| A-579 | palette, rail bench | no capture (A5 §3.2–3.3) | hover/wheel honesty | polish | Palette rows light on hover but do not select (lit ≠ Enter); rail bench cannot be wheeled; PaneGutter lights but click does nothing; no tooltips so disabled reasons need a keyboard. | Hover selects in palette like menus; wheel over rail scrolls bench; hover on a disabled row shows its reason in the status line. |

##### Theme 6 — Pivot friction (40 paths, 01 §5)

Current: 26 OK, 8 partial, 1 dead, 5 missing; median key cost 3, median click cost 2; 10 paths pay +1 to view the Send target.

| id | view ID | capture | principle | severity | finding | fix direction |
|---|---|---|---|---|---|---|
| A-590 | all Send-to (paths 1, 2, 13, 16, 17, 20, 22, 29, 30, 38) | `overlay__row-menu__80x24.txt` | product vision: pivot without copy-paste; Doherty | major | Send-to never switches: the new Recast/Ritual tab needs `recast.switch_to` (`ctrl+shift+r`, collapses to `ctrl+r` without kitty = sends again). 10 paths cost 2 instead of 1. | **Cut 1:** toast `Sent to Recast #3 · Enter opens` (toast is an Action target for 3 s) **and** a setting `send_to_switches = true`; plus `shift+` variant of each send = send-and-go. Saves 1 chord on 10 paths. |
| A-591 | Oracle, Ritual results, Jobs, plugin tabs, Transmuter | `signals__oracle-interaction__80x24.txt`, `ritual__results__80x24.txt` | entity graph is core | major | No `graph_node` in Oracle, Ritual, Jobs, Transmuter, Apprentice, plugin tabs (`tools/plugin_tab/*` has none): paths 23, 24, 38, 39 MISS/no pivot menu. Oracle interaction cannot reach the planting request; ffuf URLs in Jobs cannot go to Recast. | **Cut 2:** implement `graph_node` for Oracle (→ planting request via correlation id), Ritual row (→ Request), Jobs output line (→ Endpoint), plugin rows (A-641). Turns 4 MISS into 2-key pivots. |
| A-592 | pivot menu | `tmux/overlay__row-menu-dot__120x40.txt` | Hick; primary first | major | Pivot section for #11: `→ requests to 127.0.0.1 (20)` (= every row; zero information) + an `Enrich` text row that does nothing, then 13 send/copy rows; 21 rows total. Pivots cost `. ↓~4 ⏎` ≈ 6 keys (paths 5, 6, 8, 9, 10, 14, 27). | **Cut 3:** drop pivots whose count = current view size; number the pivot rows `1–9` (`.` then `1` = 2 keys); rank specific-first (resent-as, finding, same param) — paths 5–14 go from ≈5–6 to 2. |
| A-593 | Findings → Map, host → creds, same session | no capture (A7 §2) | graph edges with no UI | major | Edges known with no pivot: `FindingOf → host` (path 15 MISS), `HasCredential` host→cred (36 MISS), `SameSession` (7 DEAD toast "not supported in Logger yet"), `ResentAs`, `ProducedBy`, `CarriesParam/Cookie`. | **Cut 4:** add pivots for FindingOf→host, host→creds, SameSession (Traffic filter `session:`), "params of this request" list; remove the dead toast. |
| A-594 | "show in Traffic" | `jobs__scans-tasks__80x24.txt` (`Open them: t`) | consistent verb | major | `t` opens in Traffic from Scanner/Map/Canary hits, but Findings needs `. ↓ ⏎` (3), Canary menu ≈3, Comparer 2; `t` means "test credential", "direction filter", "transmute" elsewhere. | **Cut 5:** `t` = Show in Traffic in every list whose row resolves to a Request (findings, canary hits, comparer items, Oracle, Ritual results, Jobs); reassign the other `t`s. Paths 14, 21, 37 → 1 key. |
| A-595 | Map path → insertion | no capture (path 31) | complete the pivot | minor | "Insertion points in Recast" opens Recast but does not enter insertion mode; path 32 then costs focus + `f9` + `tab`×n ≈ 5. | Open Recast with insertion mode on and the named point hot; Enter = checks. |
| A-596 | scan issue → finding | no capture (path 19 = 3) | Peak-end | minor | `alt+f` creates the finding, viewing it needs `ctrl+g f`. | Toast `Created F-6 · Enter opens` (same mechanism as A-590). |
| A-597 | selection pivots | no capture (paths 11, 12) | correctness | minor | Param/cookie selection → requests filter is partial: body params lost, cookie filter is bare `name=`. | Filter uses the typed node (`param:body.json.qty`, `cookie:sid`) not text. |
| A-598 | pivot latency | no capture (01 §2.4 "pivot menu can sit on loading 3–5 s") | Doherty (< 400 ms) | major | The pivot section shows `loading…` for seconds on bigger projects; users press Enter on the first visible (non-pivot) row. | Cache pivots per node for the session; show the cached section immediately, refresh in place; bounded `Caps` tighter for the menu. |

Pivot cost after the 5 cuts (estimate): 34 OK, 4 partial, 0 dead, 2 missing; median key cost 3 → 2; 10 paths −1 chord, 7 paths −3/−4 keys, 4 MISS → reachable.

##### Theme 7 — Responsiveness

| id | view ID | capture | principle | severity | finding | fix direction |
|---|---|---|---|---|---|---|
| A-600 | all | A6 §4.5 | breakpoint ladder (tui-design visual-patterns) | major | **19 width comparisons over 12 distinct values** (60, 70, 72, 80, 100, 110, 120, 140, 150, 160, 182, plus literals); no tier ≥ 200; one literal `80` outside `STACK_BELOW` (`tools/target/card_render.rs:950`). Behaviour changes at unpredictable widths per tool. | Ladder of 5 named tiers in `shell/levels.rs` (`<80 narrow`, `80 compact`, `100 two`, `150 three`, `200 wide`); every tool reads the tier, no raw widths (lint). |
| A-601 | Traffic context line | `traffic__populated__80x24.txt` (`2xx 3xx 4xx 5xx` shown) vs `__120x40` / `__200x60` (gone) | CONV-23 | major | Status filter chips appear at 80 cols but **disappear at 120 and 200** because the list column is fixed at 56–62 cells; the wider the screen, the fewer filters. Chips have no key (A-569), so they are unreachable. | Context line of the list column may extend over the exchange header at ≥ 150, or chips move to the list header row; chips get chords. |
| A-602 | Traffic list (lens) | `traffic__populated__200x60.txt` | width use | minor | List column fixed at 62 cells at 200 cols: `/api/v1/export?fmt=csv&from=2026…` cut, Type/Time columns dropped, while the exchange column has 136 cells and ~30 blank rows. | List = max(62, 40 %) at the `wide` tier; restore Type/Time. |
| A-603 | Recast request 80x24 | `recast__request__80x24.txt`, `traffic__exchange-open__80x24.txt` | 80x24 floor | minor | Request│response 50/50 at 80 wraps the request at 38 cells (`User-Agent` and JSON body wrap mid-token `"WE│LCOME10"`) while Response is empty before a cast. | At < 100 cols, stack (request above response) or give the empty response 30 %; Recast stack below 100 not 80. |
| A-604 | Apprentice lens, Transmuter, Extensions | `apprentice__lens-activity__200x60.txt` (2.9 % ink), `transmuter__input__200x60.txt` (4.6 %), `extensions__list__200x60.txt` (4.9 %) | chrome-to-data | minor | At 200x60 these views are 41–47 % chrome and < 5 % ink; empty-state text is centered in a 180-col void. | Max content width (e.g. 120) for prose/empty states; left-align with the gutter. |
| A-605 | floor | `traffic__too-small__60x16.txt`, `__50x14.txt` | floor pressure test | polish | Positive: 60x16 Traffic keeps Method/Path/Status/Size and the hint `Enter open · Space menu`; 50x14 shows a clear too-small notice with `Ctrl+Q`. Only Traffic is captured at 60 cols. | Capture every main view at 60x16 in the harness. |

Floor pressure (80x24, 101 captures): cuts that lose task data — Recast request wrap (A-603), Jobs check names (`Time-based bli…`), Findings titles (6 `…` in `findings__detail-evidence`), insertion legend in status (`path.…`), Oracle payload ids (5 `…`), Map `nginx · not browsed` fine. At 60 cols only Traffic verified (passes).

##### Theme 8 — Destructive & outbound actions

| id | view ID | capture | principle | severity | finding | fix direction |
|---|---|---|---|---|---|---|
| A-606 | insertion checks menu / Quick Cast | `insertion__checks-menu__120x40.txt` (`Enter starts at once · scope checked`, `Numbers 0–999 · 1,000 requests`) | interaction-patterns §confirmation; HEXE scope rule | major | One Enter fires 256–1000 requests; the menu names no target host (it is only in the Recast context line, hidden behind the menu at 80x24) and no in/out-of-scope state; "scope checked" is a promise, not a display. | Menu footer: `→ 127.0.0.1:9000 · in scope · 1,000 requests`; > 100 requests or out of scope → confirm dialog with Cancel default. |
| A-607 | Recast | `recast__request__80x24.txt` (`to http://127.0.0.1:9000`, no scope state) | target + scope visible | major | Single `[ Cast ]` has **no scope check** (CLAUDE.md Q3 note, design note §11.1) and the context line shows the target but not whether it is in scope; group cast does check. | Scope chip after the target (`● in scope` / `○ out of scope` in warn); out-of-scope cast asks once per target per session. |
| A-608 | Ritual | `ritual__options__80x24.txt` (no target line), `ritual__positions__80x24.txt` (`Target …` only here), `ritual__results__80x24.txt` | same | major | `▶ Start F4` is on every sub-view, the target row only on Positions; no scope state; large attacks start without confirm (old RITUAL-03). | Target + scope + estimated requests on the Start row on every sub-view; confirm above a threshold or out of scope. |
| A-609 | Scanner rerun / Extensions unload | no capture (A4 §8) | reversibility vs confirm | major | `r` reruns a scan (sends) with no prompt; `x` clears finished scans, Extensions `x` unloads — irreversible, no confirm, no undo. | Rerun: status-line preview `Rerun #3 → host · 40 requests · Enter`; clear/unload: undo toast (5 s). |
| A-610 | Apprentice Tier 3 | no capture (`apprentice/app_window.rs:838-860`, keymap `shift+a` T:1001) | blanket approval needs a deliberate step | major | `Allow always` = one shifted key, no dialog, rule `AllowAlways::any()` for the whole run (mutations then go out unasked, still caged). Adjacent to `shift+n` deny all. | Dialog naming the rule scope (methods, hosts) with Cancel default; default rule = safe methods only; visible `allow always ON` chip with one-key revoke. |
| A-611 | Quit | `dialog__quit__80x24.txt` (`Enter or Ctrl+Q quits`) | CONV-03 | minor | Quit stops the proxy (dialog says so) yet `Enter` confirms; every other destructive dialog is Cancel-default. | Cancel default; `Ctrl+Q` again or `Y` quits. |
| A-612 | Apprentice Tier 2 | `apprentice__window__120x40.txt` (`Tier 2 … started from the palette only`) | APPRENTICE-05 | major | `StartTier2` starts the scope-caged sender immediately (`apprentice/app_window.rs:373-376`), no question, no scope summary; mutations still confirm. | Dialog: `Let the Apprentice send to: <scope summary> · mutations ask you` with Cancel default. |
| A-613 | Apprentice window copy | `apprentice__lens-activity__200x60.txt` (`your pentest data never leaves this box`) | honest copy (owner Q, AP0 §13) | minor | Absolute claim shown even when an external MCP client is connected. | Conditional: local model → claim; external client → `connected: <client> · it can read this project`. |
| A-614 | Jobs / Map run | `jobs__tools-empty__80x24.txt` (`You see the exact command… Out-of-scope targets ask first`) | positive | polish | Tool runs follow the recipe: argv review, scope confirm, excluded never run. Use as the template for A-606..A-608. | — |
| A-615 | Familiar (planned) | no capture (0 hits in repo; OPEN-QUESTIONS Q-02) | — | minor | Undefined; any autonomous helper must inherit the outbound recipe (target, scope, count, Cancel default, chip while active, halt on release). | Write the outbound-action recipe into the design system before Familiar is specified. |
| A-616 | Intercept | `traffic__intercept-on__80x24.txt` | state visibility | polish | `Intercept on` is shown in the status line in `warn`; with intercept on and Held not visible, held requests stall the browser silently (count only on rail ≥150). | Status chip `Intercept on · 2 held` at every width. |
| A-617 | toasts/errors | `toast__error__80x24.txt`, `dashboard__stub__80x24.txt` (Event log = welcome text) | GLOBAL-05 durable errors | major | `✗ Could not save the project: disk full` exists only as a toast; the Dashboard "Event log" is static. | Append warn/error toasts to an Event log (Space ▸ App ▸ event log is already a row). |

##### Theme 9 — ratatui 5 dimensions (UX-relevant)

| id | view ID | capture | principle | severity | finding | fix direction |
|---|---|---|---|---|---|---|
| A-620 | architecture: theme | code `theme/palette.rs:100`, A6 §1.4 | tokens, not styles in widget code | major | 37 tokens exist but widget code builds styles by hand: 355 modifier sites, 14 hand-built `BOLD|REVERSED` chips, 27 hand-rolled `key_label`, 2 copies of `pane_block` (`tools/deck.rs:190`, `tools/findings/render.rs:1145`), 15 hand-built overlay frames, 12 `depth()==` checks. Restyling one role means editing dozens of files; plugins cannot match. | Semantic style API: `theme.chip(on)`, `theme.http_status`, `theme.severity`, `theme.key`, `ui::frame::overlay(title)`; clippy-style test forbidding `add_modifier` outside `theme/` and `ui/` primitives. |
| A-621 | architecture: layout | A6 §4.2–4.3 | layout primitives | minor | No `Padding`/margin anywhere; most layout is manual `Rect` arithmetic; 77 constraints; split ratios hard-coded per tool. | `ui::layout` helpers (content_area, label/value grid, fit_columns, tier) consumed by every tool. |
| A-622 | terminal safety | code `terminal.rs:290` (Drop), `:414` restore, `:452` panic hook, `:258` handover | rule 6 | polish | Positive: one guard, idempotent restore, panic hook, SIGTERM/SIGHUP, external-editor handover; verified live by the old audit. No suspend (GLOBAL-08) and no synchronized output (not needed so far). | Add `app.suspend` (unbound) using the existing Handover. |
| A-623 | terminal safety: Unicode | old `captures/conv/120x40__wide-residue-*` ; code `core/http/display.rs` (no skin-tone / regional-indicator handling) | GLOBAL-01 | major | Emoji modifiers and flag pairs are drawn raw and measured wider than the terminal draws them: stale cells, shifted `│` in Traffic. | Escape U+1F3FB–1F3FF and the second regional indicator like ZWJ. |
| A-624 | styling: hostile previews | code `tools/insertion/mod.rs:271`, `external_editor.rs:582` | GLOBAL-14 | minor | Two value previews filter `is_control()` only; bidi/zero-width drawn raw in the insertion legend. | Use `is_hidden_char`. |
| A-625 | event handling | code `hit.rs:701`, `app.rs:4790`, `MouseAt.mods` unread | rule 3 Action choke point | minor | Routing is clean (keyboard and mouse → `Action`), but modifiers on mouse are dropped and right-click fallthrough is generic (A-581). | Carry mods into `Action::Click`; per-target right-click policy in `HitTarget`. |
| A-626 | render performance | code `app.rs:18-45` | Doherty | polish | Positive: redraw on demand, wheel/motion coalescing, windowed lists, off-thread highlight > 256 KiB. Risk: help builds 670 rows and the palette ~835 per open. | Keep; memoise help/palette rows per keymap generation. |

##### Theme 10 — Plugin readiness

| id | view ID | capture | principle | severity | finding | fix direction |
|---|---|---|---|---|---|---|
| A-640 | plugin tabs | no capture (`core/plugin/view.rs:417-434`) | design system followable by a plugin | major | Plugins get 8 roles (`plain muted accent ok warn error heading code`); no `severity.*`, `http_status`, `disabled`, `key`, `selection` roles. A plugin listing findings or HTTP rows cannot look like Findings/Traffic; it will invent its own `warn`=High mapping. | Expose the semantic roles of A-620 (`severity:<level>`, `status:<code>`, `key`, `disabled`) as plugin roles; one table in `docs/PLUGIN_VIEWS.md`. |
| A-641 | plugin tabs | no capture (`tools/plugin_tab/` has no `graph_node`; `PaneModel::List/Table` rows are `StyledLine` only, `view.rs:591-630`) | pivots are core | major | Plugin rows cannot name an entity (request id, host, param, finding), so no pivot menu, no `t` show-in-Traffic, no Send-to from the row; only `ViewEffect::OpenExchange`/`SendToRecast` via a plugin action. | Optional `entity: NodeRef` per row; the front end gives it the native pivot menu and verbs. |
| A-642 | plugin tabs | no capture (`view.rs:243` `PaneDecl { title, kind }`; `plugin_tab/render.rs:120` generic `Nothing to show`) | states (empty/loading/error) | minor | No per-pane empty-state text or teaching line; every plugin empty pane reads `Nothing to show · <plugin> sent an empty view`. | `PaneDecl.empty: Option<(headline, hint)>`. |
| A-643 | plugin tabs | no capture (`view.rs:1138-1147` `ViewEffect` has no confirm; `ActionDecl` has `enabled`+`reason` only) | destructive recipe | minor | A plugin action cannot be declared destructive/outbound, so the host cannot apply the confirm recipe or release-fire. | `ActionDecl.consequence` (A-564); host draws the confirm dialog. |
| A-644 | plugin chrome | no capture (docs/PLUGIN_VIEWS.md "Keys": top-row buttons + `[ ⋯ ]`) | one chrome | minor | Plugin tabs put actions in a top button row; native lens tools use the context line + Space menu (Recast alone has a bar). Plugins look like a third shell. | Plugin actions render into the context line/Space menu like native tools; top bar only when the native tool would have one. |
| A-645 | docs | `docs/PLUGIN_VIEWS.md` | positive | polish | Good: untrusted-text rules, key-suggestion precedence, "never colour alone", failure states, limits. Missing: a link to the design tokens, layout tier, label column, count format. | Add a "Look like hexe" section generated from the design system. |

#### Old-finding status

| old id | status | evidence | new id |
|---|---|---|---|
| GLOBAL-01 emoji modifier/flag residue | OPEN | `core/http/display.rs` has no U+1F3FB / regional-indicator case | A-623 |
| GLOBAL-02 insertion candidates 1.45:1 | OPEN | `insertion__reveal__120x40.ansi` 7× `38;2;77;46;18`; `theme/mod.rs:293` | A-534 |
| GLOBAL-03 text_disabled on surface | OPEN | `overlay__space-menu__120x40.ansi`; validator still bg-only `theme/mod.rs:672` | A-529 |
| GLOBAL-04 unavailable Space rows no reason | OPEN | same capture: `cast a check…` no reason | A-529 |
| GLOBAL-05 toasts not retrievable | OPEN | `dashboard__stub__80x24.txt` Event log = welcome text | A-617 |
| GLOBAL-06 mouse capture not releasable | OPEN | `terminal.rs:314`; no `[mouse] capture` | A-580 |
| GLOBAL-07 menu click refused until motion | OPEN | `menu.rs:1079-1081` `MENU_CHANGED_TOAST` | A-587 |
| GLOBAL-08 no suspend | OPEN | no suspend action; `terminal.rs:258` handover exists | A-622 |
| GLOBAL-09 16-colour muted = bright black | OPEN | `theme/palette.rs:112` | A-533 |
| GLOBAL-10 status row under modal in border | OPEN | `dialog__quit__120x40.ansi` last row `74;80;92` | A-523 |
| GLOBAL-11 non-UTF-8 still Unicode | OPEN | `shell/glyphs.rs:111-150` | A-539 |
| GLOBAL-12 Map drops over-long path silently | OPEN | no "paths cut" note in `tools/target/surface_render.rs` (classic `render.rs` has it) | (AU lane for Map; not re-raised here) |
| GLOBAL-13 Settings › Keymap status overlap | OBSOLETE? not verifiable | no `settings-keymap` capture in the new set | — |
| GLOBAL-14 previews filter controls only | OPEN | `tools/insertion/mod.rs:271`, `external_editor.rs:582` | A-624 |
| CONV-03 Enter quits | OPEN | `dialog__quit__80x24.txt` | A-611 |
| CONV-08 bare letters change meaning | OPEN | A4 §6 | A-566 |
| CONV-12 title/count format | OPEN | `Issues (1)` vs `Findings · 5` | A-527 |
| CONV-15 severity label/colour, menu tag danger | OPEN | `ui/menu.rs:453` | A-521 |
| CONV-16 clickable control look | OPEN (partly) | chips vs `[ Button ]` vs border chips `brief raw hex` still three looks | A-620 |
| CONV-19 `▸` four meanings, two warning glyphs | OPEN | 01 §6.5 | A-539 |
| CONV-20 menu titles | PARTLY FIXED | pivot menu titled `Pivot · request #11` (`tmux/overlay__row-menu-dot`); row menu without engine untitled (`overlay__row-menu__80x24.txt`) | — |
| CONV-22 reachable by one input only | OPEN | 01 §4.2 gaps (chips, tip buttons, mark rows) | A-569, A-589 |
| CONV-23 filter chips change with width | OPEN, worse | chips gone at 120/200 | A-601 |

#### Clutter audit (gfargo) — main views, 80x24 / 200x60

| view | border depth | signals per row | always-on markers | chrome % of ink (80 / 200) | ink % of screen (80 / 200) |
|---|---|---|---|---|---|
| Traffic list | 0 (lens) | 6 | size bar, `●` slot, minimap at 60 | 0 / 17 | 45 / 13 |
| Traffic exchange | 1 | — | rule chips `brief raw hex` | 5 / 23 | 28 / 7 |
| Recast | 1 | — | action bar | 11 / 28 | 25 / 7 |
| Ritual results | 1 | 5 | chip row (10 chips) | 21 / 38 | 33 / 9 |
| Map surface | 0 | 5 | minimap `▀`, status mix `▄▄▄▄▄▄` | 0 / 11 | 30 / 8 |
| Map card | 2 (pane + section rules) | — | — | 37 / 24 | 26 / 11 |
| Findings detail | 2 (evidence rule inside detail) | 4 | 2 chip rows | 8 / 21 | 37 / 12 |
| Jobs › scans | 1 | 5 | — | 22 / 35 | 30 / 9 |
| Oracle | 1 | 4 | chip row | 15 / 30 | 40 / 10 |
| Settings | 1 | — | — | 21 / 36 | 26 / 9 |
| Transmuter | 1 | — | — | 29 / 41 | 11 / 4 |
| Comparer | 1 | — | — | 20 / 42 | 26 / 7 |
| Held | 1 | — | — | 24 / 40 | 24 / 7 |
| Extensions | 1 | — | — | 31 / 47 | 13 / 4 |
| Apprentice lens | 0 | — | claim line | 0 / 22 | 13 / 4 |

Floor pressure: 80x24 = 148 `…` over 101 captures (A-603, A-508, A-507, A-572); 60x16 = Traffic only, passes (A-605).


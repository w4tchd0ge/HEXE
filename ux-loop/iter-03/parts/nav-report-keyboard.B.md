# Navigation report: keyboard, group B (session kbB3), iter-03

Sections: Map lens, Findings lens, Signals lens, Jobs lens, Dashboard, Extensions and plugin tabs.
Default start 120x40 (`--example`) unless noted. "Way back" = to the Traffic list as shown after start.
Totals (82 ids): **yes 57 · partial 1 · no 0 · n/a 24**.

Discovery key: **hint** = visible on screen (status line, empty state, menu row, highlighted menu letter), **help** = `?` overlay,
**palette** = found by searching `Ctrl+P`, **guess** = guessed, **trial** = trial and error.
Universal way back: `Esc` (once per open overlay) then `Ctrl+G` `t` (2 actions after overlays). It worked from every surface reached.
Action counts are from a fresh launch; `text:…` counts as 1 action. The example's demo site port differs per session (9001, 9004).

## 1. Summary table

| id | reached | actions | discovery | way back | 80x24 ok |
|---|---|---|---|---|---|
| map-lens | yes | 2 | hint (Go to letter `M`) | yes, 2 | yes |
| map-surface-tree | yes | 2 | hint | yes, 2 | yes (stray `▀` column with peek, F-KB-14) |
| map-surface-empty | yes (filter-empty) | 4 | trial (`/`; no `/ filter…` hint in the 120-col context line, F-KB-02) | yes, 3 | not rechecked |
| map-card-host | yes | 2 | hint (card shown on arrival) | yes, 2 | yes (peek) |
| map-card-service | yes | 3 | trial | yes, 2 | yes (peek) |
| map-card-path | yes | 9 | trial | yes, 2 | yes (peek, Enter opens full card) |
| map-card-param | yes | 12 | trial (Tab into card, ↓, Enter) | yes, 3 | yes (header has no gap, F-KB-15) |
| map-peek | yes (80x24) | 4 | hint (`v peek` in the 80-col status line) | yes, 3 | n/a (only <100) |
| map-urls | yes | 8 | trial (`r` menu › `Show discovered URLs`) | yes, 3 | yes |
| map-node-menu | yes | 4 | help/palette (`Shift+F10`); no status hint | yes, 3 | yes (`▾ 4 more`) |
| map-run-submenu | yes | 8 | hint (`r run` in status line), then ↓↓↓ → | yes, 4 | not rechecked |
| map-run-confirm | n/a | – | no tool installed | – | – |
| map-run-info | yes | 9 | trial (Enter on a `not installed` row) | yes, 4 | not rechecked |
| map-wordlist-picker | n/a | – | ffuf not installed | – | – |
| map-edit-command | n/a | – | no tool installed | – | – |
| map-scan-nmap | yes | 3 | help (`n Scan with nmap…`); Space row has no letter | yes, 3 | not rechecked |
| map-rescan-menu | n/a | – | no host scanned (nmap missing) | – | – |
| map-run-on-shown | n/a | – | needs installed tool | – | – |
| map-origins-dialog | n/a | – | example has a single origin | – | – |
| map-import-scan | yes | 3 | help (`i Import scan…`); Space row has no letter | yes, 3 | not rechecked |
| map-also-scope | n/a | – | needs installed tool | – | – |
| map-out-of-scope-confirm | n/a | – | needs installed tool | – | – |
| map-cred-picker | n/a | – | needs nxc + stored credential | – | – |
| map-session-ffuf | n/a | – | ffuf not installed | – | – |
| map-scope | yes | 5 | prior knowledge `Alt+V` (no `M-V` hint on the Map surface, F-KB-01) | yes, 2 | yes |
| map-scope-rule-form | yes | 6 | hint (`a include`) | yes, 3 | yes |
| map-scope-import | yes | 8 | palette (`Target: Import scope rules`, no key) | yes, 3 | not rechecked |
| map-scope-remove-confirm | yes | 6 | guess (`Del`; not in the Scope status hints) | yes, 3 | not rechecked |
| map-scope-start-confirm | yes | 10 | trial (remove the rule, back to surface, `a`) | yes, 3 | not rechecked |
| map-creds | yes | 6 | view menu (Alt+V) row | yes, 2 | yes |
| map-cred-form | n/a | – | keychain unavailable (no D-Bus); `a` gives a toast | – | – |
| map-cred-delete | n/a | – | keychain unavailable | – | – |
| findings-lens | yes | 2 | hint (Go to letter `F`) | yes, 2 | yes |
| findings-list | yes | 3 | hint (`n starts a blank one`) | yes, 2 | yes |
| findings-detail | yes | 3 | hint | yes, 2 | yes (choices cut, F-KB-16) |
| findings-viewer | yes | 6 | trial (Enter on Evidence row) | yes, 2 | yes |
| findings-cvss-edit | yes | 8 | hint (`Enter sets one`) | yes, 3 | not rechecked |
| findings-status-menu | yes | 7 | hint (`s status` / `Enter`) | yes, 3 | not rechecked |
| findings-duplicates-menu | partial | 9 | hint (`m merge` on a Notice row) | yes, 3 | – |
| findings-list-menu | yes | 7 | help/palette (Shift+F10) | yes, 3 | not rechecked |
| findings-header-menu | yes | 8 | list menu row `Columns and sort… Shift+F6` | yes, 3 | not rechecked |
| findings-export | yes | 11 | trial (list menu row) | yes, 3 | not rechecked |
| findings-import | yes | 10 | trial (list menu row) | yes, 3 | not rechecked |
| findings-merge-confirm | yes | 5 | hint (`m merge`) | yes, 3 | not rechecked |
| findings-delete-confirm | yes | 7 | list menu (`Delete finding… Del`) | yes, 3 | not rechecked |
| findings-evidence-remove | yes | 8 | hint (`Del remove` on Evidence row) | yes, 3 | not rechecked |
| signals-lens | yes | 2 | hint (Go to letter `S`) | yes, 2 | yes |
| oracle-off | yes | 2 | hint | yes, 2 | yes |
| oracle-consent | n/a | – | turning Oracle on needs Settings + restart and a server | – | – |
| oracle-new-client-confirm | n/a | – | palette `Start a new Oracle client` only toasts `Oracle off` | – | – |
| oracle-interactions | n/a | – | Oracle not running | – | – |
| oracle-interaction-detail | n/a | – | Oracle not running | – | – |
| oracle-payloads-field | n/a | – | Oracle not running | – | – |
| oracle-row-menu | n/a | – | Oracle not running | – | – |
| canary-workbench | yes | 5 (or 3 with `Alt+Shift+M`) | view menu (Alt+V; rows now show `Alt+Shift+M`) | yes, 2 | yes |
| canary-new | yes | 6 | hint (`n makes one`, `n new`) | yes, 3 | yes |
| canary-rename | yes | 9 | menu row (`Rename canary F2`); not in status hints | yes, 3 | not rechecked |
| canary-delete | yes | 9 | menu row (`Del`) | yes, 3 | not rechecked |
| canary-hit-detail | yes | ~34 | trial (type token into Recast request, cast, `Alt+Shift+M`, Tab Tab ↓) | yes, 2 | not rechecked |
| canary-menu | yes | 9 | help/palette (Shift+F10) | yes, 3 | not rechecked |
| jobs-lens | yes | 2 | hint (Go to letter `J`) | yes, 2 | yes |
| jobs-tools | yes | 2 | hint | yes, 2 | yes |
| jobs-results | n/a | – | no finished job (no tool installed) | – | – |
| jobs-run-form | yes (non-example project) | 6 (`start --no-example`, Enter, Esc lens note, Ctrl+G, j, n) | hint (`In your own project n runs one`) | yes, 3 | not rechecked |
| jobs-run-confirm | n/a | – | no tool installed | – | – |
| jobs-cancel-confirm | n/a | – | no job can run | – | – |
| browser-confirm | n/a | – | `HEXE's browser cannot start · see Tools` | – | – |
| browser-strip | n/a | – | browser cannot start | – | – |
| browser-refused-hosts | n/a | – | browser not open | – | – |
| browser-reset-confirm | yes | 8 | palette | yes, 3 | not rechecked |
| scans-tasks | yes | 5 (or 1 with `Alt+Shift+S`) | view menu row (shows `Alt+Shift+S`) | yes, 2 | yes |
| scans-issue-detail | yes | ~29 | trial (run a reflecting check, `Alt+Shift+S`, Tab, ↓) | yes, 2 | not rechecked |
| scans-task-menu | yes | ~27 | help/palette (Shift+F10) | yes, 3 | not rechecked |
| scans-rerun-form | yes | ~28 | menu row (`Shift+R`) | yes, 3 | not rechecked |
| scans-cancel-confirm | n/a | – | loopback scans finish in under a second | – | – |
| dashboard | yes | 2 | palette (`Go to Dashboard (tool 1) · l in Space menu`) | yes, 2 | yes |
| extensions | yes | 2 | hint (Go to letter `x`) | yes, 2 | yes |
| extensions-row-menu | yes | 4 | help/palette (Shift+F10) | yes, 3 | not rechecked |
| extensions-operations | yes | 3 | hint (`l loads plugins`; `ops` row in Details) | yes, 2 | yes |
| plugin-tab | yes | 13 | trial (Go to › Plugins › `◇ Hosts seen`, no letter) | yes, 2 | yes |
| plugin-actions-menu | yes | 14 | help/palette (Shift+F10) | yes, 3 | not rechecked |
| plugin-row-menu | yes | 15 + 1 external `curl` through the proxy | trial (the 20 example rows are not counted; one proxied request to the right port adds a row) | yes, 3 | not rechecked |

## 2. Path per surface (from `harness log`)

Map (fresh `start --cols 120 --rows 40`):
- map-lens / tree / card-host: `key ctrl+g` · `key m`.
- map-card-service: + `key down`. map-card-path: + `key down`×6 more (on `export GET ?fmt ?from`).
- map-card-param: … · `key tab` · `key down` · `key enter`. Esc goes back to the path card.
- map-node-menu: on the service row `key shift+f10` (title `127.0.0.1:9001`, pivots then two blank rows, then actions).
- map-run-submenu / run-info: on the service row `key r` (status hint `r run`) opens the menu **without** pivots and with the cursor on `Include in scope`; `key down down down` (Undo is skipped) · `key right` → `ffuf: common paths / raft-small directories  not installed` · `key enter` → `ffuf is not installed` with install command. Via Shift+F10 the same took 11.
- map-urls: `key r` · `key end up up` · `key enter` → `▸ Map › 127.0.0.1:9001 › URLs`, `/backup 200`.
- map-surface-empty: `key /` · `key 'text:zzzz'` → `0 of 1`, `1 host hidden by the filter / edit · x clear filters`. The 120-col context line showed no `/ filter…` before pressing `/`.
- map-scan-nmap `key n`, map-import-scan `key i` (both listed in `?` help under "Services"; the Space menu rows `scan with nmap…` / `import scan…` have no letter).
- map-scope: `key alt+v` (view menu `surface / scope 1 / creds`, no letters, no keys) · `key down enter`. `Include (1)` heading now shown on first render.
- map-scope-rule-form `key a` (`Add include rule`); remove-confirm `key del`; scope-import: `i`, Tab, the Space menu: nothing; `key ctrl+p 'text:import scope' enter`.
- map-scope-start-confirm: `key del y` (Scope is blank below the buttons) · `key alt+v enter` (card now says `host · not in scope`) · `key a` → `Start the target scope?`.
- map-creds: `key alt+v down down enter` → `! Keychain unavailable · no D-Bus session bus`; `a` → toast.
- map-peek (80x24): `key ctrl+g m down v`.

Findings: `key ctrl+g f` · `key n` (title in edit) · `key 'text:XSS' enter` → `New findingXSS` · `key down enter` (status menu) · `key esc down down enter` (CVSS pickers) · `key esc shift+tab shift+f10` (list menu, no empty block now) · `key esc shift+f6` (header menu `# / Sort by …`) · `key esc shift+f10 end up enter` (export) · `key esc shift+f10 end enter` (import) · `key esc del` (`Delete F-1?`).
Evidence: from Traffic `key alt+f alt+f alt+F` (list focused) · `key tab` · `key m` → `Merge evidence into F-1?`. Viewer: `key esc end enter`. Evidence remove `key shift+tab del`. Third finding: `key esc esc ctrl+g t alt+f alt+F` (this time Detail focused) · `key tab` went into the Description editor; `key shift+tab shift+f10` → detail menu offers only `Merge evidence into F-2… m` though F-3 has two duplicate notices.

Signals: `key ctrl+g s`. Oracle: palette `Start a new Oracle client` → toast `! Oracle off · turn it on in Settings › Oracle`. Canary: `key alt+v down enter` · `key n` · `key 'text:tok1' enter` (token copied automatically, toast) · `key f2` (`Rename canary: tok1_`) · `key esc del` · `key esc shift+f10`. Hit: `key esc ctrl+g t ctrl+r alt+R` · `key ctrl+home right×14 'text:cnry_…'` · `key ctrl+space` · `key alt+M` (`Hits (2)`) · `key tab tab down`.

Jobs: `key ctrl+g j`; `n` → toast `External tools are unavailable in the example project`. Run form: `start --no-example` · `key enter` · `key esc` · `key ctrl+g j` · `key n`. Scans: `key alt+v down enter`. Scan: `key ctrl+g t ctrl+r alt+R f9` · `key tab enter` (dropdown now leads with `Saved Casts`; checks are a submenu) · `key down×8 right` · `key down×7 enter` (Reflected input: unencoded…) · `key esc` (still INSERTION until then) · `key alt+S` · `key shift+f10` (task menu, titled `#1 · Reflected input…`) · `key esc R` (rerun form) · `key esc tab down` (issue detail). Browser: `key ctrl+p 'text:browser' down down down enter` (reset confirm); `Open HEXE's browser…` → `! HEXE's browser cannot start · see Tools`.

Dashboard: Go to menu has no Dashboard row. Palette shows `l in Space menu`; `key space l`.

Extensions: `key ctrl+g x` · `key l` (3 plugins) · `key shift+f10`. Plugin tab: `key esc ctrl+g right down×6 enter`; `key shift+f10` → actions all `select a host`. Row menu: `curl -x http://127.0.0.1:<proxy> http://127.0.0.1:9004/` (proxy port from Dashboard event log, demo port from a Traffic Host header) → 200, `1 host, 1 request`; Go to › Hosts seen; `key shift+f10` → `Note this host n / Send to Recast s / Record as a finding / Copy row text Ctrl+C`.

80x24 pass: replayed Map (tree, peek, node menu, URLs, scope, rule form, creds, path card, param card), Findings (list, detail, viewer), Signals (oracle off, canary new), Jobs (tools, scans), Dashboard, Extensions (load), plugin tab. All reachable with the same keys.

## 3. Friction log

**F-KB-01** `hidden-affordance`: the Map surface and Scope status lines still do not list `M-V views`; it shows on Credentials, Canaries, Scan tasks, Signals, and on the Map only while the filter is open. The Map/Findings view menus have no letters or keys (Signals/Jobs ones show `Alt+Shift+…`).
```
 3 |     ▼┃▸ ✓ surface ┃
 4 |      ┃    scope 1 ┃
 5 |      ┃    creds   ┃
39 | 127.0.0.1 │ Intercept off    Enter open · F8 mode · a include · e exclude · r run · ^G go to · ^P palette · Space menu
```

**F-KB-02** `hidden-affordance`: at 120x40 the Map context line has no `/ filter…` (it is there at 80x24); `/` works.
```
 0 | Map ▾ surface  scope 1  creds      in scope hide:404  1 │ 127.0.0.1
```

**F-KB-03** `inconsistent-binding`: `r run` opens a different menu than Shift+F10: no pivots, cursor on `Include in scope`, Run is the 4th selectable row.
```
 7 |       ▼ /api/v1                        ┃▸ Include in scope                  a ┃
12 |             1  GET                     ┃  Run                               ▸ ┃
```

**F-KB-04** `hidden-affordance`: Space menu context rows still have no letter (`scan with nmap…`, `import scan…`, `views…`, `modes…`, `variables…`, `hooks…`). Go to › Plugins › `◇ Hosts seen` has no letter (→ then ↓×6).

**F-KB-05** `hidden-affordance`: Scope view: toolbar `+ Include … Import… Export…` cannot be reached by Tab; `i` does nothing; import only via palette. `Del` remove is not in the status hints.

**F-KB-06** `dead-end`: Scope with 0 rules is blank below the buttons, no hint (unchanged).

**F-KB-07** `hidden-affordance`: path card cookie rows say `click reveals`; no key is named for revealing by keyboard. The same card's preview shows the cookie in clear (`Cookie: sid=demo-0001`).
```
13 |  sid    ••• (9)  in 16 requests on this host  click reveals
15 | Cookie: sid=demo-0001; prefs=eyJ0aGVtZSI6ImxpZ2h0In0=
```

**F-KB-08** `focus-unclear`: Findings status menu opens 7 rows below the Status row (unchanged); new finding title appends typed text (`New findingXSS`, unchanged).

**F-KB-09** `focus-unclear`: after `Alt+Shift+F`, focus lands on the list one time and on Detail another (unchanged); from Detail, Tab goes into the Description editor, so Shift+F10 then shows an editor menu (Copy/Select all) instead of the finding menu.

**F-KB-10** `hidden-affordance`: with two `Possible duplicate` notices the detail menu only offers `Merge evidence into F-2… m`; F-1 needs moving to the second Notice row (unchanged). Detail/node/editor menus still show 2–3 blank rows after the pivot section.
```
11 |                                                            │ ┃                                   ┃
12 |                                                            │ ┃                                   ┃
```

**F-KB-11** `focus-unclear`: CVSS pickers show no cue for which metric row has focus (no reverse/bold/marker on AV…E rows).

**F-KB-12** `hidden-affordance`: canary new/rename is a bare bottom line with no Enter/Esc hint and an empty status line; F2 not in status hints (unchanged). Canary list, Hits and Issues selection are colour-only (`bg=#444444`, no `▸`) (unchanged).

**F-KB-13** `dead-end`: toasts outlive their event: `✓ Created F-2 · Alt+Shift+F goes there` stays in Findings; `Loading plugins…` stays after 3 plugins loaded; after picking a check the app stays in INSERTION mode until Esc (unchanged).

**F-KB-14** `layout-break`: 80x24 peek: stray `▀` column at the right of the Map tree (unchanged); peek shows `Facts  Tags  +1`.

**F-KB-15** `layout-break`: 80x24 param card rule has no gap (`‹ GET /api/v1/export › fmt────`); context line shows `creds –` (unchanged).

**F-KB-16** `layout-break`: 80x24 finding detail cuts choices with no ellipsis (`[Draft] Confirmed`); browser reset dialog cuts `…are de…`; `Remove this evidence?` body text touches the frame (`┃Its pinned bytes go too, unless other evidence uses them┃`).

**F-KB-17** `inconsistent-binding`: Dashboard has a lens chip but no Go to row (unchanged). Help still uses `Site map`/`Services`; URLs view button `[ Show in Site map ]`; browser toast says `see Tools`; palette `Settings: Settings: Browser`.

**F-KB-18** `dead-end`: plugin `Hosts seen` ignores the 20 example rows; it fills only from a new proxied request, and the right demo port must be read from Traffic (curl to 9001 gave 403 in a session whose demo was on 9004).

**F-KB-19** `focus-unclear` (colour-only): disabled menu rows are grey text only (unchanged).

## 4. Regressions (compared with `ux-loop/iter-02/parts/nav-report-keyboard.B.md`)

Worse:
- map-scope-import: 3 → 8 actions — same path; iter-02 counted from the Scope view, this run from launch. No real change.
- map-surface-empty discovery: hint → trial, because `/ filter…` is gone from the 120-col Map context line (F-KB-02).
- New: `r run` opens a menu that differs from Shift+F10 with the cursor on `Include in scope` (F-KB-03).
- New: cookie values masked in the card but in clear in its preview; reveal named only as `click` (F-KB-07).
- New: Insertion dropdown puts `Saved Casts` first; checks moved to a `Checks for param.value ▸` submenu (+1 action, ↓×8 to reach it).

Better:
- plugin-row-menu: no → yes (a proxied request now adds a row when sent to the demo's real port).
- map-run-submenu: 11 → 8 actions via the visible `r run` hint.
- Scope view shows `Include (1)` on first render (iter-02 F-KB-03 fixed).
- Removing the last rule now shows `host · not in scope` (iter-02 F-KB-04 fixed).
- Findings list menu has no blank block before the first action (iter-02 F-KB-10 fixed).
- Scan task menu titled `#1 · Reflected input…` instead of `request #21` (iter-02 F-KB-13 fixed).
- Signals and Jobs view menus show the direct keys (`Alt+Shift+M`, `Alt+Shift+S`).
